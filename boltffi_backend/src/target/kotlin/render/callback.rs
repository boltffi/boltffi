use askama::Template as AskamaTemplate;
use boltffi_binding::{
    CallbackDecl, CallbackId, ClosureReturn, CustomTypeId, DirectValueType,
    DirectVectorElementType, Direction, EnumId, ErrorChannel, ExecutionDecl, HandlePresence,
    HandleTarget, ImportedMethodDecl, IntoRust, Native, OutOfRust, OutgoingParam, ParamDecl,
    ParamPlan, ParamPlanRender, Primitive, ReadPlan, ReturnPlan as BindingReturnPlan,
    ReturnPlanRender, Surface, TypeRef, VTableSlot, WritePlan,
};

use crate::{
    bridge::jni::{
        CallbackCompletionPayloadValue, CallbackHandleMethod as JniCallbackHandleMethod,
        CallbackMethod as JniCallbackMethod, CallbackRegistration, JniBridgeContract,
    },
    core::{Emitted, Error, RenderContext, Result},
    target::kotlin::{
        KotlinApiStyle, KotlinHost,
        codec::{Reader, ScalarOption, WireBuffer},
        name_style::Name,
        primitive::KotlinPrimitive,
        render::{
            Documentation,
            class::{ClassHandle, OwnedCallTemplate, OwnedClassArgument},
            direct_vector::DirectVector,
            enumeration::Enumeration,
            jvm_invocation,
            native::NativeCall,
            record::Record,
            signature::{Parameter, validate_reserved_members},
            type_name::KotlinType,
        },
        syntax::{ArgumentList, Expression, Identifier, Literal, Statement, TypeName},
    },
};

#[derive(AskamaTemplate)]
#[template(path = "target/kotlin/callback.kt", escape = "none")]
struct CallbackTemplate {
    callback: Callback,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Callback {
    name: TypeName,
    documentation: Documentation,
    map_name: TypeName,
    callbacks_name: TypeName,
    bridge_name: TypeName,
    handle_name: TypeName,
    handle_release: Option<Identifier>,
    methods: Vec<Method>,
    handle_methods: Vec<HandleMethod>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Method {
    name: Identifier,
    documentation: Documentation,
    jvm_name: Identifier,
    public_parameters: Vec<Parameter>,
    jvm_parameters: Vec<Parameter>,
    public_return: Option<TypeName>,
    jvm_return: Option<TypeName>,
    setup: Vec<Statement>,
    call_return: Vec<Statement>,
    asynchronous: bool,
    async_body: Option<AsyncMethodBody>,
    transfers_classes: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HandleMethod {
    name: Identifier,
    parameters: Vec<Parameter>,
    returns: Option<TypeName>,
    setup: Vec<Statement>,
    call: Vec<Statement>,
    cleanup: Vec<Statement>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AsyncMethodBody {
    statements: Vec<Statement>,
    failure: Statement,
}

pub struct CallbackHandle {
    ty: TypeName,
    bridge: TypeName,
    handle: TypeName,
    presence: HandlePresence,
}

struct CallbackRegistrationSet<'bridge> {
    registrations: &'bridge [CallbackRegistration],
}

struct ReturnRender<'context> {
    source_name: Name,
    host: &'context KotlinHost,
    context: &'context RenderContext<'context, Native>,
}

struct HandleParameterRender<'context> {
    source_name: Name,
    name: Identifier,
    host: &'context KotlinHost,
    context: &'context RenderContext<'context, Native>,
}

struct HandleReturnRender<'context> {
    host: &'context KotlinHost,
    context: &'context RenderContext<'context, Native>,
}

struct ReturnValue {
    public_ty: Option<TypeName>,
    jvm_ty: Option<TypeName>,
    conversion: ReturnConversion,
}

enum ReturnConversion {
    Void,
    Direct(DirectValueType),
    DirectRecord,
    DirectEnum {
        repr: Primitive,
    },
    Encoded {
        codec: <IntoRust as Direction>::Codec,
        source_name: Name,
    },
    ScalarOption(Primitive),
    DirectVector(DirectVector),
    ClassHandle(ClassHandle),
    CallbackHandle(CallbackHandle),
}

struct FallibleReturn<'error> {
    source_name: Name,
    error_ty: &'error TypeRef,
    error_codec: &'error WritePlan,
}

struct HandleParameter {
    owned_class: Option<OwnedClassArgument>,
    public: Parameter,
    native_arguments: Vec<Expression>,
    setup: Vec<Statement>,
    cleanup: Vec<Statement>,
}

struct HandleReturn {
    ty: Option<TypeName>,
    conversion: HandleReturnConversion,
}

enum HandleReturnConversion {
    Void,
    Direct(Primitive),
    DirectRecord(TypeName),
    DirectEnum(TypeName),
    DirectVector(DirectVector),
    Encoded(ReadPlan),
    ClassHandle(ClassHandle),
    CallbackHandle(CallbackHandle),
    ScalarOption(Primitive),
}

struct AsyncCompletion {
    success: Identifier,
    failure: Identifier,
    payload: Option<CallbackCompletionPayloadValue>,
    callback: Identifier,
    context: Identifier,
}

impl Callback {
    pub fn from_declaration(
        decl: &CallbackDecl<Native>,
        host: &KotlinHost,
        bridge: &JniBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let registration = CallbackRegistrationSet::new(bridge.callbacks()).get(decl)?;
        let name = Name::new(decl.name()).type_name();
        if decl.protocol().vtable().methods().len() != registration.methods().len() {
            return Err(Error::BrokenBridgeContract {
                bridge: "jni",
                invariant: "callback declaration method count does not match JNI registration",
            });
        }
        let methods = decl
            .protocol()
            .vtable()
            .methods()
            .iter()
            .zip(registration.methods())
            .map(|(source, method)| Method::from_declaration(source, method, host, bridge, context))
            .collect::<Result<Vec<_>>>()?;
        if !registration.handle_methods().is_empty()
            && decl.protocol().vtable().methods().len() != registration.handle_methods().len()
        {
            return Err(Error::BrokenBridgeContract {
                bridge: "jni",
                invariant: "callback declaration method count does not match JNI handle methods",
            });
        }
        let handle_methods = decl
            .protocol()
            .vtable()
            .methods()
            .iter()
            .zip(registration.handle_methods())
            .map(|(source, method)| HandleMethod::from_declaration(source, method, host, context))
            .collect::<Result<Vec<_>>>()?;
        let handle_name = TypeName::new(format!("{name}Handle"));
        validate_reserved_members(
            &handle_name,
            &["close", "rawHandle", "requireOpen"],
            handle_methods
                .iter()
                .filter(|method| method.parameters().is_empty())
                .map(HandleMethod::name),
        )?;
        let handle_release = bridge
            .callback_handle_lifecycle()
            .map(|lifecycle| Identifier::escape(lifecycle.release_method().as_str()))
            .transpose()?;
        if !handle_methods.is_empty() && handle_release.is_none() {
            return Err(Error::BrokenBridgeContract {
                bridge: "jni",
                invariant: "callback handle methods have no lifecycle methods",
            });
        }
        Ok(Self {
            documentation: Documentation::new(decl.meta().doc()),
            map_name: TypeName::new(format!("{name}Map")),
            callbacks_name: TypeName::new(format!("{name}Callbacks")),
            bridge_name: TypeName::new(format!("{name}Bridge")),
            handle_name,
            handle_release,
            name,
            methods,
            handle_methods,
        })
    }

    pub fn render(self) -> Result<Emitted> {
        Ok(Emitted::primary(
            CallbackTemplate { callback: self }.render()?,
        ))
    }

    pub fn name(&self) -> &TypeName {
        &self.name
    }

    pub fn documentation(&self) -> &Documentation {
        &self.documentation
    }

    pub fn map_name(&self) -> &TypeName {
        &self.map_name
    }

    pub fn callbacks_name(&self) -> &TypeName {
        &self.callbacks_name
    }

    pub fn bridge_name(&self) -> &TypeName {
        &self.bridge_name
    }

    pub fn handle_name(&self) -> &TypeName {
        &self.handle_name
    }

    pub fn handle_release(&self) -> Option<&Identifier> {
        self.handle_release.as_ref()
    }

    pub fn methods(&self) -> &[Method] {
        &self.methods
    }

    /// Kotlin permits the `fun` modifier only on interfaces with exactly one
    /// abstract method; a `fun interface` gains SAM conversion, so callers can
    /// pass a lambda instead of an `object :` expression.
    pub fn fun_interface(&self) -> bool {
        self.methods.len() == 1
    }

    pub fn handle_methods(&self) -> &[HandleMethod] {
        &self.handle_methods
    }
}

impl Method {
    pub fn transfers_classes(&self) -> bool {
        self.transfers_classes
    }

    pub fn name(&self) -> &Identifier {
        &self.name
    }

    pub fn documentation(&self) -> &Documentation {
        &self.documentation
    }

    pub fn jvm_name(&self) -> &Identifier {
        &self.jvm_name
    }

    pub fn public_parameters(&self) -> &[Parameter] {
        &self.public_parameters
    }

    pub fn jvm_parameters(&self) -> &[Parameter] {
        &self.jvm_parameters
    }

    pub fn public_return(&self) -> Option<&TypeName> {
        self.public_return.as_ref()
    }

    pub fn jvm_return(&self) -> Option<&TypeName> {
        self.jvm_return.as_ref()
    }

    pub fn call_return(&self) -> &[Statement] {
        &self.call_return
    }

    pub fn setup(&self) -> &[Statement] {
        &self.setup
    }

    pub fn asynchronous(&self) -> bool {
        self.asynchronous
    }

    pub fn async_body(&self) -> Option<&AsyncMethodBody> {
        self.async_body.as_ref()
    }
}

impl AsyncMethodBody {
    pub fn statements(&self) -> &[Statement] {
        &self.statements
    }

    pub fn failure(&self) -> &Statement {
        &self.failure
    }
}

impl Method {
    fn from_declaration(
        source: &ImportedMethodDecl<Native, VTableSlot>,
        method: &JniCallbackMethod,
        host: &KotlinHost,
        bridge: &JniBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let callable = source.callable();
        if source.target().as_str() != method.method().as_str() {
            return Err(Error::BrokenBridgeContract {
                bridge: "jni",
                invariant: "callback declaration method does not match JNI registration method",
            });
        }
        let asynchronous = match callable.execution() {
            ExecutionDecl::Synchronous(_) => false,
            ExecutionDecl::Asynchronous(_) => true,
        };
        let async_completion = if asynchronous {
            Some(AsyncCompletion::from_method(method, bridge)?)
        } else {
            None
        };
        let mut parameters = callable
            .params()
            .iter()
            .map(|parameter| jvm_invocation::Parameter::from_declaration(parameter, host, context))
            .collect::<Result<Vec<_>>>()?;
        if method.transfers_classes() {
            parameters
                .iter_mut()
                .enumerate()
                .try_for_each(|(index, parameter)| {
                    let local = Identifier::parse(format!("__boltffiArgument{index}"))?;
                    parameter.bind_argument(local);
                    Ok::<_, Error>(())
                })?;
        }
        let source_name = Name::new(source.name());
        let fallible =
            FallibleReturn::from_channel(source_name.clone(), callable.error().channel())?;
        let return_value = callable.returns().plan().render_with(&mut ReturnRender {
            source_name,
            host,
            context,
        })?;
        let implementation = Expression::identifier(Identifier::parse("impl")?);
        let interface_call = Expression::call(
            implementation,
            Name::new(source.name()).function()?,
            parameters
                .iter()
                .map(|parameter| parameter.argument().clone())
                .collect::<ArgumentList>(),
        );
        let interface_call = match &fallible {
            Some(fallible) => fallible.guard(interface_call, host, context)?,
            None => interface_call,
        };
        let public_return = return_value.public_ty.clone();
        let jvm_parameters = parameters
            .iter()
            .map(|parameter| parameter.jvm().clone())
            .chain(
                async_completion
                    .as_ref()
                    .map(AsyncCompletion::parameters)
                    .unwrap_or_default(),
            )
            .collect();
        let call_return = match &async_completion {
            Some(_) => Vec::new(),
            None => return_value.statements(interface_call.clone(), host, context)?,
        };
        let async_body = async_completion
            .as_ref()
            .map(|completion| {
                AsyncMethodBody::from_call(interface_call, &return_value, completion, host, context)
            })
            .transpose()?;
        Ok(Self {
            name: Name::new(source.name()).function()?,
            documentation: Documentation::new(source.meta().doc()),
            jvm_name: Identifier::escape(method.method().as_str())?,
            public_parameters: parameters
                .iter()
                .map(|parameter| parameter.public().clone())
                .collect(),
            setup: parameters
                .iter()
                .flat_map(|parameter| parameter.setup().iter().cloned())
                .collect(),
            jvm_parameters,
            public_return,
            jvm_return: if asynchronous {
                None
            } else {
                return_value.jvm_ty.clone()
            },
            call_return,
            asynchronous,
            async_body,
            transfers_classes: method.transfers_classes(),
        })
    }
}

impl AsyncMethodBody {
    fn from_call(
        call: Expression,
        return_value: &ReturnValue,
        completion: &AsyncCompletion,
        host: &KotlinHost,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        Ok(Self {
            statements: return_value
                .completion_success_statements(call, completion, host, context)?,
            failure: completion
                .failure_statement(Expression::identifier(Identifier::parse("throwable")?)),
        })
    }
}

impl AsyncCompletion {
    fn from_method(method: &JniCallbackMethod, bridge: &JniBridgeContract) -> Result<Self> {
        let completions = method.completions();
        let completion = match completions.as_slice() {
            [completion] => completion,
            [] => {
                return Err(Error::BrokenBridgeContract {
                    bridge: "jni",
                    invariant: "async callback method has no JNI completion argument",
                });
            }
            _ => {
                return Err(Error::BrokenBridgeContract {
                    bridge: "jni",
                    invariant: "async callback method has more than one JNI completion argument",
                });
            }
        };
        let invoker = bridge.callback_completion(completion)?;
        Ok(Self {
            success: Identifier::escape(invoker.success_method().as_str())?,
            failure: Identifier::escape(invoker.failure_method().as_str())?,
            payload: invoker.payload().map(|payload| payload.value()),
            callback: Identifier::parse("callbackToken")?,
            context: Identifier::parse("callbackContext")?,
        })
    }

    fn parameters(&self) -> Vec<Parameter> {
        [
            Parameter::new(self.callback.clone(), TypeName::long()),
            Parameter::new(self.context.clone(), TypeName::long()),
        ]
        .into_iter()
        .collect()
    }

    fn success_statement(&self, payload: Option<Expression>) -> Statement {
        self.call(&self.success, payload)
    }

    fn failure_statement(&self, exception: Expression) -> Statement {
        self.call(&self.failure, Some(exception))
    }

    fn call(&self, method: &Identifier, payload: Option<Expression>) -> Statement {
        let arguments = [
            Expression::identifier(self.callback.clone()),
            Expression::identifier(self.context.clone()),
        ]
        .into_iter()
        .chain(payload)
        .collect::<Vec<_>>();
        Statement::expression(NativeCall::new(method.clone(), arguments).expression())
    }
}

impl<'error> FallibleReturn<'error> {
    fn from_channel(
        source_name: Name,
        channel: ErrorChannel<'error, Native, IntoRust>,
    ) -> Result<Option<Self>> {
        match channel {
            ErrorChannel::None => Ok(None),
            ErrorChannel::Encoded { ty, codec, .. } => Ok(Some(Self {
                source_name,
                error_ty: ty,
                error_codec: codec,
            })),
        }
    }

    fn guard(
        &self,
        call: Expression,
        host: &KotlinHost,
        context: &RenderContext<Native>,
    ) -> Result<Expression> {
        let error = self.source_name.generated("error")?;
        let bytes = self.error_expression(
            self.error_payload(Expression::identifier(error.clone()))?,
            host,
            context,
        )?;
        Ok(call.try_catch(
            error,
            self.catch_type(host, context)?,
            Expression::throwing(Expression::construct(
                TypeName::new("BoltFfiErrorBufferException"),
                [bytes].into_iter().collect::<ArgumentList>(),
            )),
        ))
    }
}

impl HandleMethod {
    pub fn name(&self) -> &Identifier {
        &self.name
    }

    pub fn parameters(&self) -> &[Parameter] {
        &self.parameters
    }

    pub fn returns(&self) -> Option<&TypeName> {
        self.returns.as_ref()
    }

    pub fn setup(&self) -> &[Statement] {
        &self.setup
    }

    pub fn call(&self) -> &[Statement] {
        &self.call
    }

    pub fn cleanup(&self) -> &[Statement] {
        &self.cleanup
    }

    pub fn has_cleanup(&self) -> bool {
        !self.cleanup.is_empty()
    }
}

impl HandleMethod {
    fn from_declaration(
        source: &ImportedMethodDecl<Native, VTableSlot>,
        method: &JniCallbackHandleMethod,
        host: &KotlinHost,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let callable = source.callable();
        if !matches!(callable.error().channel(), ErrorChannel::None) {
            return Err(KotlinHost::unsupported("callback method error return"));
        }
        if !matches!(callable.execution(), ExecutionDecl::Synchronous(_)) {
            return Err(KotlinHost::unsupported("async callback method"));
        }
        if source.target().as_str() != method.slot().as_str() {
            return Err(Error::BrokenBridgeContract {
                bridge: "jni",
                invariant: "callback declaration method does not match JNI handle method",
            });
        }
        let parameters = callable
            .params()
            .iter()
            .map(|parameter| HandleParameter::from_declaration(parameter, host, context))
            .collect::<Result<Vec<_>>>()?;
        let returned = callable
            .returns()
            .plan()
            .render_with(&mut HandleReturnRender { host, context })?;
        let native_arguments = std::iter::once(Expression::call(
            Expression::this(),
            Identifier::parse("requireOpen")?,
            ArgumentList::default(),
        ))
        .chain(
            parameters
                .iter()
                .flat_map(|parameter| parameter.native_arguments.iter().cloned()),
        )
        .collect::<Vec<_>>();
        let native_call = OwnedCallTemplate::expression(
            Identifier::escape(method.method().as_str())?,
            native_arguments,
            parameters
                .iter()
                .filter_map(|parameter| parameter.owned_class.as_ref())
                .collect(),
        )?;
        Ok(Self {
            name: Name::new(source.name()).function()?,
            parameters: parameters
                .iter()
                .map(|parameter| parameter.public.clone())
                .collect(),
            returns: returned.ty.clone(),
            setup: parameters
                .iter()
                .flat_map(|parameter| parameter.setup.iter().cloned())
                .collect(),
            call: returned.statements(native_call, host, context)?,
            cleanup: parameters
                .into_iter()
                .flat_map(|parameter| parameter.cleanup)
                .collect(),
        })
    }
}

impl CallbackHandle {
    pub fn new(
        id: CallbackId,
        presence: HandlePresence,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let callback = context.callback(id).ok_or(KotlinHost::unsupported(
            "callback handle without declaration",
        ))?;
        let ty = Name::new(callback.name()).type_name();
        Ok(Self {
            bridge: TypeName::new(format!("{ty}Bridge")),
            handle: TypeName::new(format!("{ty}Handle")),
            ty,
            presence,
        })
    }

    pub fn ty(&self) -> Result<TypeName> {
        match self.presence {
            HandlePresence::Required => Ok(self.ty.clone()),
            HandlePresence::Nullable => Ok(self.ty.clone().nullable()),
        }
    }

    pub fn parameter_argument(&self, value: Expression) -> Result<Expression> {
        let create = Identifier::parse("create")?;
        let required = Expression::call(
            self.bridge.clone(),
            create.clone(),
            [value.clone()].into_iter().collect::<ArgumentList>(),
        );
        Ok(match self.presence {
            HandlePresence::Required => required,
            HandlePresence::Nullable => value.let_or_else(
                Identifier::parse("__boltffi_callback")?,
                Expression::call(
                    self.bridge.clone(),
                    create,
                    [Expression::identifier(Identifier::parse(
                        "__boltffi_callback",
                    )?)]
                    .into_iter()
                    .collect::<ArgumentList>(),
                ),
                Expression::long(0),
            ),
        })
    }

    pub fn value_expression(&self, value: Expression) -> Result<Expression> {
        let handle = Expression::construct(
            self.handle.clone(),
            [value.clone()].into_iter().collect::<ArgumentList>(),
        );
        Ok(match self.presence {
            HandlePresence::Required => handle,
            HandlePresence::Nullable => Expression::conditional(
                value.equal(Expression::long(0)),
                Expression::null(),
                handle,
            ),
        })
    }

    pub fn value_statements(&self, call: Expression) -> Result<Vec<Statement>> {
        let result = Identifier::parse("__boltffi_result")?;
        let value = Expression::identifier(result.clone());
        let returned = self.value_expression(value)?;
        Ok(vec![
            Statement::value(result, call),
            Statement::expression(returned),
        ])
    }
}

impl<'bridge> CallbackRegistrationSet<'bridge> {
    fn new(registrations: &'bridge [CallbackRegistration]) -> Self {
        Self { registrations }
    }

    fn get(&self, decl: &CallbackDecl<Native>) -> Result<&'bridge CallbackRegistration> {
        self.registrations
            .iter()
            .find(|registration| {
                registration.register().as_str() == decl.protocol().register().name().as_str()
            })
            .ok_or(Error::BrokenBridgeContract {
                bridge: "jni",
                invariant: "callback declaration has no JNI registration",
            })
    }
}

impl HandleParameter {
    fn from_declaration(
        parameter: &ParamDecl<Native, OutOfRust>,
        host: &KotlinHost,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let OutgoingParam::Value(plan) = parameter.payload() else {
            return Err(KotlinHost::unsupported(
                "callback handle method closure parameter",
            ));
        };
        let source_name = Name::new(parameter.name());
        let name = source_name.parameter()?;
        plan.render_with(&mut HandleParameterRender {
            source_name,
            name,
            host,
            context,
        })
    }
}

impl<'plan> ParamPlanRender<'plan, Native, OutOfRust> for HandleParameterRender<'_> {
    type Output = Result<HandleParameter>;

    fn direct(
        &mut self,
        ty: &'plan DirectValueType,
        _receive: <OutOfRust as Direction>::Receive,
    ) -> Self::Output {
        let value = Expression::identifier(self.name.clone());
        match ty {
            DirectValueType::Primitive(primitive) => Ok(HandleParameter {
                owned_class: None,
                public: Parameter::new(
                    self.name.clone(),
                    KotlinPrimitive::new(*primitive).api_type()?,
                ),
                native_arguments: vec![KotlinPrimitive::new(*primitive).native_argument(value)?],
                setup: Vec::new(),
                cleanup: Vec::new(),
            }),
            DirectValueType::Record(record) => {
                let ty = Record::type_name_from_id(*record, self.context)?;
                Ok(HandleParameter {
                    owned_class: None,
                    public: Parameter::new(self.name.clone(), ty),
                    native_arguments: vec![Record::direct_buffer_expression(value)?],
                    setup: Vec::new(),
                    cleanup: Vec::new(),
                })
            }
            DirectValueType::Enum(enumeration) => {
                let enumeration = Enumeration::from_id(*enumeration, self.host, self.context)?;
                Ok(HandleParameter {
                    owned_class: None,
                    public: Parameter::new(self.name.clone(), enumeration.name().clone()),
                    native_arguments: vec![
                        KotlinPrimitive::new(enumeration.repr()?).native_argument(
                            Expression::property(value, Identifier::parse("value")?),
                        )?,
                    ],
                    setup: Vec::new(),
                    cleanup: Vec::new(),
                })
            }
        }
    }

    fn encoded(
        &mut self,
        ty: &'plan TypeRef,
        codec: &'plan <OutOfRust as Direction>::Codec,
        _shape: <Native as Surface>::BufferShape,
        _receive: <OutOfRust as Direction>::Receive,
    ) -> Self::Output {
        let write = WireBuffer::new(&self.source_name)?.write_value(
            &codec.write_self_value(),
            Expression::identifier(self.name.clone()),
            self.host,
            self.context,
        )?;
        let (setup, native_arguments, cleanup) = write.into_direct_parts();
        Ok(HandleParameter {
            owned_class: None,
            public: Parameter::new(self.name.clone(), KotlinType::type_ref(ty, self.context)?),
            native_arguments,
            setup,
            cleanup,
        })
    }

    fn handle(
        &mut self,
        target: &'plan HandleTarget,
        _carrier: <Native as Surface>::HandleCarrier,
        presence: HandlePresence,
        _receive: <OutOfRust as Direction>::Receive,
    ) -> Self::Output {
        let value = Expression::identifier(self.name.clone());
        match target {
            HandleTarget::Class(class) => {
                let handle = ClassHandle::new(*class, presence, self.context)?;
                let declaration = self.context.class(*class).ok_or_else(|| {
                    KotlinHost::unsupported("missing class declaration for ownership transfer")
                })?;
                let local = self.source_name.generated("owned_handle")?;
                Ok(HandleParameter {
                    owned_class: Some(OwnedClassArgument {
                        parameter: self.name.clone(),
                        local: local.clone(),
                        release: Identifier::escape(declaration.release().name().as_str())?,
                        presence,
                    }),
                    public: Parameter::new(self.name.clone(), handle.ty()?),
                    native_arguments: vec![Expression::identifier(local)],
                    setup: Vec::new(),
                    cleanup: Vec::new(),
                })
            }
            HandleTarget::Callback(callback) => {
                let handle = CallbackHandle::new(*callback, presence, self.context)?;
                Ok(HandleParameter {
                    owned_class: None,
                    public: Parameter::new(self.name.clone(), handle.ty()?),
                    native_arguments: vec![handle.parameter_argument(value)?],
                    setup: Vec::new(),
                    cleanup: Vec::new(),
                })
            }
            HandleTarget::Stream(_) => Err(KotlinHost::unsupported(
                "callback handle method stream parameter",
            )),
        }
    }

    fn scalar_option(&mut self, primitive: Primitive) -> Self::Output {
        let option = ScalarOption::new(primitive);
        Ok(HandleParameter {
            owned_class: None,
            public: Parameter::new(self.name.clone(), option.ty()?),
            native_arguments: vec![option.argument(Expression::identifier(self.name.clone()))?],
            setup: Vec::new(),
            cleanup: Vec::new(),
        })
    }

    fn direct_vector(
        &mut self,
        element: &'plan DirectVectorElementType,
        _: <Native as Surface>::BufferShape,
        _: (),
    ) -> Self::Output {
        let vector = DirectVector::from_element(element, self.context)?;
        Ok(HandleParameter {
            owned_class: None,
            public: Parameter::new(self.name.clone(), vector.ty().clone()),
            native_arguments: vec![
                vector.native_argument(Expression::identifier(self.name.clone()))?,
            ],
            setup: Vec::new(),
            cleanup: Vec::new(),
        })
    }

    fn custom(
        &mut self,
        id: CustomTypeId,
        representation: &'plan ParamPlan<Native, OutOfRust>,
    ) -> Self::Output {
        let parameter = representation.render_with(self)?;
        Ok(HandleParameter {
            public: Parameter::new(
                self.name.clone(),
                KotlinType::type_ref(&TypeRef::Custom(id), self.context)?,
            ),
            ..parameter
        })
    }
}

impl<'plan> ReturnPlanRender<'plan, Native, IntoRust> for ReturnRender<'_> {
    type Output = Result<ReturnValue>;

    fn void(&mut self) -> Self::Output {
        Ok(ReturnValue {
            public_ty: None,
            jvm_ty: None,
            conversion: ReturnConversion::Void,
        })
    }

    fn direct(&mut self, ty: &'plan DirectValueType) -> Self::Output {
        match ty {
            DirectValueType::Primitive(primitive) => Ok(ReturnValue {
                public_ty: Some(KotlinPrimitive::new(*primitive).api_type()?),
                jvm_ty: Some(KotlinPrimitive::new(*primitive).native_type()?),
                conversion: ReturnConversion::Direct(ty.clone()),
            }),
            DirectValueType::Record(record) => {
                let ty = Record::type_name_from_id(*record, self.context)
                    .map(|name| self.host.generated_type(name))?;
                Ok(ReturnValue {
                    public_ty: Some(ty.clone()),
                    jvm_ty: Some(TypeName::byte_array(false)),
                    conversion: ReturnConversion::DirectRecord,
                })
            }
            DirectValueType::Enum(enumeration) => {
                Self::direct_enum(*enumeration, self.host, self.context)
            }
        }
    }

    fn encoded(
        &mut self,
        ty: &'plan TypeRef,
        codec: &'plan <IntoRust as Direction>::Codec,
        _shape: <Native as Surface>::BufferShape,
    ) -> Self::Output {
        Ok(ReturnValue {
            public_ty: Some(KotlinType::type_ref(ty, self.context)?),
            jvm_ty: Some(TypeName::byte_array(false)),
            conversion: ReturnConversion::Encoded {
                codec: codec.clone(),
                source_name: self.source_name.clone(),
            },
        })
    }

    fn handle(
        &mut self,
        target: &'plan HandleTarget,
        _carrier: <Native as Surface>::HandleCarrier,
        presence: HandlePresence,
    ) -> Self::Output {
        match target {
            HandleTarget::Class(class) => {
                let handle = ClassHandle::new(*class, presence, self.context)?;
                Ok(ReturnValue {
                    public_ty: Some(handle.ty()?),
                    jvm_ty: Some(TypeName::long()),
                    conversion: ReturnConversion::ClassHandle(handle),
                })
            }
            HandleTarget::Callback(callback) => {
                let handle = CallbackHandle::new(*callback, presence, self.context)?;
                Ok(ReturnValue {
                    public_ty: Some(handle.ty()?),
                    jvm_ty: Some(TypeName::long()),
                    conversion: ReturnConversion::CallbackHandle(handle),
                })
            }
            HandleTarget::Stream(_) => {
                Err(KotlinHost::unsupported("callback method stream return"))
            }
        }
    }

    fn scalar_option(&mut self, primitive: Primitive) -> Self::Output {
        let option = ScalarOption::new(primitive);
        Ok(ReturnValue {
            public_ty: Some(option.ty()?),
            jvm_ty: Some(option.carrier()?),
            conversion: ReturnConversion::ScalarOption(primitive),
        })
    }

    fn direct_vector(&mut self, element: &'plan DirectVectorElementType) -> Self::Output {
        let vector = DirectVector::from_element(element, self.context)?;
        Ok(ReturnValue {
            public_ty: Some(vector.ty().clone()),
            jvm_ty: Some(TypeName::byte_array(false)),
            conversion: ReturnConversion::DirectVector(vector),
        })
    }

    fn closure(&mut self, _closure: &'plan ClosureReturn<Native, IntoRust>) -> Self::Output {
        Err(KotlinHost::unsupported("callback method closure return"))
    }

    fn custom(
        &mut self,
        id: CustomTypeId,
        representation: &'plan BindingReturnPlan<Native, IntoRust>,
    ) -> Self::Output {
        let returned = representation.render_with(self)?;
        Ok(ReturnValue {
            public_ty: Some(KotlinType::type_ref(&TypeRef::Custom(id), self.context)?),
            ..returned
        })
    }
}

impl<'plan> ReturnPlanRender<'plan, Native, IntoRust> for HandleReturnRender<'_> {
    type Output = Result<HandleReturn>;

    fn void(&mut self) -> Self::Output {
        Ok(HandleReturn {
            ty: None,
            conversion: HandleReturnConversion::Void,
        })
    }

    fn direct(&mut self, ty: &'plan DirectValueType) -> Self::Output {
        match ty {
            DirectValueType::Primitive(primitive) => Ok(HandleReturn {
                ty: Some(KotlinPrimitive::new(*primitive).api_type()?),
                conversion: HandleReturnConversion::Direct(*primitive),
            }),
            DirectValueType::Record(record) => {
                let ty = Record::type_name_from_id(*record, self.context)?;
                Ok(HandleReturn {
                    ty: Some(ty.clone()),
                    conversion: HandleReturnConversion::DirectRecord(ty),
                })
            }
            DirectValueType::Enum(enumeration) => {
                let enumeration = Enumeration::from_id(*enumeration, self.host, self.context)?;
                let ty = enumeration.name().clone();
                Ok(HandleReturn {
                    ty: Some(ty.clone()),
                    conversion: HandleReturnConversion::DirectEnum(ty),
                })
            }
        }
    }

    fn encoded(
        &mut self,
        ty: &'plan TypeRef,
        codec: &'plan <IntoRust as Direction>::Codec,
        _shape: <Native as Surface>::BufferShape,
    ) -> Self::Output {
        Ok(HandleReturn {
            ty: Some(KotlinType::type_ref(ty, self.context)?),
            conversion: HandleReturnConversion::Encoded(codec.read_plan()),
        })
    }

    fn handle(
        &mut self,
        target: &'plan HandleTarget,
        _carrier: <Native as Surface>::HandleCarrier,
        presence: HandlePresence,
    ) -> Self::Output {
        match target {
            HandleTarget::Class(class) => {
                let handle = ClassHandle::new(*class, presence, self.context)?;
                Ok(HandleReturn {
                    ty: Some(handle.ty()?),
                    conversion: HandleReturnConversion::ClassHandle(handle),
                })
            }
            HandleTarget::Callback(callback) => {
                let handle = CallbackHandle::new(*callback, presence, self.context)?;
                Ok(HandleReturn {
                    ty: Some(handle.ty()?),
                    conversion: HandleReturnConversion::CallbackHandle(handle),
                })
            }
            HandleTarget::Stream(_) => Err(KotlinHost::unsupported(
                "callback handle method stream return",
            )),
        }
    }

    fn scalar_option(&mut self, primitive: Primitive) -> Self::Output {
        Ok(HandleReturn {
            ty: Some(ScalarOption::new(primitive).ty()?),
            conversion: HandleReturnConversion::ScalarOption(primitive),
        })
    }

    fn direct_vector(&mut self, element: &'plan DirectVectorElementType) -> Self::Output {
        let vector = DirectVector::from_element(element, self.context)?;
        Ok(HandleReturn {
            ty: Some(vector.ty().clone()),
            conversion: HandleReturnConversion::DirectVector(vector),
        })
    }

    fn closure(&mut self, _closure: &'plan ClosureReturn<Native, IntoRust>) -> Self::Output {
        Err(KotlinHost::unsupported(
            "callback handle method closure return",
        ))
    }

    fn custom(
        &mut self,
        id: CustomTypeId,
        representation: &'plan BindingReturnPlan<Native, IntoRust>,
    ) -> Self::Output {
        let returned = representation.render_with(self)?;
        Ok(HandleReturn {
            ty: Some(KotlinType::type_ref(&TypeRef::Custom(id), self.context)?),
            ..returned
        })
    }
}

impl ReturnRender<'_> {
    fn direct_enum(
        enumeration: EnumId,
        host: &KotlinHost,
        context: &RenderContext<Native>,
    ) -> Result<ReturnValue> {
        let enumeration = Enumeration::from_id(enumeration, host, context)?;
        let repr = enumeration.repr()?;
        let ty = host.generated_type(enumeration.name().clone());
        Ok(ReturnValue {
            public_ty: Some(ty),
            jvm_ty: Some(KotlinPrimitive::new(repr).native_type()?),
            conversion: ReturnConversion::DirectEnum { repr },
        })
    }
}

impl ReturnValue {
    fn completion_success_statements(
        &self,
        call: Expression,
        completion: &AsyncCompletion,
        host: &KotlinHost,
        context: &RenderContext<Native>,
    ) -> Result<Vec<Statement>> {
        match completion.payload {
            None if matches!(&self.conversion, ReturnConversion::Void) => Ok(vec![
                Statement::expression(call),
                completion.success_statement(None),
            ]),
            None => Err(Error::BrokenBridgeContract {
                bridge: "jni",
                invariant: "async callback return payload is missing",
            }),
            Some(_) => {
                let result = Identifier::parse("__boltffi_result")?;
                let (setup, payload, cleanup) =
                    self.success_value(Expression::identifier(result.clone()), host, context)?;
                Ok(std::iter::once(Statement::value(result, call))
                    .chain(setup)
                    .chain(std::iter::once(completion.success_statement(Some(payload))))
                    .chain(cleanup)
                    .collect())
            }
        }
    }

    fn statements(
        &self,
        call: Expression,
        host: &KotlinHost,
        context: &RenderContext<Native>,
    ) -> Result<Vec<Statement>> {
        match &self.conversion {
            ReturnConversion::Void => Ok(vec![Statement::expression(call)]),
            ReturnConversion::Direct(DirectValueType::Primitive(primitive)) => {
                KotlinPrimitive::new(*primitive)
                    .native_argument(call)
                    .map(Statement::return_value)
                    .map(|statement| vec![statement])
            }
            ReturnConversion::DirectEnum { repr, .. } => KotlinPrimitive::new(*repr)
                .native_argument(Expression::property(call, Identifier::parse("value")?))
                .map(Statement::return_value)
                .map(|statement| vec![statement]),
            ReturnConversion::DirectRecord => Ok(vec![Statement::return_value(
                Record::encode_expression(call)?,
            )]),
            ReturnConversion::Encoded { codec, source_name } => {
                let result = source_name.generated("result")?;
                let bytes = source_name.generated("bytes")?;
                let write = WireBuffer::new(source_name)?.write_value(
                    codec,
                    Expression::identifier(result.clone()),
                    host,
                    context,
                )?;
                let (setup, expression, cleanup) = write.into_array_parts();
                Ok(std::iter::once(Statement::value(result, call))
                    .chain(setup)
                    .chain(std::iter::once(Statement::value(bytes.clone(), expression)))
                    .chain(cleanup)
                    .chain(std::iter::once(Statement::return_value(
                        Expression::identifier(bytes),
                    )))
                    .collect())
            }
            ReturnConversion::ScalarOption(primitive) => Ok(vec![Statement::return_value(
                ScalarOption::new(*primitive).argument(call)?,
            )]),
            ReturnConversion::DirectVector(vector) => Ok(vec![Statement::return_value(
                vector.byte_array_expression(call)?,
            )]),
            ReturnConversion::ClassHandle(handle) => handle
                .parameter_argument(call)
                .map(Statement::return_value)
                .map(|statement| vec![statement]),
            ReturnConversion::CallbackHandle(handle) => handle
                .parameter_argument(call)
                .map(Statement::return_value)
                .map(|statement| vec![statement]),
            ReturnConversion::Direct(_) => {
                Err(KotlinHost::unsupported("callback method direct return"))
            }
        }
    }

    fn success_value(
        &self,
        value: Expression,
        host: &KotlinHost,
        context: &RenderContext<Native>,
    ) -> Result<(Vec<Statement>, Expression, Vec<Statement>)> {
        match &self.conversion {
            ReturnConversion::Direct(DirectValueType::Primitive(primitive)) => Ok((
                Vec::new(),
                KotlinPrimitive::new(*primitive).native_argument(value)?,
                Vec::new(),
            )),
            ReturnConversion::DirectEnum { repr } => Ok((
                Vec::new(),
                KotlinPrimitive::new(*repr)
                    .native_argument(Expression::property(value, Identifier::parse("value")?))?,
                Vec::new(),
            )),
            ReturnConversion::DirectRecord => {
                Ok((Vec::new(), Record::encode_expression(value)?, Vec::new()))
            }
            ReturnConversion::Encoded { codec, source_name } => Ok(WireBuffer::new(source_name)?
                .write_value(codec, value, host, context)?
                .into_array_parts()),
            ReturnConversion::ScalarOption(primitive) => Ok((
                Vec::new(),
                ScalarOption::new(*primitive).argument(value)?,
                Vec::new(),
            )),
            ReturnConversion::DirectVector(vector) => {
                Ok((Vec::new(), vector.byte_array_expression(value)?, Vec::new()))
            }
            ReturnConversion::ClassHandle(handle) => {
                Ok((Vec::new(), handle.parameter_argument(value)?, Vec::new()))
            }
            ReturnConversion::CallbackHandle(handle) => {
                Ok((Vec::new(), handle.parameter_argument(value)?, Vec::new()))
            }
            ReturnConversion::Void | ReturnConversion::Direct(_) => Err(KotlinHost::unsupported(
                "fallible callback method success return",
            )),
        }
    }
}

impl FallibleReturn<'_> {
    fn catch_type(&self, host: &KotlinHost, context: &RenderContext<Native>) -> Result<TypeName> {
        match self.error_ty {
            TypeRef::Record(record) => Record::type_name_from_id(*record, context)
                .map(|name| self.generated_error_type(name, host)),
            TypeRef::Enum(enumeration) => Enumeration::type_name_from_id(*enumeration, context)
                .map(|name| self.generated_error_type(name, host)),
            TypeRef::String => Ok(TypeName::new("Throwable")),
            _ => Err(KotlinHost::unsupported("callback method error return")),
        }
    }

    fn error_payload(&self, value: Expression) -> Result<Expression> {
        match self.error_ty {
            TypeRef::Record(_) | TypeRef::Enum(_) => Ok(value),
            TypeRef::String => Ok(Expression::property(
                value.clone(),
                Identifier::parse("message")?,
            )
            .or_else(Expression::call(
                value,
                Identifier::parse("toString")?,
                ArgumentList::default(),
            ))),
            _ => Err(KotlinHost::unsupported("callback method error return")),
        }
    }

    fn generated_error_type(&self, name: TypeName, host: &KotlinHost) -> TypeName {
        match host.api_layout() {
            KotlinApiStyle::TopLevel => name,
            KotlinApiStyle::ModuleObject => TypeName::qualified(host.file(), name),
        }
    }

    fn error_expression(
        &self,
        value: Expression,
        host: &KotlinHost,
        context: &RenderContext<Native>,
    ) -> Result<Expression> {
        let bytes = self.source_name.generated("error_bytes")?;
        let write = WireBuffer::new(&self.source_name)?.write_value(
            self.error_codec,
            value,
            host,
            context,
        )?;
        let (setup, expression, cleanup) = write.into_array_parts();
        Ok(Expression::run(
            setup
                .into_iter()
                .chain(std::iter::once(Statement::value(bytes.clone(), expression)))
                .chain(cleanup)
                .collect(),
            Expression::identifier(bytes),
        ))
    }
}

impl HandleReturn {
    fn statements(
        &self,
        call: Expression,
        host: &KotlinHost,
        context: &RenderContext<Native>,
    ) -> Result<Vec<Statement>> {
        self.value_statements(call, host, context).map(|body| {
            if self.ty.is_some() {
                Statement::with_return_value(body)
            } else {
                body
            }
        })
    }

    fn value_statements(
        &self,
        call: Expression,
        host: &KotlinHost,
        context: &RenderContext<Native>,
    ) -> Result<Vec<Statement>> {
        match &self.conversion {
            HandleReturnConversion::Void => Ok(vec![Statement::expression(call)]),
            HandleReturnConversion::Direct(primitive) => Ok(vec![
                KotlinPrimitive::new(*primitive)
                    .public_return(call)
                    .map(Statement::expression)?,
            ]),
            HandleReturnConversion::DirectRecord(record) => {
                let result = Identifier::parse("__boltffi_result")?;
                let payload = call.or_else(Expression::throw_illegal_state(Literal::string(
                    "null buffer returned",
                )));
                Ok(vec![
                    Statement::value(result.clone(), payload),
                    Statement::expression(Record::decode_expression(
                        record.clone(),
                        Expression::identifier(result),
                    )?),
                ])
            }
            HandleReturnConversion::DirectEnum(ty) => {
                Ok(vec![Statement::expression(Expression::call(
                    ty.clone(),
                    Identifier::parse("fromValue")?,
                    [call].into_iter().collect::<ArgumentList>(),
                ))])
            }
            HandleReturnConversion::DirectVector(vector) => vector.value_statements(call),
            HandleReturnConversion::Encoded(codec) => {
                let result = Identifier::parse("__boltffi_result")?;
                let reader = Identifier::parse("__boltffi_reader")?;
                let payload = call.or_else(Expression::throw_illegal_state(Literal::string(
                    "null buffer returned",
                )));
                let value = codec
                    .render_with(&mut Reader::new(reader.clone(), host, context))?
                    .into_expression();
                Ok(vec![
                    Statement::value(result.clone(), payload),
                    Statement::value(
                        reader,
                        Expression::construct(
                            TypeName::new("WireReader"),
                            [Expression::identifier(result)]
                                .into_iter()
                                .collect::<ArgumentList>(),
                        ),
                    ),
                    Statement::expression(value),
                ])
            }
            HandleReturnConversion::ClassHandle(handle) => handle.value_statements(call),
            HandleReturnConversion::CallbackHandle(handle) => handle.value_statements(call),
            HandleReturnConversion::ScalarOption(primitive) => Ok(vec![Statement::expression(
                ScalarOption::new(*primitive).value(call)?,
            )]),
        }
    }
}
