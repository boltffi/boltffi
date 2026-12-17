use askama::Template;

use boltffi_binding::{
    CanonicalName, Closure, Crossing, DefaultValue, DirectValueType, DirectVectorElementType,
    DocComment, Encoded, EnumId, FunctionDecl, HandlePresence, HandleTarget, InitializerDecl,
    InitializerId, MethodDecl, Native, NativeSymbol, Param, Primitive, ReadPlan, Receive, RecordId,
    Signature, TypeRef, WritePlan, native,
};

use crate::{
    bridge::c::{CBridgeContract, ClosureCall, Function as CFunction, Type as CBridgeType},
    core::{
        AuxChunk, Diagnostic, Emitted, Error, HelperId, RenderContext, Result, TextChunk,
        lexical::{LexicalPlan, LocalReference, Scope, with_lexical_plan},
    },
    target::swift::{
        SwiftHost,
        c_abi::{BorrowedVector, DirectValue, DirectVector, ReturnedVector},
        codec::{ArgumentBuffer, OwnedBuffer, ReadExpression, Reader, WriteStatement, Writer},
        default_value::DefaultExpression,
        lexical::ScopeForm,
        name_style::{GeneratedLocal, Name},
        render::callback::CallbackHandle,
        render::class::ClassHandle,
        render::closure::ClosureArgument,
        render::{Documentation, SwiftType},
        syntax::{
            ArgumentList, Expression, Identifier, Literal, ParameterList, Statement, Syntax,
            TypeName,
        },
    },
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Function {
    documentation: Documentation,
    name: Identifier,
    parameters: Vec<Parameter>,
    body: String,
    returns: ReturnSignature,
    asynchronous: bool,
    requires_wire_runtime: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AssociatedFunction {
    documentation: Documentation,
    is_static: bool,
    mutating: bool,
    name: Identifier,
    parameters: Vec<Parameter>,
    body: String,
    returns: ReturnSignature,
    asynchronous: bool,
    requires_wire_runtime: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AssociatedFunctions {
    functions: Vec<AssociatedFunction>,
    diagnostics: Vec<Diagnostic>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ValueFunctions {
    initializers: Vec<Initializer>,
    functions: Vec<AssociatedFunction>,
    diagnostics: Vec<Diagnostic>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ValueType {
    Record(RecordId),
    Enum(EnumId),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Initializer {
    documentation: Documentation,
    signature: InitializerSignature,
    parameters: Vec<Parameter>,
    body: String,
    factory_return: TypeName,
    effect: InitializerEffect,
    requires_wire_runtime: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum InitializerSignature {
    Default,
    NamedInit { label: Identifier },
    NamedFactory { name: Identifier },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum InitializerEffect {
    Plain,
    Throwing,
    Failable,
    Asynchronous,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ConstructedType {
    ClassHandle,
    Record,
    Enum,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Initializers {
    initializers: Vec<Initializer>,
    diagnostics: Vec<Diagnostic>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Receiver {
    kind: ReceiverKind,
    argument: Argument,
    mutable_argument: Option<Argument>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ReceiverKind {
    Value,
    Handle,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Parameter {
    name: Identifier,
    ty: TypeName,
    default: Option<Expression>,
    argument: Argument,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Argument {
    Direct(Expression),
    BorrowedDirect(BorrowedDirectArgument),
    Encoded(EncodedArgument),
    MutableDirect(MutableDirectArgument),
    MutableEncoded(MutableEncodedArgument),
    DirectVector(BorrowedVector),
    Closure(Box<ClosureArgument>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct EncodedArgument {
    buffer: ArgumentBuffer,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct BorrowedDirectArgument {
    input: Expression,
    storage: Identifier,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct MutableDirectArgument {
    target: Expression,
    input: Expression,
    output: Identifier,
    value: DirectValue,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct MutableEncodedArgument {
    target: Expression,
    input: ArgumentBuffer,
    writeback: Identifier,
    output: OwnedBuffer,
    reader: Identifier,
    decode: Expression,
    free: Identifier,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BodyExit {
    ReturnValue,
    ThrowingReturnValue,
    ThrowingEffect,
    CompleteEffect,
}

enum Innermost<'a, 'plan> {
    Body(BodyExit),
    Factory(BodyExit),
    Initializer,
    ValueInitializer {
        lexical: &'a mut LexicalPlan<'plan, Syntax>,
        scope: Scope<'plan, Syntax>,
    },
    InitializerHandle(&'a Identifier),
    InitializerHandleValue,
    AsyncStart(&'a Identifier),
    AsyncStartValue,
}

enum Nesting<'a> {
    Exit(BodyExit),
    Binding {
        binding: &'a Identifier,
        throwing: bool,
    },
}

impl<'a, 'plan> Innermost<'a, 'plan> {
    fn nesting(&self, returns: &Return, error: &ErrorConversion) -> Nesting<'a> {
        match self {
            Self::Body(exit) | Self::Factory(exit) => Nesting::Exit(*exit),
            Self::Initializer | Self::ValueInitializer { .. } => {
                Nesting::Exit(BodyExit::CompleteEffect)
            }
            Self::InitializerHandle(handle) => Nesting::Binding {
                binding: handle,
                throwing: error.fallible(),
            },
            Self::InitializerHandleValue => Nesting::Exit(returns.exit(error.fallible())),
            Self::AsyncStart(future) => Nesting::Binding {
                binding: future,
                throwing: false,
            },
            Self::AsyncStartValue => Nesting::Exit(BodyExit::ReturnValue),
        }
    }

    fn entered(self) -> Self {
        match self {
            Self::InitializerHandle(_) => Self::InitializerHandleValue,
            Self::AsyncStart(_) => Self::AsyncStartValue,
            other => other,
        }
    }

    fn render(
        self,
        returns: &Return,
        error: &ErrorConversion,
        call: Expression,
        indent: &str,
    ) -> Result<String> {
        match self {
            Self::Body(_) => returns.body(call, error, indent),
            Self::Factory(_) => returns.factory_body(call, error, indent),
            Self::Initializer => returns.initializer_body(call, error, indent),
            Self::ValueInitializer { lexical, scope } => {
                returns.value_initializer_body(call, error, indent, lexical, scope)
            }
            Self::InitializerHandle(_) => Err(SwiftHost::unsupported("initializer argument scope")),
            Self::InitializerHandleValue => returns.initializer_value_body(call, error, indent),
            Self::AsyncStart(future) => Ok(Statement::let_value(future, call).indented(indent)),
            Self::AsyncStartValue => Ok(Statement::returns(call).indented(indent)),
        }
    }
}

enum ScopedInitializerValue<'plan> {
    Bound {
        source: String,
        reference: LocalReference<'plan, Syntax>,
    },
    Terminal(String),
}

impl<'plan> ScopedInitializerValue<'plan> {
    fn into_bound(self) -> Result<(String, LocalReference<'plan, Syntax>)> {
        match self {
            Self::Bound { source, reference } => Ok((source, reference)),
            Self::Terminal(_) => Err(Error::UnexpectedBindingShape {
                layer: "Swift lexical planner",
                shape: "scoped value initializer without a bound result",
            }),
        }
    }

    fn into_scope_body(
        self,
        lexical: &LexicalPlan<'plan, Syntax>,
        scope: Scope<'plan, Syntax>,
        indent: &str,
    ) -> Result<String> {
        match self {
            Self::Bound { source, reference } => {
                let value =
                    lexical
                        .resolve(scope, &reference)
                        .ok_or(Error::UnexpectedBindingShape {
                            layer: "Swift lexical planner",
                            shape: "nested value initializer local escaped its scope",
                        })?;
                Ok([
                    source,
                    Statement::returns(Expression::identifier(value.clone())).indented(indent),
                ]
                .join("\n"))
            }
            Self::Terminal(source) => Ok(source),
        }
    }

    fn wrap(self, render: impl FnOnce(String) -> Result<String>) -> Result<Self> {
        match self {
            Self::Bound { source, reference } => Ok(Self::Bound {
                source: render(source)?,
                reference,
            }),
            Self::Terminal(source) => render(source).map(Self::Terminal),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Return {
    ty: Option<TypeName>,
    optional: bool,
    conversion: ReturnConversion,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum ReturnConversion {
    Direct,
    FromC(TypeName),
    Encoded(EncodedReturn),
    DirectVector {
        vector: ReturnedVector,
        free: Identifier,
    },
    ClassHandle(ClassHandle),
    CallbackHandle(CallbackHandle),
    Closure(Box<ReturnedClosure>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct EncodedReturn {
    buffer: OwnedBuffer,
    reader: Identifier,
    decode: Expression,
    free: Identifier,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ReturnedClosure {
    carrier: TypeName,
    owner: TypeName,
    binding: Identifier,
    owner_binding: Identifier,
    presence: HandlePresence,
    parameters: Vec<Parameter>,
    returns: Return,
    error: ErrorConversion,
    public_ty: TypeName,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum ErrorConversion {
    None,
    Encoded(EncodedError),
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct EncodedError {
    buffer: OwnedBuffer,
    reader: Identifier,
    decode: Expression,
    free: Identifier,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Invocation {
    symbol: String,
    parameters: Vec<Parameter>,
    arguments: Vec<Argument>,
    returns: Return,
    error: ErrorConversion,
    asynchronous: Option<AsyncCall>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReturnSignature {
    ty: Option<TypeName>,
    fallible: bool,
}

#[derive(Template)]
#[template(path = "target/swift/function.swift", escape = "none")]
struct FunctionTemplate<'a> {
    function: &'a Function,
}

#[derive(Template)]
#[template(path = "target/swift/wire.swift", escape = "none")]
struct WireTemplate;

#[derive(Template)]
#[template(path = "target/swift/async.swift", escape = "none")]
struct AsyncTemplate;

#[derive(Clone, Debug, Eq, PartialEq)]
struct AsyncCall {
    poll: Identifier,
    complete: Identifier,
    cancel: Identifier,
    free: Identifier,
}

impl Function {
    pub fn from_declaration(
        decl: &FunctionDecl<Native>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let invocation =
            Invocation::from_callable(decl.symbol(), decl.callable(), None, bridge, context)?;
        let requires_wire_runtime = invocation.requires_wire_runtime();
        let asynchronous = invocation.asynchronous();
        let (parameters, body, returns) = invocation.into_rendered("    ")?;
        Ok(Self {
            documentation: Documentation::new(decl.meta().doc(), ""),
            name: Name::new(decl.name()).function()?,
            parameters,
            body,
            returns,
            asynchronous,
            requires_wire_runtime,
        })
    }

    pub fn render(&self) -> Result<Emitted> {
        let mut source = FunctionTemplate { function: self }.render()?;
        source.push_str("\n\n");
        let emitted = Emitted::primary(source);
        let emitted = match self.requires_wire_runtime {
            true => emitted.with_aux(Self::wire_helper()?),
            false => emitted,
        };
        let emitted = match self.asynchronous {
            true => emitted.with_aux(Self::async_helper()?),
            false => emitted,
        };
        Ok(emitted)
    }

    fn name(&self) -> &Identifier {
        &self.name
    }

    fn documentation(&self) -> &Documentation {
        &self.documentation
    }

    fn parameter_list(&self) -> String {
        ParameterList::new(self.parameters.iter().map(Parameter::signature)).render("    ", "")
    }

    fn body(&self) -> &str {
        &self.body
    }

    fn returns(&self) -> &ReturnSignature {
        &self.returns
    }

    fn async_keyword(&self) -> &str {
        match self.asynchronous {
            true => " async",
            false => "",
        }
    }

    fn wire_helper() -> Result<AuxChunk> {
        let mut text = WireTemplate.render()?;
        text.push_str("\n\n");
        Ok(AuxChunk::Helper {
            id: HelperId::new(CanonicalName::single("swift_wire")),
            text: TextChunk::new(text),
        })
    }

    fn async_helper() -> Result<AuxChunk> {
        let mut text = AsyncTemplate.render()?;
        text.push_str("\n\n");
        Ok(AuxChunk::Helper {
            id: HelperId::new(CanonicalName::single("swift_async")),
            text: TextChunk::new(text),
        })
    }
}

impl AssociatedFunction {
    pub fn from_methods(
        methods: &[MethodDecl<Native, NativeSymbol>],
        receiver: Option<Receiver>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<AssociatedFunctions> {
        methods
            .iter()
            .filter(|method| method.callable().receiver().is_some() == receiver.is_some())
            .try_fold(
                AssociatedFunctions::default(),
                |functions, method| match Self::from_method(
                    method,
                    receiver.clone(),
                    bridge,
                    context,
                ) {
                    Ok(function) => Ok(functions.with_function(function)),
                    Err(error) => functions.with_unsupported_method(method, error),
                },
            )
    }

    pub fn from_value_methods(
        methods: &[MethodDecl<Native, NativeSymbol>],
        value_type: ValueType,
        has_empty_initializer: bool,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<ValueFunctions> {
        methods
            .iter()
            .filter(|method| method.callable().receiver().is_none())
            .try_fold(ValueFunctions::default(), |functions, method| {
                let invocation = Self::method_invocation(method, None, bridge, context)?;
                if value_type.accepts_return(method.callable().returns()) {
                    let has_empty_initializer = has_empty_initializer
                        || functions
                            .initializers
                            .iter()
                            .any(Initializer::accepts_empty_call);
                    return match Initializer::from_value_method(
                        method,
                        value_type,
                        has_empty_initializer,
                        invocation,
                    ) {
                        Ok(initializer) => Ok(functions.with_initializer(initializer)),
                        Err(error) => functions.with_unsupported_method(method, error),
                    };
                }
                match Self::from_parts(
                    Documentation::new(method.meta().doc(), "    "),
                    true,
                    false,
                    Name::new(method.name()).function()?,
                    invocation,
                ) {
                    Ok(function) => Ok(functions.with_function(function)),
                    Err(error) => functions.with_unsupported_method(method, error),
                }
            })
    }

    pub fn from_method(
        method: &MethodDecl<Native, NativeSymbol>,
        receiver: Option<Receiver>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let is_static = receiver.is_none();
        Self::from_parts(
            Documentation::new(method.meta().doc(), "    "),
            is_static,
            receiver
                .as_ref()
                .is_some_and(|receiver| receiver.requires_mutating(method.callable().receiver())),
            Name::new(method.name()).function()?,
            Self::method_invocation(method, receiver, bridge, context)?,
        )
    }

    pub fn documentation(&self) -> &Documentation {
        &self.documentation
    }

    pub fn static_keyword(&self) -> &str {
        match self.is_static {
            true => "static ",
            false => "",
        }
    }

    pub fn mutating_keyword(&self) -> &str {
        match self.mutating {
            true => "mutating ",
            false => "",
        }
    }

    pub fn name(&self) -> &Identifier {
        &self.name
    }

    pub fn parameter_list(&self) -> String {
        ParameterList::new(self.parameters.iter().map(Parameter::signature))
            .render("        ", "    ")
    }

    pub fn body(&self) -> &str {
        &self.body
    }

    pub fn returns(&self) -> &ReturnSignature {
        &self.returns
    }

    pub fn async_keyword(&self) -> &str {
        match self.asynchronous {
            true => " async",
            false => "",
        }
    }

    pub fn requires_wire_runtime(&self) -> bool {
        self.requires_wire_runtime
    }

    pub fn requires_async_runtime(&self) -> bool {
        self.asynchronous
    }

    pub fn wire_helper() -> Result<AuxChunk> {
        Function::wire_helper()
    }

    pub fn async_helper() -> Result<AuxChunk> {
        Function::async_helper()
    }

    fn from_parts(
        documentation: Documentation,
        is_static: bool,
        mutating: bool,
        name: Identifier,
        invocation: Invocation,
    ) -> Result<Self> {
        let requires_wire_runtime = invocation.requires_wire_runtime();
        let asynchronous = invocation.asynchronous();
        let (parameters, body, returns) = invocation.into_rendered("        ")?;
        Ok(Self {
            documentation,
            is_static,
            mutating,
            name,
            parameters,
            body,
            returns,
            asynchronous,
            requires_wire_runtime,
        })
    }

    fn method_invocation(
        method: &MethodDecl<Native, NativeSymbol>,
        receiver: Option<Receiver>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Invocation> {
        Invocation::from_callable(
            method.target(),
            method.callable(),
            receiver,
            bridge,
            context,
        )
    }
}

impl AssociatedFunctions {
    pub fn into_parts(self) -> (Vec<AssociatedFunction>, Vec<Diagnostic>) {
        (self.functions, self.diagnostics)
    }

    fn with_function(mut self, function: AssociatedFunction) -> Self {
        self.functions.push(function);
        self
    }

    fn with_unsupported_method(
        mut self,
        method: &MethodDecl<Native, NativeSymbol>,
        error: Error,
    ) -> Result<Self> {
        match error {
            Error::UnsupportedTarget { shape, .. } | Error::UnsupportedCAbi { shape } => {
                self.diagnostics.push(Diagnostic::new(format!(
                    "method {}: {}",
                    Name::new(method.name()).function()?,
                    shape
                )));
                Ok(self)
            }
            other => Err(other),
        }
    }
}

impl ValueFunctions {
    pub fn into_parts(self) -> (Vec<Initializer>, Vec<AssociatedFunction>, Vec<Diagnostic>) {
        (self.initializers, self.functions, self.diagnostics)
    }

    fn with_initializer(mut self, initializer: Initializer) -> Self {
        self.initializers.push(initializer);
        self
    }

    fn with_function(mut self, function: AssociatedFunction) -> Self {
        self.functions.push(function);
        self
    }

    fn with_unsupported_method(
        mut self,
        method: &MethodDecl<Native, NativeSymbol>,
        error: Error,
    ) -> Result<Self> {
        match error {
            Error::UnsupportedTarget { shape, .. } | Error::UnsupportedCAbi { shape } => {
                self.diagnostics.push(Diagnostic::new(format!(
                    "method {}: {}",
                    Name::new(method.name()).function()?,
                    shape
                )));
                Ok(self)
            }
            other => Err(other),
        }
    }
}

impl ValueType {
    pub const fn record(id: RecordId) -> Self {
        Self::Record(id)
    }

    pub const fn enumeration(id: EnumId) -> Self {
        Self::Enum(id)
    }

    fn constructed_type(self) -> ConstructedType {
        match self {
            Self::Record(_) => ConstructedType::Record,
            Self::Enum(_) => ConstructedType::Enum,
        }
    }

    fn accepts_return(self, returns: Option<&Crossing<Native>>) -> bool {
        match returns {
            Some(Crossing::Direct(ty)) => self.accepts_direct(ty),
            Some(Crossing::Encoded(encoded)) => self.accepts_type_ref(encoded.ty()),
            _ => false,
        }
    }

    fn accepts_direct(self, ty: &DirectValueType) -> bool {
        match (self, ty) {
            (Self::Record(expected), DirectValueType::Record(actual)) => expected == *actual,
            (Self::Enum(expected), DirectValueType::Enum(actual)) => expected == *actual,
            _ => false,
        }
    }

    fn accepts_type_ref(self, ty: &TypeRef) -> bool {
        match (self, ty) {
            (Self::Record(expected), TypeRef::Record(actual)) => expected == *actual,
            (Self::Enum(expected), TypeRef::Enum(actual)) => expected == *actual,
            (_, TypeRef::Optional(inner)) => self.accepts_type_ref(inner),
            _ => false,
        }
    }
}

impl Initializer {
    pub fn from_class_declarations(
        initializers: &[InitializerDecl<Native>],
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Initializers> {
        let has_default_initializer = initializers
            .iter()
            .any(|initializer| InitializerSignature::is_default_name(initializer.name()));
        let default_initializer = Self::default_declaration(
            initializers,
            ConstructedType::ClassHandle,
            has_default_initializer,
        );
        initializers
            .iter()
            .try_fold(Initializers::default(), |initializers, initializer| {
                match Self::from_declaration(
                    initializer,
                    ConstructedType::ClassHandle,
                    has_default_initializer,
                    default_initializer,
                    bridge,
                    context,
                ) {
                    Ok(rendered) => Ok(initializers.with_initializer(rendered)),
                    Err(error) => initializers.with_unsupported(initializer, error),
                }
            })
    }

    pub fn from_record_declarations(
        initializers: &[InitializerDecl<Native>],
        memberwise_has_defaults: bool,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Initializers> {
        let default_initializer = match memberwise_has_defaults {
            true => None,
            false => Self::default_declaration(initializers, ConstructedType::Record, false),
        };
        initializers
            .iter()
            .try_fold(Initializers::default(), |initializers, initializer| {
                match Self::from_declaration(
                    initializer,
                    ConstructedType::Record,
                    false,
                    default_initializer,
                    bridge,
                    context,
                ) {
                    Ok(rendered) => Ok(initializers.with_initializer(rendered)),
                    Err(error) => initializers.with_unsupported(initializer, error),
                }
            })
    }

    pub fn from_enum_declarations(
        initializers: &[InitializerDecl<Native>],
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Initializers> {
        let default_initializer =
            Self::default_declaration(initializers, ConstructedType::Enum, false);
        initializers
            .iter()
            .try_fold(Initializers::default(), |initializers, initializer| {
                match Self::from_declaration(
                    initializer,
                    ConstructedType::Enum,
                    false,
                    default_initializer,
                    bridge,
                    context,
                ) {
                    Ok(rendered) => Ok(initializers.with_initializer(rendered)),
                    Err(error) => initializers.with_unsupported(initializer, error),
                }
            })
    }

    fn default_declaration(
        initializers: &[InitializerDecl<Native>],
        constructed_type: ConstructedType,
        has_default_initializer: bool,
    ) -> Option<InitializerId> {
        initializers
            .iter()
            .filter(|initializer| {
                !initializer.callable().is_async()
                    && initializer
                        .callable()
                        .params()
                        .iter()
                        .all(|parameter| parameter.meta().default().is_some())
                    && InitializerSignature::new(
                        initializer.name(),
                        initializer.callable().params().is_empty(),
                        has_default_initializer,
                        constructed_type,
                    )
                    .is_ok_and(|signature| !signature.factory())
            })
            .min_by_key(|initializer| !InitializerSignature::is_default_name(initializer.name()))
            .map(InitializerDecl::id)
    }

    fn from_value_method(
        method: &MethodDecl<Native, NativeSymbol>,
        value_type: ValueType,
        has_empty_initializer: bool,
        invocation: Invocation,
    ) -> Result<Self> {
        if invocation.asynchronous() {
            return Self::from_async(method.name(), method.meta().doc(), invocation);
        }
        let constructed_type = value_type.constructed_type();
        let effect = InitializerEffect::new(constructed_type, &invocation);
        let requires_wire_runtime = invocation.requires_wire_runtime();
        let factory_return = invocation.returns.factory_type(constructed_type)?;
        let signature = if has_empty_initializer
            && invocation
                .parameters
                .iter()
                .all(|parameter| parameter.default.is_some())
        {
            InitializerSignature::NamedFactory {
                name: Name::new(method.name()).function()?,
            }
        } else {
            InitializerSignature::new(
                method.name(),
                invocation.parameters.is_empty(),
                false,
                constructed_type,
            )?
        };
        let (parameters, body) = match signature.factory() {
            true => invocation.into_factory_rendered("        ")?,
            false => invocation.into_value_initializer_rendered("        ")?,
        };
        Ok(Self {
            documentation: Documentation::new(method.meta().doc(), "    "),
            signature,
            parameters,
            body,
            factory_return,
            effect,
            requires_wire_runtime,
        })
    }

    fn from_declaration(
        initializer: &InitializerDecl<Native>,
        constructed_type: ConstructedType,
        has_default_initializer: bool,
        default_initializer: Option<InitializerId>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let invocation = Invocation::from_callable(
            initializer.symbol(),
            initializer.callable(),
            None,
            bridge,
            context,
        )?;
        if invocation.asynchronous() {
            return Self::from_async(initializer.name(), initializer.meta().doc(), invocation);
        }
        let effect = InitializerEffect::new(constructed_type, &invocation);
        let requires_wire_runtime = invocation.requires_wire_runtime();
        let factory_return = invocation.returns.factory_type(constructed_type)?;
        let signature = if invocation
            .parameters
            .iter()
            .all(|parameter| parameter.default.is_some())
            && default_initializer != Some(initializer.id())
        {
            InitializerSignature::NamedFactory {
                name: Name::new(initializer.name()).function()?,
            }
        } else {
            InitializerSignature::new(
                initializer.name(),
                invocation.parameters.is_empty(),
                has_default_initializer,
                constructed_type,
            )?
        };
        let (parameters, body) = match signature.factory() {
            true => invocation.into_factory_rendered("        ")?,
            false => match constructed_type {
                ConstructedType::ClassHandle => invocation.into_initializer_rendered("        ")?,
                ConstructedType::Record | ConstructedType::Enum => {
                    invocation.into_value_initializer_rendered("        ")?
                }
            },
        };
        Ok(Self {
            documentation: Documentation::new(initializer.meta().doc(), "    "),
            signature,
            parameters,
            body,
            factory_return,
            effect,
            requires_wire_runtime,
        })
    }

    fn from_async(
        name: &CanonicalName,
        documentation: Option<&DocComment>,
        invocation: Invocation,
    ) -> Result<Self> {
        let requires_wire_runtime = invocation.requires_wire_runtime();
        let (parameters, body, returns) = invocation.into_rendered("        ")?;
        Ok(Self {
            documentation: Documentation::new(documentation, "    "),
            signature: InitializerSignature::NamedFactory {
                name: Name::new(name).function()?,
            },
            parameters,
            body,
            factory_return: returns
                .ty
                .ok_or(SwiftHost::unsupported("void async initializer"))?,
            effect: InitializerEffect::Asynchronous,
            requires_wire_runtime,
        })
    }

    pub fn documentation(&self) -> &Documentation {
        &self.documentation
    }

    pub fn factory(&self) -> bool {
        self.signature.factory()
    }

    pub fn accepts_empty_call(&self) -> bool {
        !self.factory()
            && self
                .parameters
                .iter()
                .all(|parameter| parameter.default.is_some())
    }

    pub fn name(&self) -> &Identifier {
        self.signature.name()
    }

    pub fn factory_return(&self) -> &TypeName {
        &self.factory_return
    }

    pub fn parameter_list(&self) -> String {
        self.signature
            .parameter_list(&self.parameters, "        ", "    ")
    }

    pub fn failable_marker(&self) -> &str {
        self.effect.failable_marker()
    }

    pub fn effect_keywords(&self) -> &str {
        self.effect.keywords()
    }

    pub fn body(&self) -> &str {
        &self.body
    }

    pub fn requires_wire_runtime(&self) -> bool {
        self.requires_wire_runtime
    }

    pub fn requires_async_runtime(&self) -> bool {
        self.effect == InitializerEffect::Asynchronous
    }
}

impl InitializerSignature {
    fn new(
        name: &CanonicalName,
        no_parameters: bool,
        has_default_initializer: bool,
        constructed_type: ConstructedType,
    ) -> Result<Self> {
        match constructed_type {
            ConstructedType::ClassHandle => {
                if Self::is_default_name(name) || (!has_default_initializer && no_parameters) {
                    Ok(Self::Default)
                } else if no_parameters {
                    Ok(Self::NamedFactory {
                        name: Name::new(name).function()?,
                    })
                } else {
                    Ok(Self::NamedInit {
                        label: Name::new(name).function()?,
                    })
                }
            }
            ConstructedType::Record => {
                if Self::is_default_name(name) || no_parameters {
                    Ok(Self::NamedFactory {
                        name: Name::new(name).function()?,
                    })
                } else {
                    Ok(Self::NamedInit {
                        label: Name::new(name).function()?,
                    })
                }
            }
            ConstructedType::Enum => {
                if Self::is_default_name(name) {
                    Ok(Self::Default)
                } else if no_parameters {
                    Ok(Self::NamedFactory {
                        name: Name::new(name).function()?,
                    })
                } else {
                    Ok(Self::NamedInit {
                        label: Name::new(name).function()?,
                    })
                }
            }
        }
    }

    fn factory(&self) -> bool {
        matches!(self, Self::NamedFactory { .. })
    }

    fn name(&self) -> &Identifier {
        match self {
            Self::NamedFactory { name } => name,
            Self::Default | Self::NamedInit { .. } => unreachable!(),
        }
    }

    fn parameter_list(
        &self,
        parameters: &[Parameter],
        parameter_indent: &str,
        closing_indent: &str,
    ) -> String {
        let parameters = match self {
            Self::Default | Self::NamedFactory { .. } => {
                ParameterList::new(parameters.iter().map(Parameter::signature))
            }
            Self::NamedInit { label } => {
                ParameterList::new(parameters.split_first().into_iter().flat_map(
                    |(first, rest)| {
                        std::iter::once(format!("{label} {}", first.signature()))
                            .chain(rest.iter().map(Parameter::signature))
                    },
                ))
            }
        };
        parameters.render(parameter_indent, closing_indent)
    }

    fn is_default_name(name: &CanonicalName) -> bool {
        name.parts().len() == 1 && name.parts()[0].as_str() == "new"
    }
}

impl InitializerEffect {
    fn new(constructed_type: ConstructedType, invocation: &Invocation) -> Self {
        match (
            constructed_type,
            invocation.error.fallible(),
            invocation.returns.optional(),
        ) {
            (_, true, _) => Self::Throwing,
            (ConstructedType::Record | ConstructedType::Enum, false, true) => Self::Failable,
            _ => Self::Plain,
        }
    }

    fn failable_marker(self) -> &'static str {
        match self {
            Self::Failable => "?",
            Self::Plain | Self::Throwing | Self::Asynchronous => "",
        }
    }

    fn keywords(self) -> &'static str {
        match self {
            Self::Throwing => " throws",
            Self::Asynchronous => " async throws",
            Self::Plain | Self::Failable => "",
        }
    }
}

impl Initializers {
    pub fn into_parts(self) -> (Vec<Initializer>, Vec<Diagnostic>) {
        (self.initializers, self.diagnostics)
    }

    fn with_initializer(mut self, initializer: Initializer) -> Self {
        self.initializers.push(initializer);
        self
    }

    fn with_unsupported(
        mut self,
        initializer: &InitializerDecl<Native>,
        error: Error,
    ) -> Result<Self> {
        match error {
            Error::UnsupportedTarget { shape, .. } | Error::UnsupportedCAbi { shape } => {
                self.diagnostics.push(Diagnostic::new(format!(
                    "initializer {}: {}",
                    Name::new(initializer.name()).function()?,
                    shape
                )));
                Ok(self)
            }
            other => Err(other),
        }
    }
}

impl Receiver {
    pub fn direct() -> Self {
        Self {
            kind: ReceiverKind::Value,
            argument: Argument::Direct(Expression::member("self", "cValue")),
            mutable_argument: None,
        }
    }

    pub fn direct_record(
        id: RecordId,
        name: &CanonicalName,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let value = DirectValue::new(&DirectValueType::Record(id), bridge, context)?;
        let target = Expression::new("self");
        let input = value.c_value(target.clone());
        Ok(Self {
            kind: ReceiverKind::Value,
            argument: Argument::Direct(input.clone()),
            mutable_argument: Some(Argument::MutableDirect(MutableDirectArgument::new(
                &Name::new(name),
                target,
                input,
                value,
            )?)),
        })
    }

    pub fn encoded(
        name: &CanonicalName,
        read: &ReadPlan,
        write: &WritePlan,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let source = Name::new(name);
        Ok(Self {
            kind: ReceiverKind::Value,
            argument: Argument::Encoded(EncodedArgument::new(
                &source,
                write,
                Expression::new("self"),
                context,
            )?),
            mutable_argument: Some(Argument::MutableEncoded(MutableEncodedArgument::new(
                &source,
                write,
                read,
                Expression::new("self"),
                Expression::new("self"),
                bridge,
                context,
            )?)),
        })
    }

    pub fn class_handle() -> Self {
        Self {
            kind: ReceiverKind::Handle,
            argument: Argument::Direct(Expression::member("self", "handle")),
            mutable_argument: None,
        }
    }

    fn accepts(&self, receive: Receive) -> bool {
        match (receive, self.kind) {
            (Receive::ByValue | Receive::ByRef, _) => true,
            (Receive::ByMutRef, ReceiverKind::Handle) => true,
            (Receive::ByMutRef, ReceiverKind::Value) => self.mutable_argument.is_some(),
        }
    }

    fn argument(self) -> Argument {
        self.argument
    }

    fn mutable_argument(self) -> Result<Argument> {
        self.mutable_argument
            .ok_or(SwiftHost::unsupported("mutable value receiver"))
    }

    fn requires_mutating(&self, receive: Option<Receive>) -> bool {
        matches!(
            (receive, self.kind),
            (Some(Receive::ByMutRef), ReceiverKind::Value)
        )
    }
}

impl Invocation {
    pub fn from_callable(
        symbol: &NativeSymbol,
        callable: &Signature<Native>,
        receiver: Option<Receiver>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        Self::check_receiver(callable, receiver.as_ref())?;
        let c_function = Self::c_function(symbol, bridge)?;
        let (return_function, asynchronous) = match callable.execution() {
            None => (c_function, None),
            Some(native::AsyncProtocol::PollHandle {
                poll,
                complete,
                cancel,
                free,
                ..
            }) => (
                Self::c_function(complete, bridge)?,
                Some(AsyncCall::new(poll, complete, cancel, free)?),
            ),
            Some(_) => {
                return Err(SwiftHost::unsupported("async function protocol"));
            }
        };
        ErrorConversion::check_outcome(callable.error(), return_function)?;
        let error = ErrorConversion::from_error(callable.error(), bridge, context)?;
        let parameters = callable
            .params()
            .iter()
            .map(|parameter| Parameter::from_decl(parameter, bridge, context))
            .collect::<Result<Vec<_>>>()?;
        let receiver_argument = receiver
            .map(|receiver| match callable.receiver() {
                Some(Receive::ByMutRef) if receiver.kind == ReceiverKind::Value => {
                    receiver.mutable_argument()
                }
                Some(_) => Ok(receiver.argument()),
                None => Err(SwiftHost::unsupported("method receiver mismatch")),
            })
            .transpose()?;
        let arguments = receiver_argument
            .into_iter()
            .chain(parameters.iter().map(Parameter::argument))
            .collect::<Vec<_>>();
        let returns = ReturnPlan { bridge, context }.returns(callable.returns())?;
        Self::check_mutable_value_arguments(&arguments, &returns, &error, asynchronous.as_ref())?;
        Ok(Self {
            symbol: c_function.name().to_owned(),
            parameters,
            arguments,
            returns,
            error,
            asynchronous,
        })
    }

    pub fn proxy(
        callable: &Signature<Native>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<String> {
        let parameters = callable
            .params()
            .iter()
            .map(|parameter| Parameter::from_decl(parameter, bridge, context))
            .collect::<Result<Vec<_>>>()?;
        let arguments = std::iter::once(Argument::Direct(Expression::member(
            "self.handle",
            "handle",
        )))
        .chain(parameters.iter().map(Parameter::argument))
        .collect();
        Self {
            symbol: "invoke".to_owned(),
            parameters,
            arguments,
            returns: ReturnPlan { bridge, context }.returns(callable.returns())?,
            error: ErrorConversion::None,
            asynchronous: None,
        }
        .render_body("        ", false)
    }

    pub fn into_rendered(self, indent: &str) -> Result<(Vec<Parameter>, String, ReturnSignature)> {
        let fallible = self.error.fallible() || self.asynchronous();
        let body = self.render_body(indent, fallible)?;
        let returns = self.returns.signature(fallible);
        Ok((self.parameters, body, returns))
    }

    fn into_initializer_rendered(self, indent: &str) -> Result<(Vec<Parameter>, String)> {
        let body = self.render_initializer_body(indent)?;
        Ok((self.parameters, body))
    }

    fn into_value_initializer_rendered(self, indent: &str) -> Result<(Vec<Parameter>, String)> {
        let body = self.render_value_initializer_body(indent)?;
        Ok((self.parameters, body))
    }

    fn into_factory_rendered(self, indent: &str) -> Result<(Vec<Parameter>, String)> {
        let body = self.render_factory_body(indent, self.error.fallible())?;
        Ok((self.parameters, body))
    }

    pub fn requires_wire_runtime(&self) -> bool {
        self.arguments.iter().any(Argument::requires_wire_runtime)
            || self.returns.requires_wire_runtime()
            || self.error.requires_wire_runtime()
    }

    pub fn asynchronous(&self) -> bool {
        self.asynchronous.is_some()
    }

    fn render_body(&self, indent: &str, fallible: bool) -> Result<String> {
        let body = match &self.asynchronous {
            Some(asynchronous) => self.render_async_body(asynchronous, indent)?,
            None => Self::render_scoped(
                &self.arguments,
                &self.returns,
                &self.error,
                self.call(),
                indent,
                Innermost::Body(self.returns.exit(fallible)),
            )?,
        };
        Ok(body)
    }

    fn render_initializer_body(&self, indent: &str) -> Result<String> {
        if Self::has_scoped_arguments(&self.arguments) {
            let handle = GeneratedLocal::ReturnHandle.identifier()?;
            let setup = Self::render_scoped(
                &self.arguments,
                &self.returns,
                &self.error,
                self.call(),
                indent,
                Innermost::InitializerHandle(&handle),
            )?;
            let assign = Statement::assign(
                Expression::member("self", "handle"),
                Expression::identifier(handle),
            )
            .indented(indent);
            return Ok([setup, assign].join("\n"));
        }
        Self::render_scoped(
            &self.arguments,
            &self.returns,
            &self.error,
            self.call(),
            indent,
            Innermost::Initializer,
        )
    }

    fn render_value_initializer_body(&self, indent: &str) -> Result<String> {
        with_lexical_plan::<Syntax, _>(|lexical| {
            self.render_value_initializer_body_with(indent, lexical)
        })
    }

    fn render_value_initializer_body_with<'plan>(
        &self,
        indent: &str,
        lexical: &mut LexicalPlan<'plan, Syntax>,
    ) -> Result<String> {
        let scope = self.reserve_value_initializer_parameters(lexical)?;
        if Self::has_scoped_arguments(&self.arguments) {
            let (setup, reference) = Self::render_scoped_value_initializer_value(
                &self.arguments,
                &self.returns,
                &self.error,
                self.call(),
                indent,
                lexical,
                scope,
            )?
            .into_bound()?;
            let assign = Return::assign_initializer_reference(
                lexical,
                scope,
                reference,
                indent,
                self.returns.optional(),
            )?;
            return Ok([setup, assign].join("\n"));
        }
        Self::render_scoped(
            &self.arguments,
            &self.returns,
            &self.error,
            self.call(),
            indent,
            Innermost::ValueInitializer { lexical, scope },
        )
    }

    fn reserve_value_initializer_parameters<'plan>(
        &self,
        lexical: &mut LexicalPlan<'plan, Syntax>,
    ) -> Result<Scope<'plan, Syntax>> {
        let scope = lexical.root();
        self.parameters.iter().try_for_each(|parameter| {
            lexical
                .reserve_external(scope, parameter.name.clone())
                .map(|_| ())
                .ok_or(Error::UnexpectedBindingShape {
                    layer: "Swift lexical planner",
                    shape: "duplicate value initializer parameter",
                })
        })?;
        Ok(scope)
    }

    fn render_factory_body(&self, indent: &str, fallible: bool) -> Result<String> {
        Self::render_scoped(
            &self.arguments,
            &self.returns,
            &self.error,
            self.call(),
            indent,
            Innermost::Factory(self.returns.exit(fallible)),
        )
    }

    fn has_scoped_arguments(arguments: &[Argument]) -> bool {
        arguments.iter().any(Argument::uses_scope)
    }

    fn render_scoped(
        arguments: &[Argument],
        returns: &Return,
        error: &ErrorConversion,
        call: Expression,
        indent: &str,
        innermost: Innermost<'_, '_>,
    ) -> Result<String> {
        let Some((argument, rest)) = arguments.split_first() else {
            return innermost.render(returns, error, call, indent);
        };
        let nested = format!("{indent}    ");
        match argument {
            Argument::BorrowedDirect(argument) => Ok(argument.wrap(
                Self::render_scoped(rest, returns, error, call, indent, innermost)?,
                indent,
            )),
            Argument::Closure(argument) => Ok(argument.wrap(
                Self::render_scoped(rest, returns, error, call, indent, innermost)?,
                indent,
            )),
            Argument::Direct(_) => {
                Self::render_scoped(rest, returns, error, call, indent, innermost)
            }
            Argument::MutableDirect(argument) => argument.wrap(
                Self::render_scoped(rest, returns, error, call, &nested, innermost)?,
                indent,
            ),
            Argument::MutableEncoded(argument) => argument.wrap(
                Self::render_scoped(rest, returns, error, call, &nested, innermost)?,
                indent,
            ),
            Argument::Encoded(argument) => {
                let nesting = innermost.nesting(returns, error);
                let body =
                    Self::render_scoped(rest, returns, error, call, &nested, innermost.entered())?;
                Ok(match nesting {
                    Nesting::Exit(exit) => argument.wrap(body, indent, exit),
                    Nesting::Binding { binding, throwing } => {
                        argument.bind(binding, body, indent, throwing)
                    }
                })
            }
            Argument::DirectVector(argument) => {
                let nesting = innermost.nesting(returns, error);
                let body =
                    Self::render_scoped(rest, returns, error, call, &nested, innermost.entered())?;
                Ok(match nesting {
                    Nesting::Exit(exit) => {
                        argument.wrap_result(body, indent, exit.returns_value(), exit.throws())
                    }
                    Nesting::Binding { binding, throwing } => {
                        argument.wrap_binding(binding, body, indent, throwing)
                    }
                })
            }
        }
    }

    fn render_scoped_value_initializer_value<'plan>(
        arguments: &[Argument],
        returns: &Return,
        error: &ErrorConversion,
        call: Expression,
        indent: &str,
        lexical: &mut LexicalPlan<'plan, Syntax>,
        scope: Scope<'plan, Syntax>,
    ) -> Result<ScopedInitializerValue<'plan>> {
        match arguments.split_first() {
            Some((Argument::BorrowedDirect(argument), rest)) => {
                Self::render_scoped_value_initializer_value(
                    rest, returns, error, call, indent, lexical, scope,
                )?
                .wrap(|source| Ok(argument.wrap(source, indent)))
            }
            Some((Argument::Encoded(argument), rest)) => {
                let declaration = lexical
                    .allocate(scope, &GeneratedLocal::ReturnBuffer.suffixed_stem("value"))?;
                let closure = lexical.child(scope, ScopeForm::Closure);
                let nested_indent = format!("{indent}    ");
                let body = Self::render_scoped_value_initializer_value(
                    rest,
                    returns,
                    error,
                    call,
                    &nested_indent,
                    lexical,
                    closure,
                )?
                .into_scope_body(lexical, closure, &nested_indent)?;
                let (source, reference) = lexical
                    .declare(declaration, |binding| {
                        argument.bind(binding, body, indent, error.fallible())
                    })
                    .into_parts();
                Ok(ScopedInitializerValue::Bound { source, reference })
            }
            Some((Argument::MutableDirect(_) | Argument::MutableEncoded(_), _)) => {
                Err(SwiftHost::unsupported("mutable value initializer argument"))
            }
            Some((Argument::DirectVector(argument), rest)) => {
                let declaration = lexical
                    .allocate(scope, &GeneratedLocal::ReturnBuffer.suffixed_stem("value"))?;
                let closure = lexical.child(scope, ScopeForm::Closure);
                let nested_indent = format!("{indent}    ");
                let body = Self::render_scoped_value_initializer_value(
                    rest,
                    returns,
                    error,
                    call,
                    &nested_indent,
                    lexical,
                    closure,
                )?
                .into_scope_body(lexical, closure, &nested_indent)?;
                let (source, reference) = lexical
                    .declare(declaration, |binding| {
                        argument.wrap_binding(binding, body, indent, error.fallible())
                    })
                    .into_parts();
                Ok(ScopedInitializerValue::Bound { source, reference })
            }
            Some((Argument::Closure(argument), rest)) => {
                Self::render_scoped_value_initializer_value(
                    rest, returns, error, call, indent, lexical, scope,
                )?
                .wrap(|source| Ok(argument.wrap(source, indent)))
            }
            Some((Argument::Direct(_), rest)) => Self::render_scoped_value_initializer_value(
                rest, returns, error, call, indent, lexical, scope,
            ),
            None => returns
                .body(call, error, indent)
                .map(ScopedInitializerValue::Terminal),
        }
    }

    fn render_async_body(&self, asynchronous: &AsyncCall, indent: &str) -> Result<String> {
        let future = GeneratedLocal::FutureHandle.identifier()?;
        let start = Self::render_scoped(
            &self.arguments,
            &self.returns,
            &self.error,
            self.call(),
            indent,
            Innermost::AsyncStart(&future),
        )?;
        let complete =
            asynchronous.body_from_future(&future, &self.returns, &self.error, indent)?;
        Ok([start, complete]
            .into_iter()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\n"))
    }

    fn call(&self) -> Expression {
        Expression::call_with_layout(
            &self.symbol,
            self.arguments
                .iter()
                .flat_map(Argument::arguments)
                .collect::<ArgumentList>(),
            "    ",
            "",
        )
    }

    fn c_function<'bridge>(
        symbol: &NativeSymbol,
        bridge: &'bridge CBridgeContract,
    ) -> Result<&'bridge CFunction> {
        bridge
            .functions()
            .iter()
            .find(|function| function.name() == symbol.name().as_str())
            .ok_or(Error::BrokenBridgeContract {
                bridge: SwiftHost::TARGET,
                invariant: "missing C function for Swift function",
            })
    }

    fn check_receiver(callable: &Signature<Native>, receiver: Option<&Receiver>) -> Result<()> {
        match (callable.receiver(), receiver) {
            (None, None) => Ok(()),
            (Some(receive), Some(receiver)) if receiver.accepts(receive) => Ok(()),
            (Some(Receive::ByMutRef), Some(receiver)) if receiver.kind == ReceiverKind::Value => {
                Err(SwiftHost::unsupported("mutable value receiver"))
            }
            _ => Err(SwiftHost::unsupported("method receiver mismatch")),
        }
    }

    fn check_mutable_value_arguments(
        arguments: &[Argument],
        returns: &Return,
        error: &ErrorConversion,
        asynchronous: Option<&AsyncCall>,
    ) -> Result<()> {
        if !arguments.iter().any(Argument::mutable_value) {
            return Ok(());
        }
        if returns.ty.is_some() {
            return Err(SwiftHost::unsupported("mutable value with return value"));
        }
        if error.fallible() {
            return Err(SwiftHost::unsupported("mutable value with error channel"));
        }
        if asynchronous.is_some() {
            return Err(SwiftHost::unsupported("mutable value with async execution"));
        }
        Ok(())
    }
}

impl Parameter {
    fn from_decl(
        decl: &Param<Native>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let source_name = Name::new(decl.name());
        let name = source_name.parameter()?;
        let default = decl
            .meta()
            .default()
            .map(|default| match decl.crossing().as_closure() {
                None => {
                    let ty = decl.crossing().value_type().ok_or_else(|| {
                        SwiftHost::unsupported("default value for this parameter type")
                    })?;
                    DefaultExpression::render(&ty, default, context)
                }
                Some(closure)
                    if closure.presence() == HandlePresence::Nullable
                        && matches!(default, DefaultValue::Null) =>
                {
                    Ok(Expression::nil())
                }
                Some(_) => Err(SwiftHost::unsupported("non-null closure default")),
            })
            .transpose()?;
        let plan = ParameterPlan {
            source_name,
            name,
            default,
            bridge,
            context,
        };
        let (ty, argument) = plan.crossing(decl.crossing(), decl.receive())?;
        Ok(Self {
            name: plan.name,
            ty,
            default: plan.default,
            argument,
        })
    }

    pub fn signature(&self) -> String {
        match &self.default {
            Some(default) => format!("{}: {} = {default}", self.name, self.ty),
            None => format!("{}: {}", self.name, self.ty),
        }
    }

    fn argument(&self) -> Argument {
        self.argument.clone()
    }
}

impl Argument {
    fn arguments(&self) -> Vec<Expression> {
        match self {
            Self::Direct(argument) => vec![argument.clone()],
            Self::BorrowedDirect(argument) => argument.arguments(),
            Self::Encoded(argument) => argument.arguments(),
            Self::MutableDirect(argument) => argument.arguments(),
            Self::MutableEncoded(argument) => argument.arguments(),
            Self::DirectVector(argument) => argument.arguments(),
            Self::Closure(argument) => argument.arguments(),
        }
    }

    fn requires_wire_runtime(&self) -> bool {
        matches!(self, Self::Encoded(_) | Self::MutableEncoded(_))
    }

    fn uses_scope(&self) -> bool {
        matches!(
            self,
            Self::BorrowedDirect(_)
                | Self::Encoded(_)
                | Self::MutableDirect(_)
                | Self::MutableEncoded(_)
                | Self::DirectVector(_)
        )
    }

    fn mutable_value(&self) -> bool {
        matches!(self, Self::MutableDirect(_) | Self::MutableEncoded(_))
    }
}

impl BorrowedDirectArgument {
    fn new(source_name: &Name, input: Expression) -> Result<Self> {
        Ok(Self {
            input,
            storage: source_name.generated("storage")?,
        })
    }

    fn arguments(&self) -> Vec<Expression> {
        vec![Expression::address(Expression::identifier(
            self.storage.clone(),
        ))]
    }

    fn wrap(&self, body: String, indent: &str) -> String {
        [
            Statement::inferred_var(&self.storage, self.input.clone()).indented(indent),
            body,
        ]
        .join("\n")
    }
}

impl EncodedArgument {
    pub fn new(
        source_name: &Name,
        plan: &WritePlan,
        current: Expression,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let buffer = ArgumentBuffer::new(source_name)?;
        let write = plan
            .render_with(&mut Writer::new(buffer.writer().clone(), current, context))
            .into_iter()
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .map(WriteStatement::into_statement)
            .collect::<Vec<_>>();
        Ok(Self {
            buffer: buffer.with_statements(write),
        })
    }

    pub fn arguments(&self) -> Vec<Expression> {
        vec![self.buffer.span_argument()]
    }

    pub fn wrap(&self, body: String, indent: &str, exit: BodyExit) -> String {
        let body = Statement::new(body);
        format!(
            "{}\n{}",
            self.buffer.bytes_statement().indented(indent),
            match exit {
                BodyExit::ReturnValue => self.buffer.returning_scope(body, indent, false),
                BodyExit::ThrowingReturnValue => self.buffer.returning_scope(body, indent, true),
                BodyExit::ThrowingEffect => self.buffer.effect_scope(body, indent, true),
                BodyExit::CompleteEffect => self.buffer.effect_scope(body, indent, false),
            }
        )
    }

    fn bind(&self, binding: &Identifier, body: String, indent: &str, throwing: bool) -> String {
        let body = Statement::new(body);
        format!(
            "{}\n{}",
            self.buffer.bytes_statement().indented(indent),
            self.buffer.binding_scope(binding, body, indent, throwing)
        )
    }
}

impl MutableDirectArgument {
    fn new(
        source_name: &Name,
        target: Expression,
        input: Expression,
        value: DirectValue,
    ) -> Result<Self> {
        Ok(Self {
            target,
            input,
            output: source_name.generated("out")?,
            value,
        })
    }

    fn arguments(&self) -> Vec<Expression> {
        vec![Expression::address(Expression::identifier(
            self.output.clone(),
        ))]
    }

    fn wrap(&self, body: String, indent: &str) -> Result<String> {
        let output = Expression::identifier(self.output.clone());
        Ok([
            Statement::var_value(&self.output, self.value.storage_type(), self.input.clone())
                .indented(indent),
            format!("{}do {{\n{}\n{}}}", indent, body, indent),
            Statement::assign(&self.target, self.value.swift_value(output)).indented(indent),
        ]
        .join("\n"))
    }
}

impl MutableEncodedArgument {
    fn new(
        source_name: &Name,
        write: &WritePlan,
        read: &ReadPlan,
        current: Expression,
        target: Expression,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let input = ArgumentBuffer::new(source_name)?;
        let write = write
            .render_with(&mut Writer::new(input.writer().clone(), current, context))
            .into_iter()
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .map(WriteStatement::into_statement)
            .collect::<Vec<_>>();
        let reader = source_name.generated("reader")?;
        let decode = read
            .render_with(&mut Reader::new(reader.clone(), context))
            .map(ReadExpression::into_expression)?;
        Ok(Self {
            target,
            input: input.with_statements(write),
            writeback: source_name.generated("writeback")?,
            output: OwnedBuffer::new(source_name.generated("out")?),
            reader,
            decode,
            free: Identifier::parse(bridge.support().buffer_free()?.name())?,
        })
    }

    fn arguments(&self) -> Vec<Expression> {
        vec![Expression::address(&self.writeback)]
    }

    fn wrap(&self, body: String, indent: &str) -> Result<String> {
        let body_indent = body
            .chars()
            .take_while(|character| *character == ' ')
            .collect::<String>();
        let lend = Statement::assign(
            Expression::member(&self.writeback, "input"),
            self.input.span_argument(),
        )
        .indented(&body_indent);
        Ok([
            self.input.bytes_statement().indented(indent),
            Statement::var_value(
                &self.writeback,
                "FfiWriteback",
                Expression::call("FfiWriteback", ArgumentList::default()),
            )
            .indented(indent),
            self.input
                .effect_scope(Statement::new(format!("{lend}\n{body}")), indent, false),
            Statement::let_value(
                self.output.binding(),
                Expression::member(&self.writeback, "output"),
            )
            .indented(indent),
            Statement::defer(self.output.free_call(&self.free)).indented(indent),
            self.writeback(indent)?,
        ]
        .join("\n"))
    }

    fn writeback(&self, indent: &str) -> Result<String> {
        self.output
            .decode(&self.reader, &self.decode)
            .map(|decode| Statement::assign(&self.target, decode).indented(indent))
    }
}

impl BodyExit {
    fn returns_value(self) -> bool {
        matches!(self, Self::ReturnValue | Self::ThrowingReturnValue)
    }

    fn throws(self) -> bool {
        matches!(self, Self::ThrowingReturnValue | Self::ThrowingEffect)
    }
}

impl AsyncCall {
    fn new(
        poll: &NativeSymbol,
        complete: &NativeSymbol,
        cancel: &NativeSymbol,
        free: &NativeSymbol,
    ) -> Result<Self> {
        Ok(Self {
            poll: Identifier::parse(poll.name().as_str())?,
            complete: Identifier::parse(complete.name().as_str())?,
            cancel: Identifier::parse(cancel.name().as_str())?,
            free: Identifier::parse(free.name().as_str())?,
        })
    }

    fn body_from_future(
        &self,
        future: &Identifier,
        returns: &Return,
        error: &ErrorConversion,
        indent: &str,
    ) -> Result<String> {
        let status = GeneratedLocal::FutureStatus.identifier()?;
        let complete_call = self.complete_call(future, &status);
        let complete_body =
            returns.async_body(complete_call, error, &status, &format!("{indent}    "))?;
        Ok(Statement::try_await_returning_trailing_closure(
            "boltffiAsyncCall",
            [
                Expression::labeled("futureHandle", future),
                Expression::labeled("poll", &self.poll),
                Expression::labeled("cancel", &self.cancel),
                Expression::labeled("free", &self.free),
            ]
            .into_iter()
            .collect::<ArgumentList>(),
            [future.clone(), status],
            complete_body,
            indent,
        ))
    }

    fn complete_call(&self, future: &Identifier, status: &Identifier) -> Expression {
        Expression::call(
            &self.complete,
            std::iter::once(Expression::identifier(future.clone()))
                .chain(std::iter::once(Expression::identifier(status.clone())))
                .collect::<ArgumentList>(),
        )
    }
}

struct ParameterPlan<'context, 'bindings> {
    source_name: Name,
    name: Identifier,
    default: Option<Expression>,
    bridge: &'context CBridgeContract,
    context: &'context RenderContext<'bindings, Native>,
}

impl ParameterPlan<'_, '_> {
    fn inout_type(&self, ty: TypeName) -> Result<TypeName> {
        if self.default.is_some() {
            return Err(SwiftHost::unsupported(
                "default value for an inout parameter",
            ));
        }
        Ok(TypeName::new(format!("inout {ty}")))
    }

    fn closure(&self, closure: &Closure<Native>) -> Result<(TypeName, Argument)> {
        let argument = ClosureArgument::new(
            &self.source_name,
            self.name.clone(),
            closure,
            self.bridge,
            self.context,
        )?;
        Ok((
            argument.parameter_ty(),
            Argument::Closure(Box::new(argument)),
        ))
    }

    fn crossing(
        &self,
        crossing: &Crossing<Native>,
        receive: Receive,
    ) -> Result<(TypeName, Argument)> {
        match crossing {
            Crossing::Direct(ty) => self.direct(ty, receive),
            Crossing::Encoded(encoded) => self.encoded(encoded, receive),
            Crossing::Handle {
                target, presence, ..
            } => self.handle(target, *presence, receive),
            Crossing::ScalarOption { primitive, .. } => self.scalar_option(*primitive),
            Crossing::DirectVec { element, shape } => self.direct_vector(element, *shape, receive),
            Crossing::Closure(closure) => self.closure(closure),
            Crossing::Custom { id, representation } => {
                let (_, argument) = self.crossing(representation, receive)?;
                Ok((
                    SwiftType::type_ref(&TypeRef::Custom(*id), self.context)?,
                    argument,
                ))
            }
        }
    }

    fn direct(&self, ty: &DirectValueType, receive: Receive) -> Result<(TypeName, Argument)> {
        if receive == Receive::ByMutRef {
            return Err(SwiftHost::unsupported("mutable direct parameter"));
        }
        let direct = DirectValue::new(ty, self.bridge, self.context)?;
        let input = direct.c_value(Expression::identifier(self.name.clone()));
        let argument = match (ty, receive) {
            (DirectValueType::Record(_), Receive::ByRef) => {
                Argument::BorrowedDirect(BorrowedDirectArgument::new(&self.source_name, input)?)
            }
            _ => Argument::Direct(input),
        };
        Ok((direct.api_type().clone(), argument))
    }

    fn encoded(&self, encoded: &Encoded<Native>, receive: Receive) -> Result<(TypeName, Argument)> {
        let shape = encoded.shape();
        if receive == Receive::ByMutRef {
            if shape != native::BufferShape::Writeback {
                return Err(SwiftHost::unsupported("mutable encoded parameter shape"));
            }
            return Ok((
                self.inout_type(SwiftType::type_ref(encoded.ty(), self.context)?)?,
                Argument::MutableEncoded(MutableEncodedArgument::new(
                    &self.source_name,
                    encoded.write(),
                    encoded.read(),
                    Expression::identifier(self.name.clone()),
                    Expression::identifier(self.name.clone()),
                    self.bridge,
                    self.context,
                )?),
            ));
        }
        if shape != native::BufferShape::Span {
            return Err(SwiftHost::unsupported("encoded parameter shape"));
        }
        Ok((
            SwiftType::type_ref(encoded.ty(), self.context)?,
            Argument::Encoded(EncodedArgument::new(
                &self.source_name,
                encoded.write(),
                Expression::identifier(self.name.clone()),
                self.context,
            )?),
        ))
    }

    fn handle(
        &self,
        target: &HandleTarget,
        presence: HandlePresence,
        receive: Receive,
    ) -> Result<(TypeName, Argument)> {
        match target {
            HandleTarget::Class(class) => {
                let handle = ClassHandle::new(*class, presence, self.context)?;
                let value = Expression::identifier(self.name.clone());
                let argument = match receive {
                    Receive::ByValue => handle.taken(value),
                    Receive::ByRef | Receive::ByMutRef => handle.parameter_argument(value),
                };
                Ok((handle.api_type(), Argument::Direct(argument)))
            }
            HandleTarget::Callback(callback) => {
                let handle = CallbackHandle::new(*callback, presence, self.context)?;
                Ok((
                    handle.api_type(),
                    Argument::Direct(handle.c_handle(Expression::identifier(self.name.clone()))),
                ))
            }
            HandleTarget::Stream(_) => Err(SwiftHost::unsupported("stream handle parameter")),
        }
    }

    fn scalar_option(&self, primitive: Primitive) -> Result<(TypeName, Argument)> {
        let option = DirectValue::scalar_option(primitive)?;
        Ok((
            option.api_type().clone(),
            Argument::Direct(option.c_value(Expression::identifier(self.name.clone()))),
        ))
    }

    fn direct_vector(
        &self,
        element: &DirectVectorElementType,
        shape: native::BufferShape,
        receive: Receive,
    ) -> Result<(TypeName, Argument)> {
        let vector = DirectVector::from_element(element, self.bridge, self.context)?;
        let ty = match receive {
            Receive::ByMutRef => self.inout_type(vector.ty().clone())?,
            _ => vector.ty().clone(),
        };
        let borrowed = vector.borrowed(&self.source_name, self.name.clone(), receive)?;
        Ok((
            ty,
            Argument::DirectVector(match shape {
                native::BufferShape::Span | native::BufferShape::SpanMut => borrowed.spanned(),
                _ => borrowed,
            }),
        ))
    }
}

impl Return {
    fn signature(&self, fallible: bool) -> ReturnSignature {
        ReturnSignature {
            ty: self.ty.clone(),
            fallible,
        }
    }

    fn exit(&self, fallible: bool) -> BodyExit {
        match (self.ty.is_some(), fallible) {
            (true, true) => BodyExit::ThrowingReturnValue,
            (true, false) => BodyExit::ReturnValue,
            (false, true) => BodyExit::ThrowingEffect,
            (false, false) => BodyExit::CompleteEffect,
        }
    }

    fn requires_wire_runtime(&self) -> bool {
        match &self.conversion {
            ReturnConversion::Encoded(_) => true,
            ReturnConversion::Closure(closure) => closure.requires_wire_runtime(),
            _ => false,
        }
    }

    fn optional(&self) -> bool {
        self.optional
    }

    fn factory_type(&self, constructed_type: ConstructedType) -> Result<TypeName> {
        match constructed_type {
            ConstructedType::ClassHandle => Ok(TypeName::new("Self")),
            ConstructedType::Record | ConstructedType::Enum => self
                .ty
                .clone()
                .ok_or(SwiftHost::unsupported("void value initializer")),
        }
    }

    fn fallible_success(&self, error: &ErrorBody) -> Option<Expression> {
        self.ty.as_ref().and(error.success.clone())
    }

    fn body(&self, call: Expression, error: &ErrorConversion, indent: &str) -> Result<String> {
        let error = error.body(call.clone(), indent)?;
        let success = self.fallible_success(&error);
        let result = match (success, error.consumes_call()) {
            (Some(value), _) => Some(self.body_for_success(value, indent)?),
            (None, false) => Some(self.body_for_value(call, indent)?),
            (None, true) => None,
        };
        Ok([Some(error.text), result]
            .into_iter()
            .flatten()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\n"))
    }

    fn async_body(
        &self,
        call: Expression,
        error: &ErrorConversion,
        status: &Identifier,
        indent: &str,
    ) -> Result<String> {
        let error = error.body(call.clone(), indent)?;
        let complete = if error.consumes_call() {
            None
        } else if self.ty.is_some() {
            let binding = self.async_complete_binding()?;
            Some((
                Some(binding.clone()),
                Statement::let_value(&binding, call).indented(indent),
            ))
        } else {
            Some((None, Statement::expression(call).indented(indent)))
        };
        let status = Self::async_status_guard(status, indent)?;
        let success = self.fallible_success(&error);
        let value = match (&self.ty, success, complete.as_ref()) {
            (_, Some(value), _) => Some(value),
            (Some(_), None, Some((Some(binding), _))) => {
                Some(Expression::identifier(binding.clone()))
            }
            _ => None,
        };
        let result = value
            .map(|value| self.body_for_success(value, indent))
            .transpose()?;
        Ok([
            Some(error.text),
            complete.map(|(_, statement)| statement),
            Some(status),
            result,
        ]
        .into_iter()
        .flatten()
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n"))
    }

    fn async_status_guard(status: &Identifier, indent: &str) -> Result<String> {
        let code = GeneratedLocal::FutureStatus.suffixed("code")?;
        let pointee_code = Expression::member(
            Expression::member(Expression::forced(status), "pointee"),
            "code",
        );
        Ok([
            Statement::let_value(&code, pointee_code).indented(indent),
            Statement::guard_else(
                Expression::equal(&code, Expression::literal(Literal::integer(0))),
                [Statement::throwing(Expression::call(
                    "FfiError",
                    [Expression::labeled(
                        "message",
                        Expression::literal(Literal::interpolated(
                            "FFI failed in async completion with code ",
                            Expression::identifier(code),
                            "",
                        )),
                    )]
                    .into_iter()
                    .collect::<ArgumentList>(),
                ))],
            )
            .indented(indent),
        ]
        .join("\n"))
    }

    fn async_complete_binding(&self) -> Result<Identifier> {
        match &self.conversion {
            ReturnConversion::Encoded(encoded) => Ok(encoded.buffer.binding().clone()),
            _ => GeneratedLocal::ReturnBuffer.identifier(),
        }
    }

    fn body_for_value(&self, value: Expression, indent: &str) -> Result<String> {
        match &self.conversion {
            ReturnConversion::Encoded(encoded) => encoded.body(value, indent),
            ReturnConversion::DirectVector { vector, free } => vector.body(value, indent, free),
            ReturnConversion::ClassHandle(handle) => handle.body(value, indent),
            ReturnConversion::CallbackHandle(handle) => handle.body(value, indent),
            ReturnConversion::Closure(closure) => closure.body(value, indent),
            ReturnConversion::Direct | ReturnConversion::FromC(_) => {
                Ok(self.statement(value).indented(indent))
            }
        }
    }

    fn body_for_success(&self, value: Expression, indent: &str) -> Result<String> {
        match &self.conversion {
            ReturnConversion::Encoded(encoded)
                if value == Expression::identifier(encoded.buffer.binding().clone()) =>
            {
                encoded.body_from_buffer(indent)
            }
            _ => self.body_for_value(value, indent),
        }
    }

    fn initializer_body(
        &self,
        call: Expression,
        error: &ErrorConversion,
        indent: &str,
    ) -> Result<String> {
        let ReturnConversion::ClassHandle(_) = &self.conversion else {
            return Err(SwiftHost::unsupported("class initializer return"));
        };
        let error = error.body(call.clone(), indent)?;
        let value = match (self.fallible_success(&error), error.consumes_call()) {
            (Some(value), _) => value,
            (None, false) => call,
            (None, true) => return Err(SwiftHost::unsupported("class initializer result")),
        };
        let assign =
            Statement::assign(Expression::member("self", "handle"), value).indented(indent);
        Ok([Some(error.text), Some(assign)]
            .into_iter()
            .flatten()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\n"))
    }

    fn initializer_value_body(
        &self,
        call: Expression,
        error: &ErrorConversion,
        indent: &str,
    ) -> Result<String> {
        let ReturnConversion::ClassHandle(_) = &self.conversion else {
            return Err(SwiftHost::unsupported("class initializer return"));
        };
        let error = error.body(call.clone(), indent)?;
        let value = match (self.fallible_success(&error), error.consumes_call()) {
            (Some(value), _) => value,
            (None, false) => call,
            (None, true) => return Err(SwiftHost::unsupported("class initializer result")),
        };
        let result = Statement::returns(value).indented(indent);
        Ok([Some(error.text), Some(result)]
            .into_iter()
            .flatten()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\n"))
    }

    fn value_initializer_body<'plan>(
        &self,
        call: Expression,
        error: &ErrorConversion,
        indent: &str,
        lexical: &mut LexicalPlan<'plan, Syntax>,
        scope: Scope<'plan, Syntax>,
    ) -> Result<String> {
        let error = error.body(call.clone(), indent)?;
        let success = self.fallible_success(&error);
        let result = match (success, error.consumes_call()) {
            (Some(value), _) => {
                Some(self.value_initializer_body_for_value(value, indent, lexical, scope)?)
            }
            (None, false) => {
                Some(self.value_initializer_body_for_value(call, indent, lexical, scope)?)
            }
            (None, true) => None,
        };
        Ok([Some(error.text), result]
            .into_iter()
            .flatten()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\n"))
    }

    fn value_initializer_body_for_value<'plan>(
        &self,
        value: Expression,
        indent: &str,
        lexical: &mut LexicalPlan<'plan, Syntax>,
        scope: Scope<'plan, Syntax>,
    ) -> Result<String> {
        match &self.conversion {
            ReturnConversion::Encoded(encoded)
                if value == Expression::identifier(encoded.buffer.binding().clone()) =>
            {
                encoded.value_initializer_body_from_buffer(indent, self.optional, lexical, scope)
            }
            ReturnConversion::Encoded(encoded) => {
                encoded.value_initializer_body(value, indent, self.optional, lexical, scope)
            }
            ReturnConversion::DirectVector { .. }
            | ReturnConversion::ClassHandle(_)
            | ReturnConversion::CallbackHandle(_)
            | ReturnConversion::Closure(_) => {
                Err(SwiftHost::unsupported("value initializer return"))
            }
            ReturnConversion::Direct | ReturnConversion::FromC(_) => {
                Self::assign_initializer_value(
                    self.expression(value),
                    indent,
                    self.optional,
                    lexical,
                    scope,
                )
            }
        }
    }

    fn assign_initializer_value<'plan>(
        value: Expression,
        indent: &str,
        optional: bool,
        lexical: &mut LexicalPlan<'plan, Syntax>,
        scope: Scope<'plan, Syntax>,
    ) -> Result<String> {
        if !optional {
            return Ok(Statement::assign("self", value).indented(indent));
        }
        let declaration =
            lexical.allocate(scope, &GeneratedLocal::ReturnBuffer.suffixed_stem("value"))?;
        let (statement, reference) = lexical
            .declare(declaration, |binding| {
                Statement::let_value(binding, value).indented(indent)
            })
            .into_parts();
        Ok([
            statement,
            Self::assign_initializer_reference(lexical, scope, reference, indent, optional)?,
        ]
        .join("\n"))
    }

    fn assign_initializer_reference<'plan>(
        lexical: &mut LexicalPlan<'plan, Syntax>,
        scope: Scope<'plan, Syntax>,
        reference: LocalReference<'plan, Syntax>,
        indent: &str,
        optional: bool,
    ) -> Result<String> {
        let source =
            lexical
                .resolve(scope, &reference)
                .cloned()
                .ok_or(Error::UnexpectedBindingShape {
                    layer: "Swift lexical planner",
                    shape: "invisible value initializer local",
                })?;
        if !optional {
            return Ok(Statement::assign("self", source).indented(indent));
        }
        let continuation = lexical.child(scope, ScopeForm::GuardContinuation);
        let declaration =
            lexical
                .shadow(continuation, &reference)
                .ok_or(Error::UnexpectedBindingShape {
                    layer: "Swift lexical planner",
                    shape: "invalid value initializer guard binding",
                })?;
        let (guard, guarded) = lexical
            .declare(declaration, |binding| {
                format!("{indent}guard let {binding} = {source} else {{ return nil }}")
            })
            .into_parts();
        let value =
            lexical
                .resolve(continuation, &guarded)
                .ok_or(Error::UnexpectedBindingShape {
                    layer: "Swift lexical planner",
                    shape: "invisible guarded value initializer local",
                })?;
        Ok([guard, Statement::assign("self", value).indented(indent)].join("\n"))
    }

    fn factory_body(
        &self,
        call: Expression,
        error: &ErrorConversion,
        indent: &str,
    ) -> Result<String> {
        let error = error.body(call.clone(), indent)?;
        let success = self.fallible_success(&error);
        let result = match (success, error.consumes_call()) {
            (Some(value), _) => Some(self.factory_body_for_value(value, indent)?),
            (None, false) => Some(self.factory_body_for_value(call, indent)?),
            (None, true) => None,
        };
        Ok([Some(error.text), result]
            .into_iter()
            .flatten()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\n"))
    }

    fn factory_body_for_value(&self, value: Expression, indent: &str) -> Result<String> {
        match &self.conversion {
            ReturnConversion::ClassHandle(handle) => handle.factory_body(value, indent),
            _ => self.body_for_value(value, indent),
        }
    }

    fn statement(&self, call: Expression) -> Statement {
        match &self.ty {
            Some(_) => Statement::returns(self.expression(call)),
            None => Statement::expression(call),
        }
    }

    fn expression(&self, call: Expression) -> Expression {
        match &self.conversion {
            ReturnConversion::Direct => call,
            ReturnConversion::FromC(ty) => Expression::call(
                ty,
                [Expression::labeled("fromC", call)]
                    .into_iter()
                    .collect::<ArgumentList>(),
            ),
            ReturnConversion::Encoded(_) => call,
            ReturnConversion::DirectVector { .. } => call,
            ReturnConversion::ClassHandle(handle) => handle.wrap(call),
            ReturnConversion::CallbackHandle(handle) => handle.wrap(call),
            ReturnConversion::Closure(_) => call,
        }
    }
}

impl EncodedReturn {
    pub fn new(
        binding: Identifier,
        read: &ReadPlan,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let reader = GeneratedLocal::WireReader.identifier()?;
        let decode = read
            .render_with(&mut Reader::new(reader.clone(), context))
            .map(ReadExpression::into_expression)?;
        Ok(Self {
            buffer: OwnedBuffer::new(binding),
            reader,
            decode,
            free: Identifier::parse(bridge.support().buffer_free()?.name())?,
        })
    }

    pub fn body(&self, call: Expression, indent: &str) -> Result<String> {
        Ok([
            Statement::let_value(self.buffer.binding(), call).indented(indent),
            self.body_from_buffer(indent)?,
        ]
        .join("\n"))
    }

    fn value_initializer_body<'plan>(
        &self,
        call: Expression,
        indent: &str,
        optional: bool,
        lexical: &mut LexicalPlan<'plan, Syntax>,
        scope: Scope<'plan, Syntax>,
    ) -> Result<String> {
        Ok([
            Statement::let_value(self.buffer.binding(), call).indented(indent),
            self.value_initializer_body_from_buffer(indent, optional, lexical, scope)?,
        ]
        .join("\n"))
    }

    fn value_initializer_body_from_buffer<'plan>(
        &self,
        indent: &str,
        optional: bool,
        lexical: &mut LexicalPlan<'plan, Syntax>,
        scope: Scope<'plan, Syntax>,
    ) -> Result<String> {
        let decode_call = self.buffer.decode(&self.reader, &self.decode)?;
        Ok([
            Statement::defer(Expression::call(
                &self.free,
                [Expression::identifier(self.buffer.binding().clone())]
                    .into_iter()
                    .collect::<ArgumentList>(),
            ))
            .indented(indent),
            Return::assign_initializer_value(decode_call, indent, optional, lexical, scope)?,
        ]
        .join("\n"))
    }

    fn body_from_buffer(&self, indent: &str) -> Result<String> {
        let decode_call = self.buffer.decode(&self.reader, &self.decode)?;
        Ok([
            Statement::defer(Expression::call(
                &self.free,
                [Expression::identifier(self.buffer.binding().clone())]
                    .into_iter()
                    .collect::<ArgumentList>(),
            ))
            .indented(indent),
            Statement::returns(decode_call).indented(indent),
        ]
        .join("\n"))
    }
}

impl ReturnedClosure {
    fn new(
        closure: &Closure<Native>,
        call: &ClosureCall,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let parameters = closure
            .invoke()
            .params()
            .iter()
            .map(|parameter| Parameter::from_decl(parameter, bridge, context))
            .collect::<Result<Vec<_>>>()?;
        let error = ErrorConversion::from_error(closure.invoke().error(), bridge, context)?;
        let returns = ReturnPlan { bridge, context }.returns(closure.invoke().returns())?;
        let public_ty = Self::public_type(closure.presence(), &parameters, &returns, &error);
        Ok(Self {
            carrier: SwiftType::c_type(call.carrier())?,
            owner: TypeName::new(format!(
                "BoltFFIReturnedClosure{}",
                closure.signature().as_str()
            )),
            binding: GeneratedLocal::ReturnBuffer.identifier()?,
            owner_binding: GeneratedLocal::ReturnBuffer.suffixed("owner")?,
            presence: closure.presence(),
            parameters,
            returns,
            error,
            public_ty,
        })
    }

    fn public_type(
        presence: HandlePresence,
        parameters: &[Parameter],
        returns: &Return,
        error: &ErrorConversion,
    ) -> TypeName {
        let ty = match error.fallible() {
            true => TypeName::throwing_closure(
                parameters.iter().map(|parameter| parameter.ty.clone()),
                returns.ty.clone(),
            ),
            false => TypeName::closure(
                parameters.iter().map(|parameter| parameter.ty.clone()),
                returns.ty.clone(),
            ),
        };
        match presence {
            HandlePresence::Nullable => ty.optional(),
            _ => ty,
        }
    }

    fn body(&self, value: Expression, indent: &str) -> Result<String> {
        let owner = Statement::let_value(
            &self.owner_binding,
            Expression::call(
                &self.owner,
                [Expression::identifier(self.binding.clone())]
                    .into_iter()
                    .collect(),
            ),
        )
        .indented(indent);
        Ok([
            self.owner_declaration(indent)?,
            Statement::let_value(&self.binding, value).indented(indent),
            self.nullable_return(indent),
            owner,
            self.closure_statement(indent)?,
        ]
        .into_iter()
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n"))
    }

    fn requires_wire_runtime(&self) -> bool {
        self.parameters
            .iter()
            .any(|parameter| parameter.argument.requires_wire_runtime())
            || self.returns.requires_wire_runtime()
            || self.error.requires_wire_runtime()
    }

    fn owner_declaration(&self, indent: &str) -> Result<String> {
        let closure = Identifier::parse("closure")?;
        Ok(Statement::final_class(
            &self.owner,
            [
                Statement::stored_var(&closure, &self.carrier),
                Statement::initializer(
                    &closure,
                    &self.carrier,
                    [Statement::assign(
                        Expression::member("self", &closure),
                        Expression::identifier(closure.clone()),
                    )],
                ),
                Statement::deinitializer([Statement::expression(Expression::optional_call(
                    Expression::member(&closure, "release"),
                    [Expression::member(&closure, "context")]
                        .into_iter()
                        .collect(),
                ))]),
            ],
        )
        .indented(indent))
    }

    fn nullable_return(&self, indent: &str) -> String {
        match self.presence {
            HandlePresence::Nullable => Statement::guard_else(
                Expression::not_equal(Expression::member(&self.binding, "call"), Expression::nil()),
                [Statement::returns(Expression::nil())],
            )
            .indented(indent),
            _ => String::new(),
        }
    }

    fn closure_statement(&self, indent: &str) -> Result<String> {
        let parameters = self
            .parameters
            .iter()
            .map(|parameter| parameter.name.clone())
            .collect::<Vec<_>>();
        let body = self.invoke_body(&format!("{indent}    "))?;
        Ok(Statement::returning_closure(parameters, body, indent))
    }

    fn invoke_body(&self, indent: &str) -> Result<String> {
        let invoke = GeneratedLocal::ClosureInvoke.identifier()?;
        let closure = Expression::member(&self.owner_binding, "closure");
        let call = Expression::call(
            Expression::identifier(invoke.clone()),
            std::iter::once(Expression::member(&closure, "context"))
                .chain(
                    self.parameters
                        .iter()
                        .map(Parameter::argument)
                        .flat_map(|argument| argument.arguments()),
                )
                .collect(),
        );
        Ok([
            Statement::guard_let(
                &invoke,
                Expression::member(&closure, "call"),
                [Statement::fatal_error(Literal::string(
                    "returned closure was released",
                ))],
            )
            .indented(indent),
            Invocation::render_scoped(
                &self.arguments(),
                &self.returns,
                &self.error,
                call,
                indent,
                Innermost::Body(self.returns.exit(self.error.fallible())),
            )?,
        ]
        .join("\n"))
    }

    fn arguments(&self) -> Vec<Argument> {
        self.parameters.iter().map(Parameter::argument).collect()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ErrorBody {
    text: String,
    consumes_call: bool,
    success: Option<Expression>,
}

impl ErrorBody {
    fn empty() -> Self {
        Self {
            text: String::new(),
            consumes_call: false,
            success: None,
        }
    }

    fn consumes_call(&self) -> bool {
        self.consumes_call
    }
}

impl ReturnSignature {
    pub fn signature(&self) -> String {
        match (&self.ty, self.fallible) {
            (Some(ty), true) => format!(" throws -> {ty}"),
            (Some(ty), false) => format!(" -> {ty}"),
            (None, true) => " throws".to_owned(),
            (None, false) => String::new(),
        }
    }

    pub fn type_name(&self) -> Option<&TypeName> {
        self.ty.as_ref()
    }

    pub fn fallible(&self) -> bool {
        self.fallible
    }
}

impl ErrorConversion {
    fn check_outcome(error: Option<&Encoded<Native>>, function: &CFunction) -> Result<()> {
        match (error, function.returns()) {
            (None, CBridgeType::Fallible(_)) => Err(Error::BrokenBridgeContract {
                bridge: SwiftHost::TARGET,
                invariant: "C function returns an outcome for an infallible callable",
            }),
            (Some(_), returns) if !matches!(returns, CBridgeType::Fallible(_)) => {
                Err(Error::BrokenBridgeContract {
                    bridge: SwiftHost::TARGET,
                    invariant: "encoded error does not return an outcome",
                })
            }
            _ => Ok(()),
        }
    }

    fn from_error(
        error: Option<&Encoded<Native>>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        error.map_or(Ok(Self::None), |encoded| {
            let reader = GeneratedLocal::ErrorReader.identifier()?;
            Self::encoded(encoded, reader, bridge, context)
        })
    }

    fn encoded(
        encoded: &Encoded<Native>,
        reader: Identifier,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        if encoded.shape() != native::BufferShape::Buffer {
            return Err(SwiftHost::unsupported("encoded error shape"));
        }
        let decode = encoded
            .read()
            .render_with(&mut Reader::new(reader.clone(), context))
            .map(ReadExpression::into_expression)?;
        Ok(Self::Encoded(EncodedError::new(
            encoded.ty(),
            decode,
            reader,
            bridge,
        )?))
    }

    fn fallible(&self) -> bool {
        !matches!(self, Self::None)
    }

    fn requires_wire_runtime(&self) -> bool {
        matches!(self, Self::Encoded(_))
    }

    fn body(&self, call: Expression, indent: &str) -> Result<ErrorBody> {
        match self {
            Self::None => Ok(ErrorBody::empty()),
            Self::Encoded(encoded) => encoded.body(call, indent),
        }
    }
}

impl EncodedError {
    fn new(
        ty: &TypeRef,
        decode: Expression,
        reader: Identifier,
        bridge: &CBridgeContract,
    ) -> Result<Self> {
        Ok(Self {
            buffer: OwnedBuffer::new(GeneratedLocal::ErrorBuffer.identifier()?),
            reader,
            decode: Self::throw_expression(ty, decode)?,
            free: Identifier::parse(bridge.support().buffer_free()?.name())?,
        })
    }

    fn body(&self, call: Expression, indent: &str) -> Result<ErrorBody> {
        let fallible = GeneratedLocal::Fallible.identifier()?;
        let outcome = Expression::member(&fallible, "outcome");
        let decode = self.buffer.decode(&self.reader, &self.decode)?;
        let rejected = Expression::call(
            "FfiError",
            [Expression::labeled(
                "message",
                Expression::literal(Literal::string("BoltFFI rejected the call arguments")),
            )]
            .into_iter()
            .collect::<ArgumentList>(),
        );
        let block = Statement::if_then(
            Expression::not_equal(&outcome, Expression::literal(Literal::integer(0))),
            [
                Statement::let_value(
                    self.buffer.binding(),
                    Expression::member(&fallible, "error"),
                ),
                Statement::defer(self.buffer.free_call(&self.free)),
                Statement::guard_else(
                    Expression::equal(&outcome, Expression::literal(Literal::integer(1))),
                    [Statement::throwing(rejected)],
                ),
                Statement::throwing(decode),
            ],
        );
        Ok(ErrorBody {
            text: [
                Statement::let_value(&fallible, call).indented(indent),
                block.indented(indent),
            ]
            .join("\n"),
            consumes_call: true,
            success: Some(Expression::member(&fallible, "success")),
        })
    }

    fn throw_expression(ty: &TypeRef, decode: Expression) -> Result<Expression> {
        match ty {
            TypeRef::String => Ok(Expression::call(
                "FfiError",
                [Expression::labeled("message", decode)]
                    .into_iter()
                    .collect::<ArgumentList>(),
            )),
            TypeRef::Record(_) | TypeRef::Enum(_) => Ok(decode),
            _ => Err(SwiftHost::unsupported("encoded error type")),
        }
    }
}

struct ReturnPlan<'context, 'bindings> {
    bridge: &'context CBridgeContract,
    context: &'context RenderContext<'bindings, Native>,
}

impl ReturnPlan<'_, '_> {
    fn returns(&self, returns: Option<&Crossing<Native>>) -> Result<Return> {
        returns.map_or_else(
            || {
                Ok(Return {
                    ty: None,
                    optional: false,
                    conversion: ReturnConversion::Direct,
                })
            },
            |crossing| self.crossing(crossing),
        )
    }

    fn crossing(&self, crossing: &Crossing<Native>) -> Result<Return> {
        match crossing {
            Crossing::Direct(ty) => self.direct(ty),
            Crossing::Encoded(encoded) => self.encoded(encoded),
            Crossing::Handle {
                target, presence, ..
            } => self.handle(target, *presence),
            Crossing::ScalarOption { primitive, .. } => self.scalar_option(*primitive),
            Crossing::DirectVec { element, .. } => self.direct_vector(element),
            Crossing::Closure(closure) => self.closure(closure),
            Crossing::Custom { id, representation } => {
                let Return {
                    optional,
                    conversion,
                    ..
                } = self.crossing(representation)?;
                Ok(Return {
                    ty: Some(SwiftType::type_ref(&TypeRef::Custom(*id), self.context)?),
                    optional,
                    conversion,
                })
            }
        }
    }

    fn direct(&self, ty: &DirectValueType) -> Result<Return> {
        let direct = DirectValue::new(ty, self.bridge, self.context)?;
        let conversion = match direct.converts_from_c() {
            true => ReturnConversion::FromC(direct.api_type().clone()),
            false => ReturnConversion::Direct,
        };
        Ok(Return {
            ty: Some(direct.api_type().clone()),
            optional: false,
            conversion,
        })
    }

    fn encoded(&self, encoded: &Encoded<Native>) -> Result<Return> {
        if encoded.shape() != native::BufferShape::Buffer {
            return Err(SwiftHost::unsupported("encoded return shape"));
        }
        Ok(Return {
            ty: Some(SwiftType::type_ref(encoded.ty(), self.context)?),
            optional: matches!(encoded.ty(), TypeRef::Optional(_)),
            conversion: ReturnConversion::Encoded(EncodedReturn::new(
                GeneratedLocal::ReturnBuffer.identifier()?,
                encoded.read(),
                self.bridge,
                self.context,
            )?),
        })
    }

    fn handle(&self, target: &HandleTarget, presence: HandlePresence) -> Result<Return> {
        match target {
            HandleTarget::Class(class) => {
                let handle = ClassHandle::new(*class, presence, self.context)?;
                Ok(Return {
                    ty: Some(handle.api_type()),
                    optional: presence == HandlePresence::Nullable,
                    conversion: ReturnConversion::ClassHandle(handle),
                })
            }
            HandleTarget::Callback(callback) => {
                let handle = CallbackHandle::from_rust_handle(*callback, presence, self.context)?;
                Ok(Return {
                    ty: Some(handle.api_type()),
                    optional: presence == HandlePresence::Nullable,
                    conversion: ReturnConversion::CallbackHandle(handle),
                })
            }
            HandleTarget::Stream(_) => Err(SwiftHost::unsupported("stream handle return")),
        }
    }

    fn scalar_option(&self, primitive: Primitive) -> Result<Return> {
        let option = DirectValue::scalar_option(primitive)?;
        Ok(Return {
            ty: Some(option.api_type().clone()),
            optional: true,
            conversion: ReturnConversion::FromC(option.api_type().clone()),
        })
    }

    fn direct_vector(&self, element: &DirectVectorElementType) -> Result<Return> {
        let vector = DirectVector::from_element(element, self.bridge, self.context)?.returned();
        Ok(Return {
            ty: Some(vector.ty()),
            optional: false,
            conversion: ReturnConversion::DirectVector {
                vector,
                free: Identifier::parse(self.bridge.support().buffer_free()?.name())?,
            },
        })
    }

    fn closure(&self, closure: &Closure<Native>) -> Result<Return> {
        let call = self
            .bridge
            .closure(closure.signature())
            .ok_or(Error::BrokenBridgeContract {
                bridge: SwiftHost::TARGET,
                invariant: "missing C closure carrier for Swift closure return",
            })?;
        let closure = ReturnedClosure::new(closure, call, self.bridge, self.context)?;
        Ok(Return {
            ty: Some(closure.public_ty.clone()),
            optional: closure.presence == HandlePresence::Nullable,
            conversion: ReturnConversion::Closure(Box::new(closure)),
        })
    }
}
