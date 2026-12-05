use askama::Template as AskamaTemplate;
use boltffi_binding::{
    CallbackId, CanonicalName, ClassId, CustomTypeId, DefaultValue, DirectValueType,
    DirectVectorElementType, EnumDecl, EnumId, ErrorChannel, ExecutionDecl, ExportedCallable,
    ExportedMethodDecl, FunctionDecl, HandlePresence, HandleTarget, IncomingParam, InitializerDecl,
    IntoRust, NativeSymbol, OutOfRust, ParamDecl, ParamPlan, ParamPlanRender, Primitive, Receive,
    RecordDecl, RecordId, ReturnPlan, ReturnPlanRender, TypeRef, Wasm32, WasmIncomingClosure,
    wasm32,
};

use crate::core::{CoverageMode, Diagnostic, Emitted, Error, RenderContext, Result};

use super::super::{
    codec::{ReadKind, Reader, SizeKind, Sizer, WriteKind, Writer},
    name_style::Name,
    primitive::Scalar,
    render::{
        Type,
        direct_vector::DirectVector,
        returned::{FallibleLayout, Layout, ReturnArea, ReturnedRecord},
        scalar_option::ScalarOption,
    },
    syntax::{
        ArgumentList, Expression, Identifier, MemberName, MethodDeclaration, Statement, TypeName,
    },
};
use super::{closure::ClosureAdapter, default_value::DefaultExpression};

#[derive(AskamaTemplate)]
#[template(path = "target/typescript/function.ts", escape = "none")]
pub struct Function {
    name: Identifier,
    member: MemberName,
    parameters: Vec<Parameter>,
    returns: TypeName,
    body: Vec<Statement>,
    asynchronous: bool,
    async_options: Option<String>,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct Parameter {
    default: Option<Expression>,
    owned: Option<OwnedArgument>,
    name: Identifier,
    ty: TypeName,
    setup: Vec<Statement>,
    arguments: Vec<Expression>,
    cleanup: Vec<Statement>,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
enum OwnedArgument {
    Class {
        parameter: Identifier,
        class: TypeName,
        local: Identifier,
        release: Identifier,
    },
    Closure {
        parameter: Identifier,
        presence: HandlePresence,
        local: Identifier,
        register: Identifier,
        unregister: Identifier,
    },
}

impl OwnedArgument {
    fn local(&self) -> &Identifier {
        match self {
            Self::Class { local, .. } | Self::Closure { local, .. } => local,
        }
    }
}

#[derive(AskamaTemplate)]
#[template(path = "target/typescript/owned_call.ts", escape = "none")]
struct OwnedCallTemplate<'call> {
    owned: Vec<&'call OwnedArgument>,
    arguments: Vec<(Identifier, Expression)>,
    symbol: Identifier,
    invocation: Expression,
}

struct Return {
    ty: TypeName,
    conversion: ReturnConversion,
}

struct AsyncCall {
    pre_setup: Vec<Statement>,
    body: Vec<Statement>,
}

enum ReturnConversion {
    Void,
    Scalar(Scalar),
    ScalarEnum(Scalar),
    ScalarOption {
        unpack: Identifier,
    },
    ScalarOptionEnum {
        unpack: Identifier,
        enum_type: TypeName,
    },
    ClassHandle {
        class: TypeName,
        nullable: bool,
    },
    CallbackHandle {
        wrap: Identifier,
        nullable: bool,
    },
    Record(ReturnedRecord),
    Buffer(ReturnedBuffer),
}

enum ReturnedBuffer {
    WireString,
    Utf8String,
    WireBytes,
    RawBytes,
    Encoded {
        reader: Identifier,
        decode: Expression,
    },
    Optional {
        take: Identifier,
    },
    Vector(DirectVector),
}

enum Carrier {
    Nothing,
    Value,
    Memory(Layout),
}

enum Failure {
    None,
    Encoded {
        value: FailureValue,
        action: FailureAction,
    },
}

#[derive(Clone, Copy)]
enum FailurePolicy {
    Throw,
    ReturnNull,
}

enum FailureAction {
    Throw(Exception),
    ReturnNull,
}

enum FailureValue {
    String,
    Utf8String,
    Encoded {
        reader: Identifier,
        decode: Expression,
    },
}

enum Exception {
    String,
    Typed(TypeName),
}

struct ParameterRenderer<'context> {
    name: Identifier,
    context: &'context RenderContext<'context, Wasm32>,
}

struct ReturnRenderer<'context> {
    context: &'context RenderContext<'context, Wasm32>,
}

struct CallReceiver {
    parameter: Option<Parameter>,
    setup: Vec<Statement>,
    arguments: Vec<Expression>,
    mutation: Option<ReceiverMutation>,
}

enum ReceiverMutation {
    Direct {
        ty: TypeName,
        value: Identifier,
    },
    Encoded {
        ty: TypeName,
        descriptor: Identifier,
        reader: Identifier,
        decode: Expression,
    },
}

#[derive(Clone, Copy)]
enum Lending {
    Span,
    Writeback,
}

impl Lending {
    fn lend(self, pointer: Expression, byte_length: Expression) -> Expression {
        let method = match self {
            Self::Span => "lendSpan",
            Self::Writeback => "lendWriteback",
        };
        Expression::call(
            Expression::identifier(Identifier::known("_module")),
            Identifier::known(method),
            [pointer, byte_length].into_iter().collect::<ArgumentList>(),
        )
    }

    fn release(lent: Expression) -> Expression {
        Expression::call(
            Expression::identifier(Identifier::known("_module")),
            Identifier::known("releaseLent"),
            [lent].into_iter().collect::<ArgumentList>(),
        )
    }
}

#[derive(Clone, Copy)]
enum ReceiverOwner {
    Record(RecordId),
    CStyleEnum(EnumId),
    DataEnum(EnumId),
}

impl Function {
    pub fn from_declaration(
        declaration: &FunctionDecl<Wasm32>,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        Self::from_callable(
            declaration.name(),
            declaration.symbol().name().as_str(),
            declaration.callable(),
            None,
            context,
        )
    }

    pub fn render(&self) -> Result<Emitted> {
        Ok(Emitted::primary(AskamaTemplate::render(self)?))
    }

    pub fn record_methods(
        owner: RecordId,
        initializers: &[InitializerDecl<Wasm32>],
        methods: &[ExportedMethodDecl<Wasm32, NativeSymbol>],
        context: &RenderContext<Wasm32>,
    ) -> Result<(Vec<MethodDeclaration>, Vec<Diagnostic>)> {
        Self::owned_methods(ReceiverOwner::Record(owner), initializers, methods, context)
    }

    pub fn c_style_enum_methods(
        owner: EnumId,
        initializers: &[InitializerDecl<Wasm32>],
        methods: &[ExportedMethodDecl<Wasm32, NativeSymbol>],
        context: &RenderContext<Wasm32>,
    ) -> Result<(Vec<MethodDeclaration>, Vec<Diagnostic>)> {
        Self::owned_methods(
            ReceiverOwner::CStyleEnum(owner),
            initializers,
            methods,
            context,
        )
    }

    pub fn data_enum_methods(
        owner: EnumId,
        initializers: &[InitializerDecl<Wasm32>],
        methods: &[ExportedMethodDecl<Wasm32, NativeSymbol>],
        context: &RenderContext<Wasm32>,
    ) -> Result<(Vec<MethodDeclaration>, Vec<Diagnostic>)> {
        Self::owned_methods(
            ReceiverOwner::DataEnum(owner),
            initializers,
            methods,
            context,
        )
    }

    pub fn from_class_initializer(
        initializer: &InitializerDecl<Wasm32>,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        Self::from_callable_with_failure(
            initializer.name(),
            initializer.symbol().name().as_str(),
            initializer.callable(),
            None,
            FailurePolicy::ReturnNull,
            context,
        )
    }

    pub fn from_class_method(
        method: &ExportedMethodDecl<Wasm32, NativeSymbol>,
        class: &TypeName,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        Self::from_callable(
            method.name(),
            method.target().name().as_str(),
            method.callable(),
            method
                .callable()
                .receiver()
                .map(|_| CallReceiver::class(class)),
            context,
        )
    }

    pub fn render_class_method(&self, static_method: bool) -> Result<MethodDeclaration> {
        #[derive(AskamaTemplate)]
        #[template(path = "target/typescript/class_method.ts", escape = "none")]
        struct ClassMethod<'function> {
            name: &'function MemberName,
            parameters: &'function [Parameter],
            returns: &'function TypeName,
            body: &'function [Statement],
            static_method: bool,
            asynchronous: bool,
            async_options: &'function Option<String>,
        }

        Ok(MethodDeclaration::new(
            ClassMethod {
                name: &self.member,
                parameters: &self.parameters,
                returns: &self.returns,
                body: &self.body,
                static_method,
                asynchronous: self.asynchronous,
                async_options: &self.async_options,
            }
            .render()?,
        ))
    }

    pub fn callback_method(
        method: &boltffi_binding::CallbackLocalMethodDecl<Wasm32>,
        context: &RenderContext<Wasm32>,
    ) -> Result<MethodDeclaration> {
        let symbol = method
            .target()
            .segments()
            .last()
            .ok_or_else(|| Self::unsupported("callback local method target"))?;
        Self::from_callable(
            method.name(),
            symbol.as_str(),
            method.callable(),
            Some(CallReceiver::callback()),
            context,
        )?
        .render_class_method(false)
    }

    pub fn constant_accessor(
        name: &boltffi_binding::CanonicalName,
        symbol: &NativeSymbol,
        callable: &ExportedCallable<Wasm32>,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        Self::from_callable(name, symbol.name().as_str(), callable, None, context)
    }

    pub fn render_local(&self, name: &Identifier) -> Result<String> {
        #[derive(AskamaTemplate)]
        #[template(path = "target/typescript/local_function.ts", escape = "none")]
        struct LocalFunction<'function> {
            name: &'function Identifier,
            returns: &'function TypeName,
            body: &'function [Statement],
        }

        Ok(LocalFunction {
            name,
            returns: &self.returns,
            body: &self.body,
        }
        .render()?)
    }

    pub fn return_type(&self) -> &TypeName {
        &self.returns
    }

    fn from_initializer(
        initializer: &InitializerDecl<Wasm32>,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        Self::from_callable(
            initializer.name(),
            initializer.symbol().name().as_str(),
            initializer.callable(),
            None,
            context,
        )
    }

    fn from_record_method(
        method: &ExportedMethodDecl<Wasm32, NativeSymbol>,
        owner: RecordId,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        Self::from_callable(
            method.name(),
            method.target().name().as_str(),
            method.callable(),
            method
                .callable()
                .receiver()
                .map(|receive| CallReceiver::value(ReceiverOwner::Record(owner), receive, context))
                .transpose()?,
            context,
        )
    }

    fn from_enum_method(
        method: &ExportedMethodDecl<Wasm32, NativeSymbol>,
        owner: ReceiverOwner,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        Self::from_callable(
            method.name(),
            method.target().name().as_str(),
            method.callable(),
            method
                .callable()
                .receiver()
                .map(|receive| CallReceiver::value(owner, receive, context))
                .transpose()?,
            context,
        )
    }

    fn from_owned_initializer(
        initializer: &InitializerDecl<Wasm32>,
        owner: ReceiverOwner,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        let mut function = Self::from_initializer(initializer, context)?;
        if matches!(owner, ReceiverOwner::CStyleEnum(_))
            && initializer.name() == &CanonicalName::single("new")
        {
            function.member = MemberName::parse("fromRaw")?;
        }
        Ok(function)
    }

    fn render_method(&self) -> Result<MethodDeclaration> {
        #[derive(AskamaTemplate)]
        #[template(path = "target/typescript/method.ts", escape = "none")]
        struct Method<'function> {
            name: &'function MemberName,
            parameters: &'function [Parameter],
            returns: &'function TypeName,
            body: &'function [Statement],
            asynchronous: bool,
            async_options: &'function Option<String>,
        }

        Ok(MethodDeclaration::new(
            Method {
                name: &self.member,
                parameters: &self.parameters,
                returns: &self.returns,
                body: &self.body,
                asynchronous: self.asynchronous,
                async_options: &self.async_options,
            }
            .render()?,
        ))
    }

    fn owned_methods(
        owner: ReceiverOwner,
        initializers: &[InitializerDecl<Wasm32>],
        methods: &[ExportedMethodDecl<Wasm32, NativeSymbol>],
        context: &RenderContext<Wasm32>,
    ) -> Result<(Vec<MethodDeclaration>, Vec<Diagnostic>)> {
        initializers
            .iter()
            .map(|initializer| {
                (
                    initializer.name(),
                    Self::from_owned_initializer(initializer, owner, context),
                )
            })
            .chain(methods.iter().map(|method| {
                let function = match owner {
                    ReceiverOwner::Record(owner) => {
                        Self::from_record_method(method, owner, context)
                    }
                    ReceiverOwner::CStyleEnum(_) | ReceiverOwner::DataEnum(_) => {
                        Self::from_enum_method(method, owner, context)
                    }
                };
                (method.name(), function)
            }))
            .try_fold(
                (Vec::new(), Vec::new()),
                |(mut rendered, mut diagnostics), (name, function)| match function {
                    Ok(function) => {
                        rendered.push(function.render_method()?);
                        Ok((rendered, diagnostics))
                    }
                    Err(Error::UnsupportedTarget { shape, .. })
                        if matches!(context.coverage_mode(), CoverageMode::Partial) =>
                    {
                        diagnostics.push(Diagnostic::new(format!(
                            "{}: {shape}",
                            name.as_path_string()
                        )));
                        Ok((rendered, diagnostics))
                    }
                    Err(error) => Err(error),
                },
            )
    }

    fn native_call(
        symbol: Identifier,
        arguments: ArgumentList,
        parameters: &[Parameter],
    ) -> Result<Expression> {
        let owned = parameters
            .iter()
            .filter_map(|parameter| parameter.owned.as_ref())
            .collect::<Vec<_>>();
        if owned.is_empty() {
            return Ok(Expression::native_call(symbol, arguments));
        }
        let arguments = arguments
            .into_iter()
            .enumerate()
            .map(|(index, value)| {
                Ok((
                    Identifier::parse(format!("__boltffiArgument{index}"))?,
                    value,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        let invocation = Expression::native_call(
            symbol.clone(),
            arguments
                .iter()
                .map(|(name, _)| Expression::identifier(name.clone()))
                .collect(),
        );
        Expression::from_template(&OwnedCallTemplate {
            owned,
            arguments,
            symbol,
            invocation,
        })
    }

    fn from_callable(
        name: &boltffi_binding::CanonicalName,
        symbol: &str,
        callable: &ExportedCallable<Wasm32>,
        receiver: Option<CallReceiver>,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        Self::from_callable_with_failure(
            name,
            symbol,
            callable,
            receiver,
            FailurePolicy::Throw,
            context,
        )
    }

    fn from_callable_with_failure(
        name: &boltffi_binding::CanonicalName,
        symbol: &str,
        callable: &ExportedCallable<Wasm32>,
        receiver: Option<CallReceiver>,
        failure_policy: FailurePolicy,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        let failure = Failure::new(callable.error().channel(), failure_policy, context)?;
        let parameters = receiver
            .as_ref()
            .and_then(|receiver| receiver.parameter.clone())
            .map(Ok)
            .into_iter()
            .chain(
                callable
                    .params()
                    .iter()
                    .map(|parameter| Parameter::from_declaration(parameter, context)),
            )
            .collect::<Result<Vec<_>>>()?;
        let returns = callable
            .returns()
            .plan()
            .render_with(&mut ReturnRenderer { context })?;
        let arguments = receiver
            .iter()
            .flat_map(|receiver| receiver.arguments.iter().cloned())
            .chain(
                parameters
                    .iter()
                    .flat_map(|parameter| parameter.arguments.iter().cloned()),
            )
            .collect::<ArgumentList>();
        let symbol = Identifier::parse(symbol)?;
        let parameter_setup = parameters
            .iter()
            .flat_map(|parameter| parameter.setup.iter().cloned());
        let parameter_cleanup = parameters
            .iter()
            .flat_map(|parameter| parameter.cleanup.iter().cloned())
            .collect::<Vec<_>>();
        let options_name = match parameters.iter().any(|p| p.name.to_string() == "options") {
            true => Identifier::known("__boltffiOptions"),
            false => Identifier::known("options"),
        };
        let (pre_setup, call, asynchronous, async_options) = match callable.execution() {
            ExecutionDecl::Synchronous(_) => {
                let area = failure.return_area(&returns);
                let arguments = area
                    .iter()
                    .map(ReturnArea::pointer)
                    .chain(arguments)
                    .collect::<ArgumentList>();
                let native_call = Self::native_call(symbol, arguments, &parameters)?;
                let call = match receiver
                    .as_ref()
                    .and_then(|receiver| receiver.mutation.as_ref())
                {
                    Some(mutation) => mutation.render(native_call, &returns, &failure)?,
                    None => failure.render(native_call, area.as_ref(), &returns)?,
                };
                let call = match area {
                    Some(area) => area.around(call),
                    None => call,
                };
                (Vec::new(), call, false, None)
            }
            ExecutionDecl::Asynchronous(protocol) => {
                if receiver
                    .as_ref()
                    .is_some_and(|receiver| receiver.mutation.is_some())
                {
                    return Err(Self::unsupported("asynchronous mutable receiver"));
                }
                let async_call = returns.render_async(
                    Self::native_call(symbol, arguments, &parameters)?,
                    protocol,
                    &failure,
                    &options_name,
                )?;
                (
                    async_call.pre_setup,
                    async_call.body,
                    true,
                    Some(format!(
                        "{options_name}?: {{ signal?: AbortSignal; cancelId?: number }}"
                    )),
                )
            }
        };
        let receiver_setup = receiver
            .as_ref()
            .into_iter()
            .flat_map(|receiver| receiver.setup.iter().cloned());
        let body = pre_setup
            .into_iter()
            .chain(receiver_setup)
            .chain(parameter_setup)
            .chain(match parameter_cleanup.is_empty() {
                true => call,
                false => vec![Statement::try_finally(call, parameter_cleanup)],
            })
            .collect();
        let return_type = match receiver.and_then(|receiver| receiver.mutation) {
            Some(mutation) => mutation.ty(),
            None if failure.returns_null() => returns.ty.clone().nullable(),
            None => returns.ty,
        };
        let name = Name::new(name);
        Ok(Self {
            name: name.identifier()?,
            member: name.member()?,
            parameters,
            returns: return_type,
            body,
            asynchronous,
            async_options,
        })
    }

    fn unsupported(shape: &'static str) -> Error {
        Error::UnsupportedTarget {
            target: "typescript",
            shape,
        }
    }
}

impl CallReceiver {
    fn value(
        owner: ReceiverOwner,
        receive: Receive,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        Parameter::receiver(owner, receive, context).map(|(parameter, mutation)| Self {
            parameter: Some(parameter),
            setup: Vec::new(),
            arguments: Vec::new(),
            mutation,
        })
    }

    fn class(_class: &TypeName) -> Self {
        // Calls the inherited guard rather than inlining the check and its
        // message into every method body.
        let assert = Expression::call(
            Expression::this(),
            Identifier::known("_assertNotDisposed"),
            ArgumentList::default(),
        );
        Self {
            parameter: None,
            setup: vec![Statement::expression(assert)],
            arguments: vec![Expression::property(
                Expression::this(),
                Identifier::known("_handle"),
            )],
            mutation: None,
        }
    }

    fn callback() -> Self {
        Self {
            parameter: None,
            setup: Vec::new(),
            arguments: vec![Expression::call(
                Expression::this(),
                Identifier::known("_borrowHandle"),
                ArgumentList::default(),
            )],
            mutation: None,
        }
    }
}

impl ReceiverMutation {
    fn new(
        ty: TypeName,
        read: &boltffi_binding::ReadPlan,
        descriptor: Identifier,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        let reader = Identifier::known("__boltffiReceiverReader");
        Ok(Self::Encoded {
            ty,
            descriptor,
            decode: read
                .render_with(&mut Reader::new(reader.clone(), context))?
                .into_expression(),
            reader,
        })
    }

    fn ty(self) -> TypeName {
        match self {
            Self::Direct { ty, .. } | Self::Encoded { ty, .. } => ty,
        }
    }

    fn prepare(&self, parameter: &mut Parameter) {
        let Self::Encoded {
            descriptor: descriptor_name,
            ..
        } = self
        else {
            return;
        };
        parameter.cleanup.insert(
            0,
            Statement::expression(Expression::call(
                Expression::identifier(Identifier::known("_module")),
                Identifier::known("freeWrittenBack"),
                [Expression::identifier(descriptor_name.clone())]
                    .into_iter()
                    .collect::<ArgumentList>(),
            )),
        );
    }

    fn render(
        &self,
        call: Expression,
        returns: &Return,
        failure: &Failure,
    ) -> Result<Vec<Statement>> {
        if !matches!(returns.conversion, ReturnConversion::Void)
            || !matches!(failure, Failure::None)
        {
            return Err(Function::unsupported("mutable receiver with return value"));
        }
        let status = Statement::expression(Expression::call(
            Expression::identifier(Identifier::known("_module")),
            Identifier::known("checkStatus"),
            [call].into_iter().collect::<ArgumentList>(),
        ));
        match self {
            Self::Direct { value, .. } => Ok(vec![
                status,
                Statement::return_value(Expression::identifier(value.clone())),
            ]),
            Self::Encoded {
                descriptor,
                reader,
                decode,
                ..
            } => Ok(vec![
                status,
                Statement::constant(
                    reader.clone(),
                    Expression::call(
                        Expression::identifier(Identifier::known("_module")),
                        Identifier::known("readWrittenBack"),
                        [Expression::identifier(descriptor.clone())]
                            .into_iter()
                            .collect::<ArgumentList>(),
                    ),
                ),
                Statement::return_value(decode.clone()),
            ]),
        }
    }
}

impl Failure {
    fn new(
        channel: ErrorChannel<'_, Wasm32, boltffi_binding::OutOfRust>,
        policy: FailurePolicy,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        match channel {
            ErrorChannel::None => Ok(Self::None),
            ErrorChannel::Encoded {
                ty,
                codec,
                shape: wasm32::BufferShape::Buffer,
            } => {
                let reader = Identifier::known("__boltffiErrorReader");
                let decode = codec.render_with(&mut Reader::new(reader.clone(), context))?;
                let value = match decode.kind() {
                    Some(ReadKind::String) => FailureValue::String,
                    Some(ReadKind::Utf8String) => FailureValue::Utf8String,
                    Some(
                        ReadKind::Bytes
                        | ReadKind::RawBytes
                        | ReadKind::Primitive(_)
                        | ReadKind::CustomPrimitive(_)
                        | ReadKind::OptionalPrimitive(_)
                        | ReadKind::ErrorRecord(_)
                        | ReadKind::ErrorEnum(_),
                    )
                    | None => FailureValue::Encoded {
                        reader,
                        decode: decode.into_expression(),
                    },
                };
                let action = match policy {
                    FailurePolicy::ReturnNull => FailureAction::ReturnNull,
                    FailurePolicy::Throw => FailureAction::Throw(match ty {
                        TypeRef::String => Exception::String,
                        TypeRef::Record(id) => context
                            .record(*id)
                            .map(|record| {
                                Exception::Typed(TypeName::named(format!(
                                    "{}Exception",
                                    Name::new(record.name()).type_name()
                                )))
                            })
                            .ok_or_else(|| {
                                Function::unsupported("error record without declaration")
                            })?,
                        TypeRef::Enum(id) => context
                            .enumeration(*id)
                            .map(|enumeration| {
                                Exception::Typed(TypeName::named(format!(
                                    "{}Exception",
                                    Name::new(enumeration.name()).type_name()
                                )))
                            })
                            .ok_or_else(|| {
                                Function::unsupported("error enum without declaration")
                            })?,
                        _ => return Err(Function::unsupported("error payload type")),
                    }),
                };
                Ok(Self::Encoded { value, action })
            }
            ErrorChannel::Encoded { .. } => Err(Function::unsupported("encoded error placement")),
        }
    }

    fn render(
        &self,
        call: Expression,
        area: Option<&ReturnArea>,
        returns: &Return,
    ) -> Result<Vec<Statement>> {
        match self {
            Self::None => returns.render(call, area),
            Self::Encoded { value, action } => {
                let at = area
                    .map(ReturnArea::pointer)
                    .ok_or_else(|| Function::unsupported("fallible return without return area"))?;
                let layout = FallibleLayout::new(returns.layout());
                let (mut failure, value) = value.render(layout.error(at.clone()));
                match action {
                    FailureAction::Throw(exception) => {
                        failure.push(Statement::throwing(Expression::construct(
                            match exception {
                                Exception::String => TypeName::named("Error"),
                                Exception::Typed(exception) => exception.clone(),
                            },
                            [value].into_iter().collect::<ArgumentList>(),
                        )));
                    }
                    FailureAction::ReturnNull => {
                        failure.push(Statement::expression(value));
                        failure.push(Statement::return_value(Expression::null()));
                    }
                }
                Ok(std::iter::once(Statement::expression(call))
                    .chain(std::iter::once(Statement::when(
                        Expression::call(
                            Expression::identifier(Identifier::known("_module")),
                            Identifier::known("failed"),
                            [at.clone()].into_iter().collect::<ArgumentList>(),
                        ),
                        failure,
                    )))
                    .chain(returns.read(layout.success(at))?)
                    .collect())
            }
        }
    }

    fn return_area(&self, returns: &Return) -> Option<ReturnArea> {
        match (self, returns.carrier()) {
            (Self::Encoded { .. }, _) => Some(ReturnArea::new(
                FallibleLayout::new(returns.layout()).size(),
            )),
            (Self::None, Carrier::Memory(layout)) => Some(ReturnArea::new(layout.size())),
            (Self::None, Carrier::Nothing | Carrier::Value) => None,
        }
    }

    fn returns_null(&self) -> bool {
        matches!(
            self,
            Self::Encoded {
                action: FailureAction::ReturnNull,
                ..
            }
        )
    }
}

impl FailureValue {
    fn render(&self, at: Expression) -> (Vec<Statement>, Expression) {
        match self {
            Self::String => (
                Vec::new(),
                Expression::call(
                    Expression::identifier(Identifier::known("_module")),
                    Identifier::known("takeWireString"),
                    [at].into_iter().collect::<ArgumentList>(),
                ),
            ),
            Self::Utf8String => (
                Vec::new(),
                Expression::call(
                    Expression::identifier(Identifier::known("_module")),
                    Identifier::known("takeUtf8String"),
                    [at].into_iter().collect::<ArgumentList>(),
                ),
            ),
            Self::Encoded { reader, decode } => (
                vec![Statement::constant(
                    reader.clone(),
                    Expression::call(
                        Expression::identifier(Identifier::known("_module")),
                        Identifier::known("takeBuffer"),
                        [at].into_iter().collect::<ArgumentList>(),
                    ),
                )],
                decode.clone(),
            ),
        }
    }
}

impl Parameter {
    fn from_declaration(
        parameter: &ParamDecl<Wasm32, IntoRust>,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        let name = Name::new(parameter.name()).identifier()?;
        let mut rendered = match parameter.payload() {
            IncomingParam::Value(plan) => {
                plan.render_with(&mut ParameterRenderer { name, context })?
            }
            IncomingParam::Closure(closure) => Self::closure(name, closure, context)?,
        };
        if let Some(value) = parameter.meta().default() {
            rendered.default = Some(match parameter.payload() {
                IncomingParam::Value(plan) => {
                    let ty = plan.value_type().ok_or_else(|| {
                        Function::unsupported("default value for this parameter type")
                    })?;
                    DefaultExpression::render(&ty, value, context)?
                }
                IncomingParam::Closure(_) if matches!(value, DefaultValue::Null) => {
                    Expression::null()
                }
                IncomingParam::Closure(_) => {
                    return Err(Function::unsupported("non-null closure default"));
                }
            });
        }
        Ok(rendered)
    }

    fn declaration(&self) -> String {
        match &self.default {
            Some(default) => format!("{}: {} = {default}", self.name, self.ty),
            None => format!("{}: {}", self.name, self.ty),
        }
    }

    fn closure(
        name: Identifier,
        closure: &boltffi_binding::ClosureParameter<Wasm32, IntoRust>,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        let adapter =
            ClosureAdapter::from_closure(WasmIncomingClosure::Parameter(closure), context)?
                .ok_or_else(|| Function::unsupported("closure parameter"))?;
        let handle = Identifier::parse(format!("__boltffi_{name}_handle"))?;
        Ok(Self {
            default: None,
            owned: Some(OwnedArgument::Closure {
                parameter: name.clone(),
                presence: closure.presence(),
                local: handle.clone(),
                register: adapter.register(),
                unregister: adapter.unregister().clone(),
            }),
            ty: match closure.presence() {
                HandlePresence::Required => adapter.parameter_type(),
                HandlePresence::Nullable => adapter.parameter_type().nullable(),
            },
            setup: Vec::new(),
            arguments: vec![Expression::identifier(handle)],
            cleanup: Vec::new(),
            name,
        })
    }

    fn receiver(
        owner: ReceiverOwner,
        receive: Receive,
        context: &RenderContext<Wasm32>,
    ) -> Result<(Self, Option<ReceiverMutation>)> {
        let name = Identifier::known("self");
        match owner {
            ReceiverOwner::Record(id) => match context.record(id) {
                Some(RecordDecl::Direct(record)) => {
                    let mutation =
                        matches!(receive, Receive::ByMutRef).then(|| ReceiverMutation::Direct {
                            ty: Name::new(record.name()).type_name(),
                            value: name.clone(),
                        });
                    Self::direct_record(name, id, receive, context)
                        .map(|parameter| (parameter, mutation))
                }
                Some(RecordDecl::Encoded(record)) => Self::encoded_receiver(
                    name,
                    Name::new(record.name()).type_name(),
                    record.read(),
                    record.write(),
                    receive,
                    context,
                ),
                _ => Err(Function::unsupported("record without declaration")),
            },
            ReceiverOwner::CStyleEnum(id) | ReceiverOwner::DataEnum(id) => {
                match context.enumeration(id) {
                    Some(EnumDecl::CStyle(_)) if matches!(receive, Receive::ByMutRef) => {
                        Err(Function::unsupported("mutable direct enum receiver"))
                    }
                    Some(EnumDecl::CStyle(_)) => {
                        Self::direct_enum(name, id, context).map(|parameter| (parameter, None))
                    }
                    Some(EnumDecl::Data(enumeration)) => Self::encoded_receiver(
                        name,
                        Name::new(enumeration.name()).type_name(),
                        enumeration.read(),
                        enumeration.write(),
                        receive,
                        context,
                    ),
                    _ => Err(Function::unsupported("enum without declaration")),
                }
            }
        }
    }

    fn encoded_receiver(
        name: Identifier,
        ty: TypeName,
        read: &boltffi_binding::ReadPlan,
        write: &boltffi_binding::WritePlan,
        receive: Receive,
        context: &RenderContext<Wasm32>,
    ) -> Result<(Self, Option<ReceiverMutation>)> {
        let lending = match receive {
            Receive::ByMutRef => Lending::Writeback,
            _ => Lending::Span,
        };
        let lent = Self::lent_name(&name)?;
        let mut parameter = Self::encoded_type(name, ty.clone(), write, lending, context)?;
        let mutation = match receive {
            Receive::ByMutRef => {
                let mutation = ReceiverMutation::new(ty, read, lent, context)?;
                mutation.prepare(&mut parameter);
                Some(mutation)
            }
            _ => None,
        };
        Ok((parameter, mutation))
    }

    fn direct(name: Identifier, primitive: Primitive) -> Result<Self> {
        Ok(Self {
            default: None,
            owned: None,
            ty: Type::primitive(primitive)?,
            arguments: vec![Expression::identifier(name.clone())],
            name,
            setup: Vec::new(),
            cleanup: Vec::new(),
        })
    }

    fn direct_enum(
        name: Identifier,
        id: boltffi_binding::EnumId,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        let ty = context
            .enumeration(id)
            .map(|enumeration| TypeName::named(Name::new(enumeration.name()).type_name()))
            .ok_or_else(|| Function::unsupported("enum without declaration"))?;
        Ok(Self {
            default: None,
            owned: None,
            ty,
            arguments: vec![Expression::identifier(name.clone())],
            name,
            setup: Vec::new(),
            cleanup: Vec::new(),
        })
    }

    fn encoded(
        name: Identifier,
        ty: &TypeRef,
        codec: &boltffi_binding::WritePlan,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        Self::encoded_type(
            name,
            Type::from_ref(ty, context)?,
            codec,
            Lending::Span,
            context,
        )
    }

    fn encoded_type(
        name: Identifier,
        ty: TypeName,
        codec: &boltffi_binding::WritePlan,
        lending: Lending,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        let module = || Expression::identifier(Identifier::known("_module"));
        let value = Expression::identifier(name.clone());
        let size = codec.size_with(&mut Sizer::new(value.clone(), context))?;
        let writer = Identifier::parse(format!("__boltffi_{name}_writer"))?;
        let writes = codec
            .render_with(&mut Writer::new(writer.clone(), value.clone(), context))
            .into_iter()
            .collect::<Result<Vec<_>>>()?;
        let allocation = Identifier::parse(format!("__boltffi_{name}_allocation"))?;
        let allocation_value = Expression::identifier(allocation.clone());
        let (setup, bytes, free) =
            if matches!(size.kind(), Some(SizeKind::Utf8String)) && writes.is_empty() {
                (
                    vec![Statement::constant(
                        allocation,
                        Expression::call(
                            module(),
                            Identifier::known("allocOwnedString"),
                            [value].into_iter().collect::<ArgumentList>(),
                        ),
                    )],
                    allocation_value,
                    None,
                )
            } else {
                let allocation_method = match (size.kind(), writes.as_slice()) {
                    (Some(SizeKind::String), [write])
                        if matches!(write.kind(), Some(WriteKind::String)) =>
                    {
                        Some(Identifier::known("allocWireString"))
                    }
                    (Some(SizeKind::Bytes), [write])
                        if matches!(write.kind(), Some(WriteKind::Bytes)) =>
                    {
                        Some(Identifier::known("allocWireBytes"))
                    }
                    _ => None,
                };
                match allocation_method {
                    None => {
                        let writer_value = Expression::identifier(writer.clone());
                        (
                            std::iter::once(Statement::constant(
                                writer,
                                Expression::call(
                                    module(),
                                    Identifier::known("allocWriter"),
                                    [size.into_expression()]
                                        .into_iter()
                                        .collect::<ArgumentList>(),
                                ),
                            ))
                            .chain(writes.into_iter().map(|write| write.into_statement()))
                            .collect(),
                            writer_value.clone(),
                            Some(Expression::call(
                                module(),
                                Identifier::known("freeWriter"),
                                [writer_value].into_iter().collect::<ArgumentList>(),
                            )),
                        )
                    }
                    Some(allocation_method) => (
                        vec![Statement::constant(
                            allocation,
                            Expression::call(
                                module(),
                                allocation_method,
                                [value].into_iter().collect::<ArgumentList>(),
                            ),
                        )],
                        allocation_value.clone(),
                        Some(Expression::call(
                            module(),
                            Identifier::known("freeAlloc"),
                            [allocation_value].into_iter().collect::<ArgumentList>(),
                        )),
                    ),
                }
            };
        let lent = Self::lent_name(&name)?;
        let lent_value = Expression::identifier(lent.clone());
        Ok(Self {
            default: None,
            owned: None,
            ty,
            setup: setup
                .into_iter()
                .chain([Statement::constant(
                    lent,
                    lending.lend(
                        Expression::property(bytes.clone(), Identifier::known("ptr")),
                        Expression::property(bytes, Identifier::known("len")),
                    ),
                )])
                .collect(),
            arguments: vec![lent_value.clone()],
            cleanup: std::iter::once(Lending::release(lent_value))
                .chain(free)
                .map(Statement::expression)
                .collect(),
            name,
        })
    }

    fn lent_name(name: &Identifier) -> Result<Identifier> {
        Identifier::parse(format!("__boltffi_{name}_lent"))
    }

    fn direct_vector(
        name: Identifier,
        element: &DirectVectorElementType,
        receive: Receive,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        let vector = DirectVector::new(element, receive, context)?;
        let allocation = Identifier::parse(format!("__boltffi_{name}_allocation"))?;
        let allocation_value = Expression::identifier(allocation.clone());
        let value = Expression::identifier(name.clone());
        let free = Statement::expression(Expression::call(
            Expression::identifier(Identifier::known("_module")),
            vector.free_method(),
            [allocation_value.clone()]
                .into_iter()
                .collect::<ArgumentList>(),
        ));
        let cleanup = match vector.writeback() {
            true => vec![Statement::try_finally(
                vec![Statement::expression(Expression::call(
                    Expression::identifier(Identifier::known("_module")),
                    Identifier::known("copyPrimitiveBufferInto"),
                    [
                        allocation_value.clone(),
                        value.clone(),
                        Expression::string(vector.element_literal()),
                    ]
                    .into_iter()
                    .collect::<ArgumentList>(),
                ))],
                vec![free],
            )],
            false => vec![free],
        };
        let lent = Self::lent_name(&name)?;
        let lent_value = Expression::identifier(lent.clone());
        Ok(Self {
            default: None,
            owned: None,
            ty: vector.parameter_type()?,
            setup: vec![
                Statement::constant(allocation.clone(), vector.allocation(value.clone())),
                Statement::constant(
                    lent,
                    Lending::Span.lend(
                        Expression::property(allocation_value.clone(), Identifier::known("ptr")),
                        Expression::property(value.clone(), Identifier::known("length")),
                    ),
                ),
            ],
            arguments: vec![lent_value.clone()],
            cleanup: std::iter::once(Statement::expression(Lending::release(lent_value)))
                .chain(cleanup)
                .collect(),
            name,
        })
    }

    fn scalar_option(name: Identifier, primitive: Primitive) -> Result<Self> {
        let option = ScalarOption::new(primitive)?;
        Ok(Self {
            default: None,
            owned: None,
            ty: option.ty()?,
            arguments: vec![option.argument(Expression::identifier(name.clone()))],
            name,
            setup: Vec::new(),
            cleanup: Vec::new(),
        })
    }

    fn direct_record(
        name: Identifier,
        id: boltffi_binding::RecordId,
        receive: Receive,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        let record = context
            .record(id)
            .ok_or_else(|| Function::unsupported("record without declaration"))?;
        let codec = Name::new(record.name()).codec_identifier()?;
        let writer = Identifier::parse(format!("__boltffi_{name}_writer"))?;
        let writer_value = Expression::identifier(writer.clone());
        let value = Expression::identifier(name.clone());
        let mut cleanup = matches!(receive, Receive::ByMutRef)
            .then(|| {
                Statement::expression(Expression::static_call(
                    "Object",
                    Identifier::known("assign"),
                    [
                        value.clone(),
                        Expression::call(
                            Expression::identifier(codec.clone()),
                            Identifier::known("decode"),
                            [Expression::call(
                                Expression::identifier(Identifier::known("_module")),
                                Identifier::known("readerFromWriter"),
                                [writer_value.clone()].into_iter().collect(),
                            )]
                            .into_iter()
                            .collect(),
                        ),
                    ]
                    .into_iter()
                    .collect(),
                ))
            })
            .into_iter()
            .collect::<Vec<_>>();
        cleanup.push(Statement::expression(Expression::call(
            Expression::identifier(Identifier::known("_module")),
            Identifier::known("freeWriter"),
            [writer_value.clone()].into_iter().collect::<ArgumentList>(),
        )));
        Ok(Self {
            default: None,
            owned: None,
            ty: Name::new(record.name()).type_name(),
            setup: vec![
                Statement::constant(
                    writer.clone(),
                    Expression::call(
                        Expression::identifier(Identifier::known("_module")),
                        Identifier::known("allocWriter"),
                        [Expression::call(
                            Expression::identifier(codec.clone()),
                            Identifier::known("size"),
                            [value.clone()].into_iter().collect::<ArgumentList>(),
                        )]
                        .into_iter()
                        .collect::<ArgumentList>(),
                    ),
                ),
                Statement::expression(Expression::call(
                    Expression::identifier(codec),
                    Identifier::known("encode"),
                    [writer_value.clone(), value]
                        .into_iter()
                        .collect::<ArgumentList>(),
                )),
            ],
            arguments: vec![Expression::property(
                writer_value.clone(),
                Identifier::known("ptr"),
            )],
            cleanup,
            name,
        })
    }

    fn class_handle(
        name: Identifier,
        id: ClassId,
        presence: HandlePresence,
        receive: Receive,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        let class = context
            .class(id)
            .map(|class| Name::new(class.name()).type_name())
            .ok_or_else(|| Function::unsupported("class without declaration"))?;
        let ty = match presence {
            HandlePresence::Required => class.clone(),
            HandlePresence::Nullable => class.clone().nullable(),
        };
        let local = Identifier::parse(format!("__boltffi_{name}_owned_handle"))?;
        let owned = if receive == Receive::ByValue {
            Some(OwnedArgument::Class {
                parameter: name.clone(),
                class: class.clone(),
                local: local.clone(),
                release: Identifier::parse(
                    context
                        .class(id)
                        .ok_or_else(|| {
                            Function::unsupported(
                                "missing class declaration for ownership transfer",
                            )
                        })?
                        .release()
                        .name()
                        .as_str(),
                )?,
            })
        } else {
            None
        };
        let arguments = match &owned {
            Some(_) => vec![Expression::identifier(local)],
            None => vec![Expression::static_call(
                class,
                Identifier::known("_toHandle"),
                [Expression::identifier(name.clone())].into_iter().collect(),
            )],
        };
        Ok(Self {
            default: None,
            owned,
            ty,
            arguments,
            name,
            setup: Vec::new(),
            cleanup: Vec::new(),
        })
    }

    fn callback_handle(
        name: Identifier,
        id: CallbackId,
        presence: HandlePresence,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        let callback = context
            .callback(id)
            .ok_or_else(|| Function::unsupported("callback without declaration"))?;
        let callback_type = Name::new(callback.name()).type_name();
        let register = Identifier::parse(format!("register{callback_type}"))?;
        let value = Expression::identifier(name.clone());
        let handle = Identifier::parse(format!("__boltffi_{name}_handle"))?;
        let registered = Expression::invoke(
            register,
            [value.clone()].into_iter().collect::<ArgumentList>(),
        );
        let (ty, registered) = match presence {
            HandlePresence::Required => (callback_type, registered),
            HandlePresence::Nullable => (
                callback_type.nullable(),
                value
                    .strict_equal(Expression::null())
                    .conditional(Expression::integer(0), registered),
            ),
        };
        Ok(Self {
            default: None,
            owned: None,
            name,
            ty,
            setup: vec![Statement::constant(handle.clone(), registered)],
            arguments: vec![Expression::identifier(handle)],
            cleanup: Vec::new(),
        })
    }
}

impl Return {
    fn new(ty: TypeName, conversion: ReturnConversion) -> Self {
        Self { ty, conversion }
    }

    fn carrier(&self) -> Carrier {
        match &self.conversion {
            ReturnConversion::Void => Carrier::Nothing,
            ReturnConversion::Record(record) => match record.scalar() {
                Some(_) => Carrier::Value,
                None => Carrier::Memory(record.layout()),
            },
            ReturnConversion::Buffer(_) => Carrier::Memory(Layout::BUFFER),
            ReturnConversion::Scalar(_)
            | ReturnConversion::ScalarEnum(_)
            | ReturnConversion::ScalarOption { .. }
            | ReturnConversion::ScalarOptionEnum { .. }
            | ReturnConversion::ClassHandle { .. }
            | ReturnConversion::CallbackHandle { .. } => Carrier::Value,
        }
    }

    fn layout(&self) -> Layout {
        match &self.conversion {
            ReturnConversion::Void => Layout::UNIT,
            ReturnConversion::Scalar(scalar) | ReturnConversion::ScalarEnum(scalar) => {
                Layout::primitive(scalar.primitive())
            }
            ReturnConversion::ScalarOption { .. } | ReturnConversion::ScalarOptionEnum { .. } => {
                Layout::primitive(Primitive::F64)
            }
            ReturnConversion::ClassHandle { .. } | ReturnConversion::CallbackHandle { .. } => {
                Layout::HANDLE
            }
            ReturnConversion::Record(record) => record.layout(),
            ReturnConversion::Buffer(_) => Layout::BUFFER,
        }
    }

    fn render_async(
        &self,
        start: Expression,
        protocol: &wasm32::AsyncProtocol,
        failure: &Failure,
        options_name: &Identifier,
    ) -> Result<AsyncCall> {
        let wasm32::AsyncProtocol::PollHandle {
            handle,
            poll_sync,
            complete,
            cancel,
            free,
            panic_message,
        } = protocol
        else {
            return Err(Function::unsupported("unknown asynchronous protocol"));
        };
        if !matches!(handle, wasm32::HandleCarrier::U32) {
            return Err(Function::unsupported("unknown asynchronous handle carrier"));
        }
        let future = Identifier::known("__boltffiFuture");
        let awaited = Identifier::known("__boltffiAwaitedFuture");
        let callback_handle = Identifier::known("__boltffiHandle");
        let callback_value = Expression::identifier(callback_handle.clone());
        let handled = |symbol: &boltffi_binding::NativeSymbol| {
            Ok::<_, Error>(Expression::parameter_lambda(
                callback_handle.clone(),
                Expression::native_call(
                    Identifier::parse(symbol.name().as_str())?,
                    [callback_value.clone()]
                        .into_iter()
                        .collect::<ArgumentList>(),
                ),
            ))
        };
        let returned = Identifier::known("__boltffiReturned");
        let panic_message = Expression::parameters_lambda(
            [returned.clone(), callback_handle.clone()],
            Expression::native_call(
                Identifier::parse(panic_message.name().as_str())?,
                [Expression::identifier(returned), callback_value.clone()]
                    .into_iter()
                    .collect::<ArgumentList>(),
            ),
        );
        let lifecycle = [
            handled(poll_sync)?,
            panic_message,
            handled(free)?,
            handled(cancel)?,
        ];
        let signal = Identifier::known("__boltffiSignal");
        let cancel_id = Identifier::known("__boltffiCancelId");
        let signal_binding = Statement::constant(
            signal.clone(),
            Expression::optional_property(
                Expression::identifier(options_name.clone()),
                Identifier::known("signal"),
            ),
        );
        let cancel_id_binding = Statement::constant(
            cancel_id.clone(),
            Expression::optional_property(
                Expression::identifier(options_name.clone()),
                Identifier::known("cancelId"),
            ),
        );
        let signal_check = Statement::throw_when(
            Expression::optional_property(
                Expression::identifier(signal.clone()),
                Identifier::known("aborted"),
            ),
            Expression::construct("BoltFFICancelledError", ArgumentList::default()),
        );
        let poll = Expression::call(
            Expression::property(
                Expression::identifier(Identifier::known("_module")),
                Identifier::known("asyncManager"),
            ),
            Identifier::known("pollAsync"),
            std::iter::once(Expression::identifier(future.clone()))
                .chain(lifecycle)
                .chain([
                    Expression::identifier(signal),
                    Expression::identifier(cancel_id),
                ])
                .collect::<ArgumentList>(),
        )
        .await_value();
        let complete = Identifier::parse(complete.name().as_str())?;
        let completion = self.render_async_completion(
            complete,
            Expression::identifier(awaited.clone()),
            failure,
        )?;
        let release = Statement::expression(Expression::native_call(
            Identifier::parse(free.name().as_str())?,
            [Expression::identifier(awaited.clone())]
                .into_iter()
                .collect::<ArgumentList>(),
        ));
        Ok(AsyncCall {
            pre_setup: vec![signal_binding, cancel_id_binding, signal_check],
            body: vec![
                Statement::constant(future, start),
                Statement::constant(awaited, poll),
                Statement::try_finally(completion, vec![release]),
            ],
        })
    }

    fn render_async_completion(
        &self,
        complete: Identifier,
        awaited: Expression,
        failure: &Failure,
    ) -> Result<Vec<Statement>> {
        let status = Identifier::known("__boltffiStatus");
        let area = failure.return_area(self);
        let complete_call = Expression::native_call(
            complete,
            area.iter()
                .map(ReturnArea::pointer)
                .chain([awaited, Expression::identifier(status.clone())])
                .collect::<ArgumentList>(),
        );
        let complete_call = Expression::call(
            Expression::identifier(Identifier::known("_module")),
            Identifier::known("completeAsync"),
            [Expression::parameter_lambda(status, complete_call)]
                .into_iter()
                .collect::<ArgumentList>(),
        );
        let completion = failure.render(complete_call, area.as_ref(), self)?;
        Ok(match area {
            Some(area) => area.around(completion),
            None => completion,
        })
    }

    fn render(&self, call: Expression, area: Option<&ReturnArea>) -> Result<Vec<Statement>> {
        match (self.carrier(), area) {
            (Carrier::Nothing, _) => Ok(vec![Statement::expression(call)]),
            (Carrier::Value, _) => self.lift(call),
            (Carrier::Memory(_), Some(area)) => Ok(std::iter::once(Statement::expression(call))
                .chain(self.read(area.pointer())?)
                .collect()),
            (Carrier::Memory(_), None) => {
                Err(Function::unsupported("struct return without return area"))
            }
        }
    }

    fn lift(&self, value: Expression) -> Result<Vec<Statement>> {
        Ok(match &self.conversion {
            ReturnConversion::Void => vec![Statement::expression(value)],
            ReturnConversion::Scalar(scalar) => vec![Statement::return_value(scalar.lift(value))],
            ReturnConversion::ScalarEnum(scalar) => {
                vec![Statement::return_value(
                    scalar.lift(value).cast(self.ty.clone()),
                )]
            }
            ReturnConversion::ScalarOption { unpack } => {
                vec![Statement::return_value(Expression::call(
                    Expression::identifier(Identifier::known("_module")),
                    unpack.clone(),
                    [value].into_iter().collect::<ArgumentList>(),
                ))]
            }
            ReturnConversion::ScalarOptionEnum { unpack, enum_type } => {
                vec![Statement::return_value(Expression::type_assertion(
                    Expression::call(
                        Expression::identifier(Identifier::known("_module")),
                        unpack.clone(),
                        [value].into_iter().collect::<ArgumentList>(),
                    ),
                    enum_type.clone().nullable(),
                ))]
            }
            ReturnConversion::ClassHandle { class, nullable } => {
                Self::handle(value, *nullable, |handle| {
                    Expression::static_call(
                        class,
                        Identifier::known("_fromHandle"),
                        [handle].into_iter().collect::<ArgumentList>(),
                    )
                })
            }
            ReturnConversion::CallbackHandle { wrap, nullable } => {
                Self::handle(value, *nullable, |handle| {
                    Expression::invoke(wrap.clone(), [handle].into_iter().collect::<ArgumentList>())
                })
            }
            ReturnConversion::Record(record) => {
                vec![Statement::return_value(record.lift(value)?)]
            }
            ReturnConversion::Buffer(_) => {
                return Err(Function::unsupported("buffer returned as a value"));
            }
        })
    }

    fn read(&self, at: Expression) -> Result<Vec<Statement>> {
        let carried = |method: Identifier| {
            Expression::call(
                Expression::call(
                    Expression::identifier(Identifier::known("_module")),
                    Identifier::known("readerAt"),
                    [at.clone()].into_iter().collect::<ArgumentList>(),
                ),
                method,
                ArgumentList::default(),
            )
        };
        match &self.conversion {
            ReturnConversion::Void => Ok(Vec::new()),
            ReturnConversion::Scalar(scalar) | ReturnConversion::ScalarEnum(scalar) => {
                self.lift(carried(scalar.read_carrier_method()))
            }
            ReturnConversion::ScalarOption { .. } | ReturnConversion::ScalarOptionEnum { .. } => {
                self.lift(carried(Identifier::known("readF64")))
            }
            ReturnConversion::ClassHandle { .. } | ReturnConversion::CallbackHandle { .. } => {
                self.lift(carried(Identifier::known("readU32")))
            }
            ReturnConversion::Record(record) => Ok(vec![Statement::return_value(record.read(at))]),
            ReturnConversion::Buffer(buffer) => Ok(vec![Statement::return_value(buffer.take(at))]),
        }
    }

    fn handle(
        value: Expression,
        nullable: bool,
        wrap: impl FnOnce(Expression) -> Expression,
    ) -> Vec<Statement> {
        match nullable {
            false => vec![Statement::return_value(wrap(value))],
            true => {
                let handle = Identifier::known("__boltffiHandle");
                let handle_value = Expression::identifier(handle.clone());
                vec![
                    Statement::constant(handle, value),
                    Statement::return_value(
                        handle_value
                            .clone()
                            .strict_equal(Expression::integer(0))
                            .conditional(Expression::null(), wrap(handle_value)),
                    ),
                ]
            }
        }
    }
}

impl ReturnedBuffer {
    fn take(&self, at: Expression) -> Expression {
        let take = |method: &'static str| {
            Expression::call(
                Expression::identifier(Identifier::known("_module")),
                Identifier::known(method),
                [at.clone()].into_iter().collect::<ArgumentList>(),
            )
        };
        match self {
            Self::WireString => take("takeWireString"),
            Self::Utf8String => take("takeUtf8String"),
            Self::WireBytes => take("takeWireBytes"),
            Self::RawBytes => take("takeBytes"),
            Self::Encoded { reader, decode } => Expression::call(
                Expression::identifier(Identifier::known("_module")),
                Identifier::known("readBuffer"),
                [
                    at,
                    Expression::parameter_lambda(reader.clone(), decode.clone()),
                ]
                .into_iter()
                .collect::<ArgumentList>(),
            ),
            Self::Optional { take } => Expression::call(
                Expression::identifier(Identifier::known("_module")),
                take.clone(),
                [at].into_iter().collect::<ArgumentList>(),
            ),
            Self::Vector(vector) => vector.take(at),
        }
    }
}

impl<'plan> ParamPlanRender<'plan, Wasm32, IntoRust> for ParameterRenderer<'_> {
    type Output = Result<Parameter>;

    fn direct(&mut self, ty: &'plan DirectValueType, receive: Receive) -> Self::Output {
        match ty {
            DirectValueType::Primitive(primitive) => {
                Parameter::direct(self.name.clone(), *primitive)
            }
            DirectValueType::Enum(id) => {
                Parameter::direct_enum(self.name.clone(), *id, self.context)
            }
            DirectValueType::Record(id) => {
                Parameter::direct_record(self.name.clone(), *id, receive, self.context)
            }
        }
    }

    fn encoded(
        &mut self,
        ty: &'plan TypeRef,
        codec: &'plan boltffi_binding::WritePlan,
        shape: wasm32::BufferShape,
        receive: Receive,
    ) -> Self::Output {
        if matches!(receive, Receive::ByMutRef) {
            return Err(Function::unsupported("mutable encoded parameter"));
        }
        match shape {
            wasm32::BufferShape::Span => {
                Parameter::encoded(self.name.clone(), ty, codec, self.context)
            }
            wasm32::BufferShape::Writeback => {
                Err(Function::unsupported("mutable encoded parameter"))
            }
            wasm32::BufferShape::Buffer => Err(Function::unsupported(
                "returned buffer as an encoded parameter",
            )),
            _ => Err(Function::unsupported("unknown encoded parameter shape")),
        }
    }

    fn handle(
        &mut self,
        target: &'plan HandleTarget,
        carrier: wasm32::HandleCarrier,
        presence: HandlePresence,
        receive: Receive,
    ) -> Self::Output {
        if !matches!(carrier, wasm32::HandleCarrier::U32) {
            return Err(Function::unsupported("unknown handle carrier"));
        }
        match target {
            HandleTarget::Class(id) => {
                Parameter::class_handle(self.name.clone(), *id, presence, receive, self.context)
            }
            HandleTarget::Callback(id) => {
                Parameter::callback_handle(self.name.clone(), *id, presence, self.context)
            }
            _ => Err(Function::unsupported("handle parameter")),
        }
    }

    fn scalar_option(&mut self, primitive: Primitive) -> Self::Output {
        Parameter::scalar_option(self.name.clone(), primitive)
    }

    fn direct_vector(
        &mut self,
        element: &'plan DirectVectorElementType,
        _: wasm32::BufferShape,
        receive: Receive,
    ) -> Self::Output {
        Parameter::direct_vector(self.name.clone(), element, receive, self.context)
    }

    fn custom(
        &mut self,
        id: CustomTypeId,
        representation: &'plan ParamPlan<Wasm32, IntoRust>,
    ) -> Self::Output {
        let parameter = representation.render_with(self)?;
        Ok(Parameter {
            ty: Type::from_ref(&TypeRef::Custom(id), self.context)?,
            ..parameter
        })
    }
}

impl<'plan> ReturnPlanRender<'plan, Wasm32, boltffi_binding::OutOfRust> for ReturnRenderer<'_> {
    type Output = Result<Return>;

    fn void(&mut self) -> Self::Output {
        Ok(Return::new(TypeName::void(), ReturnConversion::Void))
    }

    fn direct(&mut self, ty: &'plan DirectValueType) -> Self::Output {
        match ty {
            DirectValueType::Primitive(primitive) => {
                let scalar = Scalar::new(*primitive)?;
                Ok(Return::new(scalar.ty(), ReturnConversion::Scalar(scalar)))
            }
            DirectValueType::Enum(id) => {
                let enumeration = self
                    .context
                    .enumeration(*id)
                    .ok_or_else(|| Function::unsupported("enum without declaration"))?;
                let EnumDecl::CStyle(enumeration) = enumeration else {
                    return Err(Function::unsupported("direct data enum return"));
                };
                Ok(Return::new(
                    Name::new(enumeration.name()).type_name(),
                    ReturnConversion::ScalarEnum(Scalar::new(enumeration.repr().primitive())?),
                ))
            }
            DirectValueType::Record(id) => {
                let record = ReturnedRecord::new(*id, self.context)?;
                Ok(Return::new(
                    record.ty().clone(),
                    ReturnConversion::Record(record),
                ))
            }
        }
    }

    fn encoded(
        &mut self,
        ty: &'plan TypeRef,
        codec: &'plan boltffi_binding::ReadPlan,
        shape: wasm32::BufferShape,
    ) -> Self::Output {
        if !matches!(shape, wasm32::BufferShape::Buffer) {
            return Err(Function::unsupported("encoded return placement"));
        }
        let reader = Identifier::known("__boltffiReader");
        let read = codec.render_with(&mut Reader::new(reader.clone(), self.context))?;
        let buffer = match read.kind() {
            Some(ReadKind::String) => ReturnedBuffer::WireString,
            Some(ReadKind::Utf8String) => ReturnedBuffer::Utf8String,
            Some(ReadKind::Bytes) => ReturnedBuffer::WireBytes,
            Some(ReadKind::RawBytes) => ReturnedBuffer::RawBytes,
            Some(ReadKind::OptionalPrimitive(primitive)) => ReturnedBuffer::Optional {
                take: Scalar::new(primitive)?.take_optional_method(),
            },
            Some(ReadKind::Primitive(_) | ReadKind::CustomPrimitive(_)) | None => {
                ReturnedBuffer::Encoded {
                    reader,
                    decode: read.into_expression(),
                }
            }
            Some(ReadKind::ErrorRecord(_) | ReadKind::ErrorEnum(_)) => {
                return Err(Function::unsupported("unknown encoded return placement"));
            }
        };
        Ok(Return::new(
            Type::from_ref(ty, self.context)?,
            ReturnConversion::Buffer(buffer),
        ))
    }

    fn handle(
        &mut self,
        target: &'plan HandleTarget,
        carrier: wasm32::HandleCarrier,
        presence: HandlePresence,
    ) -> Self::Output {
        if !matches!(carrier, wasm32::HandleCarrier::U32) {
            return Err(Function::unsupported("handle return placement"));
        }
        let nullable = match presence {
            HandlePresence::Required => false,
            HandlePresence::Nullable => true,
        };
        let (ty, conversion) = match target {
            HandleTarget::Class(id) => {
                let class = self
                    .context
                    .class(*id)
                    .map(|class| Name::new(class.name()).type_name())
                    .ok_or_else(|| Function::unsupported("class without declaration"))?;
                let ty = match nullable {
                    true => class.clone().nullable(),
                    false => class.clone(),
                };
                (ty, ReturnConversion::ClassHandle { class, nullable })
            }
            HandleTarget::Callback(id) => {
                let callback = self
                    .context
                    .callback(*id)
                    .map(|callback| Name::new(callback.name()).type_name())
                    .ok_or_else(|| Function::unsupported("callback without declaration"))?;
                let ty = match nullable {
                    true => callback.clone().nullable(),
                    false => callback.clone(),
                };
                (
                    ty,
                    ReturnConversion::CallbackHandle {
                        wrap: Identifier::parse(format!("wrap{callback}"))?,
                        nullable,
                    },
                )
            }
            _ => return Err(Function::unsupported("handle return")),
        };
        Ok(Return::new(ty, conversion))
    }

    fn scalar_option(&mut self, primitive: Primitive) -> Self::Output {
        let option = ScalarOption::new(primitive)?;
        Ok(Return::new(
            option.ty()?,
            ReturnConversion::ScalarOption {
                unpack: option.return_unpack_method(),
            },
        ))
    }

    fn scalar_option_enum(&mut self, primitive: Primitive, target: &'plan TypeRef) -> Self::Output {
        let option = ScalarOption::new(primitive)?;
        // Falling back to the plain scalar rendering here would silently widen
        // the declared type from the enum to `number`.
        let TypeRef::Enum(id) = target else {
            return Err(Function::unsupported("scalar option target is not an enum"));
        };
        let enum_type = self
            .context
            .enumeration(*id)
            .map(|enumeration| TypeName::named(Name::new(enumeration.name()).type_name()))
            .ok_or_else(|| Function::unsupported("scalar option enum without declaration"))?;
        Ok(Return::new(
            enum_type.clone().nullable(),
            ReturnConversion::ScalarOptionEnum {
                unpack: option.return_unpack_method(),
                enum_type,
            },
        ))
    }

    fn direct_vector(&mut self, element: &'plan DirectVectorElementType) -> Self::Output {
        let vector = DirectVector::new(element, Receive::ByValue, self.context)?;
        Ok(Return::new(
            vector.return_type(),
            ReturnConversion::Buffer(ReturnedBuffer::Vector(vector)),
        ))
    }

    fn closure(
        &mut self,
        _closure: &'plan boltffi_binding::ClosureReturn<Wasm32, boltffi_binding::OutOfRust>,
    ) -> Self::Output {
        Err(Function::unsupported("closure return"))
    }

    fn custom(
        &mut self,
        id: CustomTypeId,
        representation: &'plan ReturnPlan<Wasm32, OutOfRust>,
    ) -> Self::Output {
        let returned = representation.render_with(self)?;
        Ok(Return {
            ty: Type::from_ref(&TypeRef::Custom(id), self.context)?,
            ..returned
        })
    }
}
