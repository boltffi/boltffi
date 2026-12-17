mod asynchronous;
mod completion;

use askama::Template as AskamaTemplate;
use asynchronous::{AsyncCall, BoundArguments};
use boltffi_binding::{
    ClassId, Crossing, DataVariantPayload, DirectValueType, DirectVectorElementType, Encoded,
    EnumDecl, FunctionDecl, HandlePresence, HandleTarget, InitializerDecl, MethodDecl, Native,
    NativeSymbol, Param, Primitive as BindingPrimitive, ReadPlan, Receive, Signature, TypeRef,
    WritePlan, native,
};

use crate::{
    bridge::jni::JniBridgeContract,
    core::{AuxChunk, Emitted, RenderContext, Result},
    target::java::{
        JavaHost, JavaPackage, JavaVersion,
        admission::{FunctionShape, ReceiverSupport},
        codec::{Reader, Runtime, WireBuffer},
        name_style::Name,
        primitive::Primitive,
        render::{
            ClosureHandle, DirectVector, Enumeration, ScalarOption,
            callback::CallbackHandle,
            class::{ClassHandle, OwnedCallTemplate, OwnedClassArgument},
            native::Method,
            record::Record,
            signature::{
                CallSignature, DefaultOverload, ErasedSignature, Parameter, ReturnType, ValueType,
            },
            type_name::JavaType,
        },
        syntax::{
            ArgumentList, Expression, Identifier, Javadoc, Statement, StringLiteral,
            TypeIdentifier, TypeName,
        },
    },
};

#[derive(AskamaTemplate)]
#[template(path = "target/java/call/static_method.java", escape = "none")]
struct FunctionTemplate<'call> {
    call: &'call Call,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Call {
    signature: CallSignature,
    overloads: Vec<DefaultOverload<ValueType>>,
    doc: Option<Javadoc>,
    execution: CallExecution,
    runtime: RuntimeRequirement,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum CallExecution {
    Synchronous {
        native: Method,
        body: Vec<Statement>,
    },
    Asynchronous(AsyncCall),
    Forwarding(Vec<Statement>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Receiver {
    native: NativeArgument,
    mutation: Option<ReceiverMutation>,
    support: ReceiverSupport,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ValueCalls {
    initializers: Vec<Call>,
    static_methods: Vec<Call>,
    instance_methods: Vec<Call>,
}

#[derive(Clone, Copy)]
pub struct AssociatedCallContext<'scope, 'bindings> {
    bridge: &'scope JniBridgeContract,
    native_owner: &'scope TypeIdentifier,
    package: Option<&'scope JavaPackage>,
    version: JavaVersion,
    context: &'scope RenderContext<'bindings, Native>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ValueReceiver {
    DirectRecord(TypeIdentifier),
    DirectEnum,
    Encoded {
        ty: TypeIdentifier,
        codec: boltffi_binding::WritePlan,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum ReceiverMutation {
    Direct {
        ty: TypeIdentifier,
        buffer: Identifier,
    },
    Encoded {
        ty: TypeIdentifier,
    },
}

#[derive(Clone, Copy)]
pub enum ParameterReceive {
    Declared,
    Owned,
}

pub struct PreparedCall {
    parameters: Vec<BoundParameter>,
    receiver: Option<Receiver>,
    declared_return: CallReturn,
    native: Method,
    native_call: Expression,
    bindings: Vec<Statement>,
    error: ErrorConversion,
    runtime: RuntimeRequirement,
}

pub struct BoundParameter {
    signature: Parameter<ValueType>,
    native: NativeArgument,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct NativeArgument {
    owned_class: Option<OwnedClassArgument>,
    acquire: Vec<Statement>,
    prepare: Vec<Statement>,
    expressions: Vec<Expression>,
    cleanup: Vec<Statement>,
    runtime: RuntimeRequirement,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum RuntimeRequirement {
    #[default]
    None,
    Wire,
    DirectVector,
    WireAndDirectVector,
}

struct NativeArgumentRender<'context> {
    source: Name,
    name: Identifier,
    version: JavaVersion,
    context: &'context RenderContext<'context, Native>,
}

enum ReturnConversion {
    Void,
    Direct,
    DirectRecord(TypeName),
    DirectEnum(TypeName),
    ClassHandle(ClassHandle),
    CallbackHandle(CallbackHandle),
    Encoded(ReadPlan),
    ScalarOption(ScalarOption),
    DirectVector(DirectVector),
}

#[derive(Clone, Copy)]
enum ReturnContext {
    Api,
    ClassFactory,
    ClassInitializer(ClassId),
}

pub struct CallReturn {
    ty: ReturnType,
    native: ReturnType,
    conversion: ReturnConversion,
}

struct CallReturnRender<'context> {
    version: JavaVersion,
    context: &'context RenderContext<'context, Native>,
    package: Option<&'context JavaPackage>,
    return_context: ReturnContext,
}

#[derive(Clone, Copy)]
pub struct CallScope<'scope, 'bindings> {
    bridge: &'scope JniBridgeContract,
    native_owner: &'scope TypeIdentifier,
    version: JavaVersion,
    context: &'scope RenderContext<'bindings, Native>,
    package: Option<&'scope JavaPackage>,
    return_context: ReturnContext,
}

#[derive(Clone)]
pub enum ErrorConversion {
    None,
    Encoded { ty: TypeRef, codec: ReadPlan },
}

impl Call {
    pub fn from_function(
        declaration: &FunctionDecl<Native>,
        bridge: &JniBridgeContract,
        native_owner: &TypeIdentifier,
        version: JavaVersion,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        FunctionShape::classify(declaration).require_supported()?;
        Self::build(
            Name::new(declaration.name()).function(version)?,
            declaration.symbol(),
            declaration.callable(),
            declaration.meta().doc().map(Javadoc::new),
            None,
            CallScope::api(bridge, native_owner, version, context, None),
        )
    }

    pub fn from_constant_accessor(
        name: Identifier,
        symbol: &NativeSymbol,
        callable: &Signature<Native>,
        bridge: &JniBridgeContract,
        native_owner: &TypeIdentifier,
        version: JavaVersion,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        FunctionShape::classify_callable(callable, ReceiverSupport::Forbidden)
            .require_supported()?;
        Self::build(
            name,
            symbol,
            callable,
            None,
            None,
            CallScope::api(bridge, native_owner, version, context, None),
        )
    }

    pub fn from_initializer(
        declaration: &InitializerDecl<Native>,
        bridge: &JniBridgeContract,
        native_owner: &TypeIdentifier,
        package: Option<&JavaPackage>,
        version: JavaVersion,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        Self::build_initializer(
            declaration,
            Name::new(declaration.name()).function(version)?,
            ReceiverSupport::Direct,
            CallScope::api(bridge, native_owner, version, context, package),
        )
    }

    pub fn from_class_initializer(
        declaration: &InitializerDecl<Native>,
        class: ClassId,
        name: Identifier,
        scope: AssociatedCallContext<'_, '_>,
    ) -> Result<Self> {
        Self::build_initializer(
            declaration,
            name,
            ReceiverSupport::Forbidden,
            CallScope::class_initializer(
                scope.bridge,
                scope.native_owner,
                scope.package,
                scope.version,
                scope.context,
                class,
            ),
        )
    }

    pub fn from_class_factory(
        declaration: &InitializerDecl<Native>,
        bridge: &JniBridgeContract,
        native_owner: &TypeIdentifier,
        package: Option<&JavaPackage>,
        version: JavaVersion,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        Self::build_initializer(
            declaration,
            Name::new(declaration.name()).function(version)?,
            ReceiverSupport::Direct,
            CallScope::class_factory(bridge, native_owner, version, context, package),
        )
    }

    pub fn from_method(
        declaration: &MethodDecl<Native, NativeSymbol>,
        receiver: Option<Receiver>,
        bridge: &JniBridgeContract,
        native_owner: &TypeIdentifier,
        package: Option<&JavaPackage>,
        version: JavaVersion,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        FunctionShape::classify_callable(
            declaration.callable(),
            receiver
                .as_ref()
                .map_or(ReceiverSupport::Direct, |receiver| receiver.support),
        )
        .require_supported()?;
        Self::build(
            Name::new(declaration.name()).function(version)?,
            declaration.target(),
            declaration.callable(),
            declaration.meta().doc().map(Javadoc::new),
            receiver,
            CallScope::api(bridge, native_owner, version, context, package),
        )
    }

    pub fn render(&self) -> Result<Emitted> {
        let emitted = self.native_forwards()?.into_iter().fold(
            Emitted::primary(FunctionTemplate { call: self }.render()?),
            Emitted::with_aux,
        );
        let emitted = match self.runtime.requires_wire() {
            true => emitted.with_aux(Runtime::helper()?),
            false => emitted,
        };
        let emitted = match self.runtime.requires_direct_vector() {
            true => emitted.with_aux(Runtime::direct_vector_helper()?),
            false => emitted,
        };
        match self.requires_async_runtime() {
            true => Ok(emitted.with_aux(Runtime::async_helper()?)),
            false => Ok(emitted),
        }
    }

    pub fn native_forwards(&self) -> Result<Vec<AuxChunk>> {
        self.execution.native_forwards()
    }

    pub fn signature(&self) -> &CallSignature {
        &self.signature
    }

    pub fn signatures(&self) -> impl Iterator<Item = ErasedSignature> + '_ {
        std::iter::once(self.signature.erased()).chain(
            self.overloads
                .iter()
                .map(|overload| overload.erased_signature(self.name())),
        )
    }

    pub fn overloads(&self) -> &[DefaultOverload<ValueType>] {
        &self.overloads
    }

    pub fn without_default_overloads(mut self) -> Self {
        self.overloads.clear();
        self
    }

    pub fn forward(&self, overload: &DefaultOverload<ValueType>) -> Statement {
        self.returns().forward(Expression::invoke(
            self.name().clone(),
            overload.arguments().clone(),
        ))
    }

    pub fn constructor_factory(&self, name: Identifier, class: TypeIdentifier) -> Result<Self> {
        let arguments = self
            .parameters()
            .iter()
            .map(|parameter| Expression::identifier(parameter.name().clone()))
            .collect();
        Ok(Self {
            signature: CallSignature::new(
                name,
                self.parameters().to_vec(),
                ReturnType::Value(ValueType::Reference(TypeName::named(class.clone()))),
            )?,
            overloads: self.overloads.clone(),
            doc: self.doc.clone(),
            execution: CallExecution::Forwarding(vec![Statement::return_value(
                Expression::construct(TypeName::named(class), arguments),
            )]),
            runtime: RuntimeRequirement::None,
        })
    }

    pub fn name(&self) -> &Identifier {
        self.signature.name()
    }

    pub fn parameters(&self) -> &[Parameter<ValueType>] {
        self.signature.parameters()
    }

    pub fn returns(&self) -> &ReturnType {
        self.signature.returns()
    }

    pub fn doc(&self) -> Option<&Javadoc> {
        self.doc.as_ref()
    }

    pub fn body(&self) -> &[Statement] {
        match &self.execution {
            CallExecution::Synchronous { body, .. } | CallExecution::Forwarding(body) => body,
            CallExecution::Asynchronous(_) => &[],
        }
    }

    pub fn async_call(&self) -> Option<&AsyncCall> {
        match &self.execution {
            CallExecution::Synchronous { .. } | CallExecution::Forwarding(_) => None,
            CallExecution::Asynchronous(call) => Some(call),
        }
    }

    pub fn requires_wire_runtime(&self) -> bool {
        self.runtime.requires_wire()
    }

    pub fn requires_direct_vector_runtime(&self) -> bool {
        self.runtime.requires_direct_vector()
    }

    pub fn requires_async_runtime(&self) -> bool {
        matches!(self.execution, CallExecution::Asynchronous(_))
    }

    fn build_initializer(
        declaration: &InitializerDecl<Native>,
        name: Identifier,
        receiver_support: ReceiverSupport,
        scope: CallScope<'_, '_>,
    ) -> Result<Self> {
        if declaration.callable().is_async()
            && matches!(scope.return_context, ReturnContext::ClassInitializer(_))
        {
            return Err(JavaHost::unsupported("asynchronous initializer"));
        }
        FunctionShape::classify_callable(declaration.callable(), receiver_support)
            .require_supported()?;
        Self::build(
            name,
            declaration.symbol(),
            declaration.callable(),
            declaration.meta().doc().map(Javadoc::new),
            None,
            scope,
        )
    }

    fn build(
        name: Identifier,
        symbol: &NativeSymbol,
        callable: &Signature<Native>,
        doc: Option<Javadoc>,
        receiver: Option<Receiver>,
        scope: CallScope<'_, '_>,
    ) -> Result<Self> {
        let native = Method::from_symbol(symbol, scope.bridge, scope.version)?;
        let prepared = PreparedCall::new(
            callable,
            native,
            receiver,
            None,
            ParameterReceive::Declared,
            scope,
        )?;
        if let Some(protocol) = callable.execution() {
            let asynchronous = AsyncCall::new(
                protocol,
                prepared.native.clone(),
                prepared.native_call.clone(),
                &prepared.declared_return,
                &prepared.error,
                BoundArguments::new(
                    prepared.receiver.as_ref(),
                    &prepared.parameters,
                    prepared.bindings.clone(),
                ),
                scope,
            )?;
            let signature = CallSignature::new(
                name,
                prepared.parameter_signatures(),
                prepared.declared_return.ty.future(scope.version),
            )?;
            return Ok(Self {
                overloads: DefaultOverload::from_parameters(signature.parameters()),
                signature,
                doc,
                execution: CallExecution::Asynchronous(asynchronous),
                runtime: prepared.runtime,
            });
        }
        let native_call = prepared.native_call.clone();
        let (returns, native_returns, success) = match prepared
            .receiver
            .as_ref()
            .and_then(|receiver| receiver.mutation.as_ref())
        {
            Some(ReceiverMutation::Direct { ty, buffer }) => {
                prepared.declared_return.ty.require_void()?;
                (
                    ReturnType::Value(ValueType::Record(ty.clone())),
                    ReturnType::Void,
                    vec![
                        Statement::expression(native_call),
                        Statement::return_value(Expression::static_call(
                            TypeName::named(ty.clone()),
                            Identifier::known("fromDirectBuffer"),
                            [Expression::identifier(buffer.clone())]
                                .into_iter()
                                .collect(),
                        )),
                    ],
                )
            }
            Some(ReceiverMutation::Encoded { ty }) => {
                prepared.declared_return.ty.require_void()?;
                (
                    ReturnType::Value(ValueType::Record(ty.clone())),
                    ReturnType::Value(ValueType::Record(ty.clone())),
                    CallReturn::encoded_record_statements(TypeName::named(ty.clone()), native_call),
                )
            }
            None => (
                prepared.declared_return.ty.clone(),
                prepared.declared_return.native.clone(),
                prepared.declared_return.statements(
                    native_call,
                    scope.version,
                    scope.context,
                    scope.package,
                )?,
            ),
        };
        prepared.native.validate_return(&native_returns)?;
        let success = prepared.error.clone().wrap(
            success,
            scope.version,
            scope.context,
            scope.package,
            scope.return_context,
        )?;
        let (acquire, protected) = prepared.guard(success, scope.native_owner)?;
        let body = acquire.into_iter().chain(protected).collect();
        let signature = CallSignature::new(name, prepared.parameter_signatures(), returns)?;
        Ok(Self {
            overloads: DefaultOverload::from_parameters(signature.parameters()),
            signature,
            doc,
            execution: CallExecution::Synchronous {
                native: prepared.native,
                body,
            },
            runtime: prepared.runtime,
        })
    }
}

impl PreparedCall {
    pub fn new(
        callable: &Signature<Native>,
        native: Method,
        receiver: Option<Receiver>,
        trailing: Option<Expression>,
        receive: ParameterReceive,
        scope: CallScope<'_, '_>,
    ) -> Result<Self> {
        let parameters = callable
            .params()
            .iter()
            .map(|parameter| {
                BoundParameter::from_declaration(
                    parameter,
                    receive.resolve(parameter.receive()),
                    scope.bridge,
                    scope.version,
                    scope.context,
                    scope.package,
                )
            })
            .collect::<Result<Vec<_>>>()?;
        let declared_return = CallReturnRender {
            version: scope.version,
            context: scope.context,
            package: scope.package,
            return_context: scope.return_context,
        }
        .returns(callable.returns())?;
        let arguments = receiver
            .iter()
            .flat_map(|receiver| receiver.native.expressions.iter().cloned())
            .chain(
                parameters
                    .iter()
                    .flat_map(|parameter| parameter.native.expressions.iter().cloned()),
            )
            .chain(trailing)
            .collect::<Vec<_>>();
        let (bindings, arguments) = if parameters
            .iter()
            .any(|parameter| parameter.native.owned_class.is_some())
        {
            native.bind_arguments(arguments, scope.version)?
        } else {
            (Vec::new(), arguments)
        };
        let native_call = native.call(scope.native_owner, arguments)?;
        let error = ErrorConversion::from_error(callable.error());
        let runtime = receiver
            .iter()
            .map(|receiver| receiver.native.runtime)
            .chain(parameters.iter().map(|parameter| parameter.native.runtime))
            .fold(declared_return.runtime(), RuntimeRequirement::merge)
            .merge(error.runtime());
        Ok(Self {
            parameters,
            receiver,
            declared_return,
            native,
            native_call,
            bindings,
            error,
            runtime,
        })
    }

    pub fn call(&self) -> &Expression {
        &self.native_call
    }

    pub fn returned(&self) -> &CallReturn {
        &self.declared_return
    }

    pub fn parameter_signatures(&self) -> Vec<Parameter<ValueType>> {
        self.parameters
            .iter()
            .map(|parameter| parameter.signature.clone())
            .collect()
    }

    pub fn requires_wire_runtime(&self) -> bool {
        self.runtime.requires_wire()
    }

    pub fn requires_direct_vector_runtime(&self) -> bool {
        self.runtime.requires_direct_vector()
    }

    pub fn guard(
        &self,
        success: Vec<Statement>,
        native_owner: &TypeIdentifier,
    ) -> Result<(Vec<Statement>, Vec<Statement>)> {
        let owned = self
            .parameters
            .iter()
            .filter_map(|parameter| parameter.native.owned_class.as_ref())
            .collect::<Vec<_>>();
        let success = if owned.is_empty() {
            success
        } else {
            vec![Statement::from_template(&OwnedCallTemplate {
                native_owner,
                owned,
                bindings: &self.bindings,
                body: &success,
            })?]
        };
        let protected = self
            .receiver
            .iter()
            .flat_map(|receiver| receiver.native.prepare.iter().cloned())
            .chain(
                self.parameters
                    .iter()
                    .flat_map(|parameter| parameter.native.prepare.iter().cloned()),
            )
            .chain(success)
            .collect::<Vec<_>>();
        let cleanup = self
            .parameters
            .iter()
            .flat_map(|parameter| parameter.native.cleanup.iter().cloned())
            .chain(
                self.receiver
                    .iter()
                    .flat_map(|receiver| receiver.native.cleanup.iter().cloned()),
            )
            .collect::<Vec<_>>();
        let protected = match cleanup.is_empty() {
            true => protected,
            false => vec![Statement::try_finally(protected, cleanup)],
        };
        let acquire = self
            .receiver
            .iter()
            .flat_map(|receiver| receiver.native.acquire.iter().cloned())
            .chain(
                self.parameters
                    .iter()
                    .flat_map(|parameter| parameter.native.acquire.iter().cloned()),
            )
            .collect();
        Ok((acquire, protected))
    }
}

impl ParameterReceive {
    fn resolve(self, declared: Receive) -> Receive {
        match self {
            Self::Declared => declared,
            Self::Owned => Receive::ByValue,
        }
    }
}

impl CallExecution {
    fn native_forwards(&self) -> Result<Vec<AuxChunk>> {
        let methods = match self {
            Self::Synchronous { native, .. } => std::slice::from_ref(native),
            Self::Asynchronous(call) => call.native_methods(),
            Self::Forwarding(_) => &[],
        };
        methods
            .iter()
            .map(|method| method.render().map(Into::into).map(AuxChunk::ForwardDecl))
            .chain(matches!(self, Self::Asynchronous(_)).then(Runtime::async_callback))
            .collect()
    }
}

impl ReturnContext {
    fn initializer_failure(self) -> Option<&'static str> {
        match self {
            Self::Api => None,
            Self::ClassFactory => Some("Factory constructor failed"),
            Self::ClassInitializer(_) => Some("Constructor failed"),
        }
    }
}

impl ValueCalls {
    pub fn from_declarations(
        initializers: &[InitializerDecl<Native>],
        methods: &[MethodDecl<Native, NativeSymbol>],
        receiver: ValueReceiver,
        scope: AssociatedCallContext<'_, '_>,
    ) -> Result<Self> {
        let initializers = initializers
            .iter()
            .map(|initializer| {
                Call::from_initializer(
                    initializer,
                    scope.bridge,
                    scope.native_owner,
                    scope.package,
                    scope.version,
                    scope.context,
                )
            })
            .collect::<Result<Vec<_>>>()?;
        let static_methods = methods
            .iter()
            .filter(|method| method.callable().receiver().is_none())
            .map(|method| {
                Call::from_method(
                    method,
                    None,
                    scope.bridge,
                    scope.native_owner,
                    scope.package,
                    scope.version,
                    scope.context,
                )
            })
            .collect::<Result<Vec<_>>>()?;
        let instance_methods = methods
            .iter()
            .filter_map(|method| {
                method
                    .callable()
                    .receiver()
                    .map(|receive| (method, receive))
            })
            .map(|(method, receive)| {
                receiver
                    .build(receive, scope.version, scope.context)
                    .and_then(|receiver| {
                        Call::from_method(
                            method,
                            Some(receiver),
                            scope.bridge,
                            scope.native_owner,
                            scope.package,
                            scope.version,
                            scope.context,
                        )
                    })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            initializers,
            static_methods,
            instance_methods,
        })
    }

    pub fn initializers(&self) -> &[Call] {
        &self.initializers
    }

    pub fn static_methods(&self) -> &[Call] {
        &self.static_methods
    }

    pub fn instance_methods(&self) -> &[Call] {
        &self.instance_methods
    }

    pub fn iter(&self) -> impl Iterator<Item = &Call> {
        self.initializers
            .iter()
            .chain(&self.static_methods)
            .chain(&self.instance_methods)
    }

    pub fn into_parts(self) -> (Vec<Call>, Vec<Call>, Vec<Call>) {
        (
            self.initializers,
            self.static_methods,
            self.instance_methods,
        )
    }
}

impl<'scope, 'bindings> AssociatedCallContext<'scope, 'bindings> {
    pub fn local(
        bridge: &'scope JniBridgeContract,
        native_owner: &'scope TypeIdentifier,
        version: JavaVersion,
        context: &'scope RenderContext<'bindings, Native>,
    ) -> Self {
        Self {
            bridge,
            native_owner,
            package: None,
            version,
            context,
        }
    }

    pub fn nested(
        bridge: &'scope JniBridgeContract,
        native_owner: &'scope TypeIdentifier,
        package: &'scope JavaPackage,
        version: JavaVersion,
        context: &'scope RenderContext<'bindings, Native>,
    ) -> Self {
        Self {
            bridge,
            native_owner,
            package: Some(package),
            version,
            context,
        }
    }
}

impl ValueReceiver {
    fn build<'context>(
        &self,
        receive: Receive,
        version: JavaVersion,
        context: &'context RenderContext<'context, Native>,
    ) -> Result<Receiver> {
        match self {
            Self::DirectRecord(ty) => Receiver::direct(ty.clone(), receive),
            Self::DirectEnum => Receiver::enumeration(receive),
            Self::Encoded { ty, codec } => {
                Receiver::encoded(ty.clone(), receive, codec, version, context)
            }
        }
    }
}

impl<'scope, 'bindings> CallScope<'scope, 'bindings> {
    pub fn api(
        bridge: &'scope JniBridgeContract,
        native_owner: &'scope TypeIdentifier,
        version: JavaVersion,
        context: &'scope RenderContext<'bindings, Native>,
        package: Option<&'scope JavaPackage>,
    ) -> Self {
        Self {
            bridge,
            native_owner,
            version,
            context,
            package,
            return_context: ReturnContext::Api,
        }
    }

    fn class_initializer(
        bridge: &'scope JniBridgeContract,
        native_owner: &'scope TypeIdentifier,
        package: Option<&'scope JavaPackage>,
        version: JavaVersion,
        context: &'scope RenderContext<'bindings, Native>,
        class: ClassId,
    ) -> Self {
        Self {
            bridge,
            native_owner,
            version,
            context,
            package,
            return_context: ReturnContext::ClassInitializer(class),
        }
    }

    fn class_factory(
        bridge: &'scope JniBridgeContract,
        native_owner: &'scope TypeIdentifier,
        version: JavaVersion,
        context: &'scope RenderContext<'bindings, Native>,
        package: Option<&'scope JavaPackage>,
    ) -> Self {
        Self {
            bridge,
            native_owner,
            version,
            context,
            package,
            return_context: ReturnContext::ClassFactory,
        }
    }
}

impl BoundParameter {
    fn from_declaration(
        parameter: &Param<Native>,
        receive: Receive,
        bridge: &JniBridgeContract,
        version: JavaVersion,
        context: &RenderContext<Native>,
        package: Option<&JavaPackage>,
    ) -> Result<Self> {
        let source = Name::new(parameter.name());
        let name = source.parameter(version)?;
        let native = match parameter.crossing().as_closure() {
            None => NativeArgumentRender {
                source,
                name: name.clone(),
                version,
                context,
            }
            .crossing(parameter.crossing(), receive)?,
            Some(closure) => ClosureHandle::new(closure, bridge, version)?
                .native_argument(Expression::identifier(name.clone()))
                .map(NativeArgument::direct)?,
        };
        Ok(Self {
            signature: Parameter::from_declaration(parameter, version, context, package)?,
            native,
        })
    }
}

impl NativeArgument {
    fn direct(expression: Expression) -> Self {
        Self {
            owned_class: None,
            acquire: Vec::new(),
            prepare: Vec::new(),
            expressions: vec![expression],
            cleanup: Vec::new(),
            runtime: RuntimeRequirement::None,
        }
    }

    fn encoded(write: crate::target::java::codec::EncodedWrite) -> Self {
        let (acquire, prepare, expressions, cleanup) = write.into_parts();
        Self {
            owned_class: None,
            acquire,
            prepare,
            expressions,
            cleanup,
            runtime: RuntimeRequirement::Wire,
        }
    }
}

impl RuntimeRequirement {
    fn merge(self, other: Self) -> Self {
        match (
            self.requires_wire() || other.requires_wire(),
            self.requires_direct_vector() || other.requires_direct_vector(),
        ) {
            (false, false) => Self::None,
            (true, false) => Self::Wire,
            (false, true) => Self::DirectVector,
            (true, true) => Self::WireAndDirectVector,
        }
    }

    fn requires_wire(self) -> bool {
        matches!(self, Self::Wire | Self::WireAndDirectVector)
    }

    fn requires_direct_vector(self) -> bool {
        matches!(self, Self::DirectVector | Self::WireAndDirectVector)
    }
}

impl NativeArgumentRender<'_> {
    fn crossing(
        &mut self,
        crossing: &Crossing<Native>,
        receive: Receive,
    ) -> Result<NativeArgument> {
        match crossing {
            Crossing::Direct(ty) => self.direct(ty),
            Crossing::Encoded(encoded) => self.encoded(encoded.write(), receive),
            Crossing::Handle {
                target,
                carrier,
                presence,
            } => self.handle(target, *carrier, *presence, receive),
            Crossing::ScalarOption { primitive, .. } => self.scalar_option(*primitive),
            Crossing::DirectVec { element, .. } => self.direct_vector(element),
            Crossing::Closure(_) => Err(FunctionShape::unexpected_shape()),
            Crossing::Custom { representation, .. } => self.crossing(representation, receive),
        }
    }

    fn direct(&mut self, ty: &DirectValueType) -> Result<NativeArgument> {
        let value = Expression::identifier(self.name.clone());
        match ty {
            DirectValueType::Primitive(_) => Ok(NativeArgument::direct(value)),
            DirectValueType::Record(_) => Ok(NativeArgument::direct(
                value.call(Identifier::known("toDirectBuffer"), ArgumentList::default()),
            )),
            DirectValueType::Enum(enumeration) => {
                Enumeration::type_name_for(*enumeration, self.context, self.version).map(|_| {
                    NativeArgument::direct(
                        value.call(Identifier::known("nativeValue"), ArgumentList::default()),
                    )
                })
            }
        }
    }

    fn encoded(&mut self, codec: &WritePlan, receive: Receive) -> Result<NativeArgument> {
        if receive == Receive::ByMutRef {
            return Err(JavaHost::unsupported("mutable encoded parameter"));
        }
        WireBuffer::new(&self.source, self.version)
            .and_then(|buffer| {
                buffer.write(
                    codec,
                    Expression::identifier(self.name.clone()),
                    self.context,
                )
            })
            .map(NativeArgument::encoded)
    }

    fn handle(
        &mut self,
        target: &HandleTarget,
        carrier: native::HandleCarrier,
        presence: HandlePresence,
        receive: Receive,
    ) -> Result<NativeArgument> {
        match target {
            HandleTarget::Class(class) if receive == Receive::ByValue => {
                let declaration = self.context.class(*class).ok_or_else(|| {
                    JavaHost::broken_bridge_contract(
                        "missing class declaration for ownership transfer",
                    )
                })?;
                let local = self.source.generated("owned_handle", self.version)?;
                let mut argument = NativeArgument::direct(Expression::identifier(local.clone()));
                argument.owned_class = Some(OwnedClassArgument {
                    parameter: self.name.clone(),
                    local,
                    release: Identifier::parse_for(
                        declaration.release().name().as_str(),
                        self.version,
                    )?,
                    presence,
                });
                Ok(argument)
            }
            HandleTarget::Class(class) => {
                ClassHandle::new(*class, carrier, presence, self.version, self.context, None)
                    .and_then(|handle| {
                        handle.native_argument(Expression::identifier(self.name.clone()))
                    })
                    .map(NativeArgument::direct)
            }
            HandleTarget::Callback(callback) => CallbackHandle::new(
                *callback,
                carrier,
                presence,
                self.version,
                self.context,
                None,
            )
            .and_then(|handle| handle.native_argument(Expression::identifier(self.name.clone())))
            .map(NativeArgument::direct),
            _ => Err(JavaHost::unsupported("handle function parameter")),
        }
    }

    fn scalar_option(&mut self, primitive: BindingPrimitive) -> Result<NativeArgument> {
        Ok(NativeArgument::direct(
            ScalarOption::new(Primitive::try_from(primitive)?, self.version)
                .argument(self.name.clone()),
        ))
    }

    fn direct_vector(&mut self, element: &DirectVectorElementType) -> Result<NativeArgument> {
        let vector = DirectVector::from_element(element, self.version, self.context)?;
        Ok(NativeArgument {
            owned_class: None,
            acquire: Vec::new(),
            prepare: Vec::new(),
            expressions: vec![vector.native_argument(Expression::identifier(self.name.clone()))],
            cleanup: Vec::new(),
            runtime: RuntimeRequirement::DirectVector,
        })
    }
}

impl CallReturnRender<'_> {
    fn returns(&mut self, returns: Option<&Crossing<Native>>) -> Result<CallReturn> {
        match returns {
            None => Ok(CallReturn {
                ty: ReturnType::Void,
                native: ReturnType::Void,
                conversion: ReturnConversion::Void,
            }),
            Some(Crossing::Direct(ty)) => self.direct(ty),
            Some(Crossing::Encoded(encoded)) => self.encoded(encoded.ty(), encoded.read()),
            Some(Crossing::Handle {
                target,
                carrier,
                presence,
            }) => self.handle(target, *carrier, *presence),
            Some(Crossing::ScalarOption { primitive, .. }) => self.scalar_option(*primitive),
            Some(Crossing::DirectVec { element, .. }) => self.direct_vector(element),
            Some(Crossing::Closure(_)) => Err(JavaHost::unsupported("closure function return")),
            Some(Crossing::Custom { representation, .. }) => self.returns(Some(representation)),
        }
    }

    fn direct(&mut self, ty: &DirectValueType) -> Result<CallReturn> {
        match ty {
            DirectValueType::Primitive(primitive) => Ok(CallReturn {
                ty: ReturnType::Value(ValueType::Primitive(Primitive::try_from(*primitive)?)),
                native: ReturnType::Value(ValueType::Primitive(Primitive::try_from(*primitive)?)),
                conversion: ReturnConversion::Direct,
            }),
            DirectValueType::Record(record) => {
                let record = Record::type_name_for(*record, self.context, self.version)?;
                let public = self.generated_type(record.clone());
                Ok(CallReturn {
                    ty: ReturnType::Value(ValueType::Reference(public)),
                    native: ReturnType::Value(ValueType::Record(record.clone())),
                    conversion: ReturnConversion::DirectRecord(self.generated_type(record)),
                })
            }
            DirectValueType::Enum(enumeration) => {
                let ty = Enumeration::type_name_for(*enumeration, self.context, self.version)?;
                let primitive = Enumeration::c_style_primitive(*enumeration, self.context)?;
                Ok(CallReturn {
                    ty: ReturnType::Value(ValueType::Reference(self.generated_type(ty.clone()))),
                    native: ReturnType::Value(ValueType::Primitive(primitive)),
                    conversion: ReturnConversion::DirectEnum(self.generated_type(ty)),
                })
            }
        }
    }

    fn encoded(&mut self, ty: &TypeRef, codec: &ReadPlan) -> Result<CallReturn> {
        Ok(CallReturn {
            ty: ReturnType::Value(ValueType::Reference(self.type_ref(ty)?)),
            native: ReturnType::Value(ValueType::Reference(JavaType::type_ref(
                ty,
                self.version,
                self.context,
            )?)),
            conversion: ReturnConversion::Encoded(codec.clone()),
        })
    }

    fn handle(
        &mut self,
        target: &HandleTarget,
        carrier: native::HandleCarrier,
        presence: HandlePresence,
    ) -> Result<CallReturn> {
        match target {
            HandleTarget::Class(class) => {
                let handle = ClassHandle::new(
                    *class,
                    carrier,
                    presence,
                    self.version,
                    self.context,
                    self.package,
                )?;
                let carrier = ReturnType::Value(ValueType::Primitive(handle.carrier()));
                match self.return_context {
                    ReturnContext::Api | ReturnContext::ClassFactory => Ok(CallReturn {
                        ty: ReturnType::Value(ValueType::Reference(handle.ty().clone())),
                        native: carrier,
                        conversion: ReturnConversion::ClassHandle(handle),
                    }),
                    ReturnContext::ClassInitializer(expected)
                        if expected == *class && presence == HandlePresence::Required =>
                    {
                        Ok(CallReturn {
                            ty: carrier.clone(),
                            native: carrier,
                            conversion: ReturnConversion::Direct,
                        })
                    }
                    ReturnContext::ClassInitializer(_) => Err(JavaHost::broken_bridge_contract(
                        "class initializer returns its owner",
                    )),
                }
            }
            HandleTarget::Callback(callback) => {
                let handle = CallbackHandle::new(
                    *callback,
                    carrier,
                    presence,
                    self.version,
                    self.context,
                    self.package,
                )?;
                match self.return_context {
                    ReturnContext::Api | ReturnContext::ClassFactory => Ok(CallReturn {
                        ty: ReturnType::Value(ValueType::Reference(handle.ty().clone())),
                        native: ReturnType::Value(ValueType::Primitive(handle.carrier())),
                        conversion: ReturnConversion::CallbackHandle(handle),
                    }),
                    ReturnContext::ClassInitializer(_) => Err(JavaHost::broken_bridge_contract(
                        "class initializer returns its owner",
                    )),
                }
            }
            _ => Err(JavaHost::unsupported("handle function return")),
        }
    }

    fn scalar_option(&mut self, primitive: BindingPrimitive) -> Result<CallReturn> {
        let option = ScalarOption::new(Primitive::try_from(primitive)?, self.version);
        Ok(CallReturn {
            ty: ReturnType::Value(ValueType::Reference(option.ty())),
            native: ReturnType::Value(ValueType::Reference(option.carrier())),
            conversion: ReturnConversion::ScalarOption(option),
        })
    }

    fn direct_vector(&mut self, element: &DirectVectorElementType) -> Result<CallReturn> {
        let vector = DirectVector::from_element(element, self.version, self.context)?;
        Ok(CallReturn {
            ty: ReturnType::Value(ValueType::Reference(vector.ty().clone())),
            native: ReturnType::Value(ValueType::Reference(CallReturn::byte_array())),
            conversion: ReturnConversion::DirectVector(vector),
        })
    }

    fn generated_type(&self, name: TypeIdentifier) -> TypeName {
        match self.package {
            Some(package) => package.type_name(name),
            None => TypeName::named(name),
        }
    }

    fn type_ref(&self, ty: &TypeRef) -> Result<TypeName> {
        match self.package {
            Some(package) => JavaType::qualified_type_ref(ty, self.version, self.context, package),
            None => JavaType::type_ref(ty, self.version, self.context),
        }
    }
}

impl CallReturn {
    fn runtime(&self) -> RuntimeRequirement {
        match self.conversion {
            ReturnConversion::Encoded(_) => RuntimeRequirement::Wire,
            ReturnConversion::DirectVector(_) => RuntimeRequirement::DirectVector,
            ReturnConversion::Void
            | ReturnConversion::Direct
            | ReturnConversion::DirectRecord(_)
            | ReturnConversion::DirectEnum(_)
            | ReturnConversion::ClassHandle(_)
            | ReturnConversion::CallbackHandle(_)
            | ReturnConversion::ScalarOption(_) => RuntimeRequirement::None,
        }
    }

    pub fn ty(&self) -> &ReturnType {
        &self.ty
    }

    pub fn statements(
        &self,
        call: Expression,
        version: JavaVersion,
        context: &RenderContext<Native>,
        package: Option<&JavaPackage>,
    ) -> Result<Vec<Statement>> {
        match &self.conversion {
            ReturnConversion::Void => Ok(vec![Statement::expression(call)]),
            ReturnConversion::Direct => Ok(vec![Statement::return_value(call)]),
            ReturnConversion::DirectRecord(record) => {
                Ok(Self::encoded_record_statements(record.clone(), call))
            }
            ReturnConversion::DirectEnum(enumeration) => {
                Ok(vec![Statement::return_value(Expression::static_call(
                    enumeration.clone(),
                    Identifier::known("fromValue"),
                    [call].into_iter().collect(),
                ))])
            }
            ReturnConversion::ClassHandle(handle) => handle.value_statements(call),
            ReturnConversion::CallbackHandle(handle) => handle.value_statements(call),
            ReturnConversion::Encoded(codec) => {
                let result = Identifier::known("__boltffi_result");
                let reader = Identifier::known("__boltffi_reader");
                let mut codec_reader = Reader::new(reader.clone(), version, context);
                if let Some(package) = package {
                    codec_reader = codec_reader.package(package);
                }
                let decoded = codec.render_with(&mut codec_reader)?.into_expression();
                Ok(vec![
                    Statement::value(Self::byte_array(), result.clone(), call),
                    Statement::value(
                        TypeName::named(TypeIdentifier::known("WireReader", version)),
                        reader,
                        Expression::construct(
                            TypeName::named(TypeIdentifier::known("WireReader", version)),
                            [Expression::identifier(result)].into_iter().collect(),
                        ),
                    ),
                    Statement::return_value(decoded),
                ])
            }
            ReturnConversion::ScalarOption(option) => {
                let result = Identifier::known("__boltffi_result");
                Ok(vec![
                    Statement::value(option.carrier(), result.clone(), call),
                    Statement::return_value(option.value(result)),
                ])
            }
            ReturnConversion::DirectVector(vector) => {
                let result = Identifier::known("__boltffi_result");
                Ok(vec![
                    Statement::value(Self::byte_array(), result.clone(), call),
                    Statement::return_value(
                        vector.returned_expression(Expression::identifier(result)),
                    ),
                ])
            }
        }
    }

    fn encoded_record_statements(record: TypeName, call: Expression) -> Vec<Statement> {
        vec![Statement::return_value(Expression::static_call(
            record,
            Identifier::known("fromByteArray"),
            [call].into_iter().collect(),
        ))]
    }

    fn byte_array() -> TypeName {
        TypeName::array(TypeName::primitive(Primitive::Byte))
    }
}

impl ErrorConversion {
    fn runtime(&self) -> RuntimeRequirement {
        match self {
            Self::Encoded { .. } => RuntimeRequirement::Wire,
            Self::None => RuntimeRequirement::None,
        }
    }

    fn from_error(error: Option<&Encoded<Native>>) -> Self {
        error.map_or(Self::None, |encoded| Self::Encoded {
            ty: encoded.ty().clone(),
            codec: encoded.read().clone(),
        })
    }

    fn wrap(
        self,
        success: Vec<Statement>,
        version: JavaVersion,
        context: &RenderContext<Native>,
        package: Option<&JavaPackage>,
        return_context: ReturnContext,
    ) -> Result<Vec<Statement>> {
        match (self, return_context.initializer_failure()) {
            (Self::None, _) => Ok(success),
            (Self::Encoded { .. }, Some(message)) => Ok(vec![Statement::try_catch(
                success,
                TypeName::named(TypeIdentifier::known(
                    "BoltFfiErrorBufferException",
                    version,
                )),
                Identifier::known("__boltffi_error"),
                vec![Statement::throw_value(Expression::construct(
                    TypeName::named(TypeIdentifier::known("RuntimeException", version)),
                    [Expression::string(StringLiteral::new(message))]
                        .into_iter()
                        .collect(),
                ))],
            )]),
            (Self::Encoded { ty, codec }, None) => {
                let error = Identifier::known("__boltffi_error");
                let reader = Identifier::known("__boltffi_error_reader");
                let mut codec_reader = Reader::new(reader.clone(), version, context);
                if let Some(package) = package {
                    codec_reader = codec_reader.package(package);
                }
                let decoded = codec.render_with(&mut codec_reader)?.into_expression();
                let thrown =
                    match ty {
                        TypeRef::String => Expression::construct(
                            TypeName::named(TypeIdentifier::known("RuntimeException", version)),
                            [decoded].into_iter().collect(),
                        ),
                        TypeRef::Record(_) => decoded,
                        TypeRef::Enum(id) => match context.enumeration(id).ok_or(
                            JavaHost::broken_bridge_contract(
                                "enum error type was not found in render context",
                            ),
                        )? {
                            EnumDecl::CStyle(_) => Expression::construct(
                                TypeName::nested(
                                    TypeName::named(Enumeration::type_name_for(
                                        id, context, version,
                                    )?),
                                    TypeIdentifier::known("Exception", version),
                                ),
                                [decoded].into_iter().collect(),
                            ),
                            EnumDecl::Data(enumeration)
                                if enumeration.variants().iter().all(|variant| {
                                    matches!(variant.payload(), DataVariantPayload::Unit)
                                }) =>
                            {
                                Expression::construct(
                                    TypeName::nested(
                                        TypeName::named(Enumeration::type_name_for(
                                            id, context, version,
                                        )?),
                                        TypeIdentifier::known("Exception", version),
                                    ),
                                    [decoded].into_iter().collect(),
                                )
                            }
                            EnumDecl::Data(_) => decoded,
                        },
                        _ => return Err(JavaHost::unsupported("Java throwable error type")),
                    };
                Ok(vec![Statement::try_catch(
                    success,
                    TypeName::named(TypeIdentifier::known(
                        "BoltFfiErrorBufferException",
                        version,
                    )),
                    error.clone(),
                    vec![
                        Statement::value(
                            TypeName::named(TypeIdentifier::known("WireReader", version)),
                            reader,
                            Expression::construct(
                                TypeName::named(TypeIdentifier::known("WireReader", version)),
                                [Expression::identifier(error)
                                    .call(Identifier::known("bytes"), ArgumentList::default())]
                                .into_iter()
                                .collect(),
                            ),
                        ),
                        Statement::throw_value(thrown),
                    ],
                )])
            }
        }
    }
}

impl Receiver {
    pub fn callback_handle() -> Self {
        Self {
            native: NativeArgument::direct(
                Expression::this().call(Identifier::known("rawHandle"), Default::default()),
            ),
            mutation: None,
            support: ReceiverSupport::Handle(native::HandleCarrier::CallbackHandle),
        }
    }

    pub fn class(carrier: native::HandleCarrier, receive: Receive) -> Result<Self> {
        Primitive::from_handle_carrier(carrier)?;
        match receive {
            Receive::ByRef | Receive::ByMutRef => Ok(Self {
                native: NativeArgument::direct(
                    Expression::this().call(Identifier::known("rawHandle"), Default::default()),
                ),
                mutation: None,
                support: ReceiverSupport::Handle(carrier),
            }),
            _ => Err(JavaHost::unsupported("class method receiver")),
        }
    }

    pub fn direct(ty: TypeIdentifier, receive: Receive) -> Result<Self> {
        let value =
            Expression::this().call(Identifier::known("toDirectBuffer"), Default::default());
        match receive {
            Receive::ByMutRef => {
                let buffer = Identifier::known("__boltffi_receiver");
                Ok(Self {
                    native: NativeArgument {
                        owned_class: None,
                        expressions: vec![Expression::identifier(buffer.clone())],
                        acquire: Vec::new(),
                        prepare: vec![Statement::value(
                            TypeName::qualified(
                                [Identifier::known("java"), Identifier::known("nio")].into(),
                                TypeIdentifier::known("ByteBuffer", JavaVersion::JAVA_8),
                            ),
                            buffer.clone(),
                            value,
                        )],
                        cleanup: Vec::new(),
                        runtime: RuntimeRequirement::None,
                    },
                    mutation: Some(ReceiverMutation::Direct { ty, buffer }),
                    support: ReceiverSupport::Direct,
                })
            }
            Receive::ByRef | Receive::ByValue => Ok(Self {
                native: NativeArgument::direct(value),
                mutation: None,
                support: ReceiverSupport::Direct,
            }),
        }
    }

    pub fn encoded(
        ty: TypeIdentifier,
        receive: Receive,
        codec: &boltffi_binding::WritePlan,
        version: JavaVersion,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        WireBuffer::receiver(version)
            .and_then(|buffer| buffer.write(codec, Expression::this(), context))
            .map(NativeArgument::encoded)
            .map(|native| Self {
                native,
                mutation: (receive == Receive::ByMutRef)
                    .then_some(ReceiverMutation::Encoded { ty }),
                support: ReceiverSupport::Encoded,
            })
    }

    pub fn enumeration(receive: Receive) -> Result<Self> {
        match receive {
            Receive::ByRef | Receive::ByValue => Ok(Self {
                native: NativeArgument::direct(
                    Expression::this().call(Identifier::known("nativeValue"), Default::default()),
                ),
                mutation: None,
                support: ReceiverSupport::Direct,
            }),
            _ => Err(JavaHost::unsupported("mutable c-style enum receiver")),
        }
    }
}
