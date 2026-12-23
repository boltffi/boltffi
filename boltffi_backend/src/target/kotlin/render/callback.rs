use askama::Template as AskamaTemplate;
use boltffi_binding::{
    CallbackDecl, CallbackId, Crossing, DirectValueType, Encoded, EnumId, HandlePresence,
    HandleTarget, MethodDecl, Native, Primitive, TypeRef, VTableSlot, WritePlan,
};

use crate::{
    bridge::jni::{
        CallbackCompletionPayloadValue, CallbackHandleMethod as JniCallbackHandleMethod,
        CallbackMethod as JniCallbackMethod, CallbackRegistration, JniBridgeContract,
    },
    core::{Emitted, Error, RenderContext, Result},
    target::kotlin::{
        KotlinApiStyle, KotlinHost,
        codec::{ScalarOption, WireBuffer},
        name_style::Name,
        primitive::KotlinPrimitive,
        render::{
            Documentation,
            class::ClassHandle,
            direct_vector::DirectVector,
            enumeration::Enumeration,
            function::{ExportedCall, ExportedCallRenderer, ReceiverCarrier},
            jvm_invocation,
            native::NativeCall,
            record::Record,
            signature::{Parameter, validate_reserved_members},
            type_name::KotlinType,
        },
        syntax::{ArgumentList, Expression, Identifier, Statement, TypeName},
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
    handle_methods: Vec<ExportedCall>,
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

pub struct ReturnRender<'context> {
    source_name: Name,
    host: &'context KotlinHost,
    context: &'context RenderContext<'context, Native>,
}

pub struct ReturnValue {
    public_ty: Option<TypeName>,
    jvm_ty: Option<TypeName>,
    conversion: ReturnConversion,
}

enum ReturnConversion {
    Void,
    Direct(DirectValueType),
    DirectRecord,
    DirectEnum { repr: Primitive },
    Encoded { codec: WritePlan, source_name: Name },
    ScalarOption(Primitive),
    DirectVector(DirectVector),
    ClassHandle(ClassHandle),
    CallbackHandle(CallbackHandle),
}

pub struct FallibleReturn<'error> {
    source_name: Name,
    error_ty: &'error TypeRef,
    error_codec: &'error WritePlan,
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
            .map(|(source, method)| Self::handle_method(source, method, host, bridge, context))
            .collect::<Result<Vec<_>>>()?;
        let handle_name = TypeName::new(format!("{name}Handle"));
        validate_reserved_members(
            &handle_name,
            &["close", "rawHandle", "requireOpen"],
            handle_methods
                .iter()
                .filter(|method| method.parameters().is_empty())
                .map(ExportedCall::name),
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

    fn handle_method(
        source: &MethodDecl<Native, VTableSlot>,
        method: &JniCallbackHandleMethod,
        host: &KotlinHost,
        bridge: &JniBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<ExportedCall> {
        let callable = source.callable();
        if callable.error().is_some() {
            return Err(KotlinHost::unsupported("callback method error return"));
        }
        if callable.is_async() {
            return Err(KotlinHost::unsupported("async callback method"));
        }
        if callable
            .params()
            .iter()
            .any(|parameter| matches!(parameter.crossing(), Crossing::Closure(_)))
        {
            return Err(KotlinHost::unsupported(
                "callback handle method closure parameter",
            ));
        }
        if source.target().as_str() != method.slot().as_str() {
            return Err(Error::BrokenBridgeContract {
                bridge: "jni",
                invariant: "callback declaration method does not match JNI handle method",
            });
        }
        let receiver = ReceiverCarrier::direct(Expression::call(
            Expression::this(),
            Identifier::parse("requireOpen")?,
            ArgumentList::default(),
        ));
        ExportedCallRenderer::new(host, bridge, context).callback_handle(
            Name::new(source.name()).function()?,
            method.method().as_str(),
            callable,
            receiver,
        )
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

    pub fn handle_methods(&self) -> &[ExportedCall] {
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
        source: &MethodDecl<Native, VTableSlot>,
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
        let asynchronous = callable.is_async();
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
        let fallible = FallibleReturn::from_error(source_name.clone(), callable.error());
        let return_value =
            ReturnRender::new(source_name, host, context).render(callable.returns())?;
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
    pub fn from_error(source_name: Name, error: Option<&'error Encoded<Native>>) -> Option<Self> {
        error.map(|error| Self {
            source_name,
            error_ty: error.ty(),
            error_codec: error.write(),
        })
    }

    pub fn guard(
        &self,
        call: Expression,
        host: &KotlinHost,
        context: &RenderContext<Native>,
    ) -> Result<Expression> {
        let error = self.source_name.generated("error")?;
        let payload = self.error_payload(Expression::identifier(error.clone()))?;
        self.throw_buffer(
            call,
            error,
            payload,
            self.catch_type(host, context)?,
            host,
            context,
        )
    }

    pub fn guard_declared(
        &self,
        call: Expression,
        host: &KotlinHost,
        context: &RenderContext<Native>,
    ) -> Result<Expression> {
        let error = self.source_name.generated("error")?;
        let payload = Expression::identifier(error.clone());
        self.throw_buffer(
            call,
            error,
            payload,
            KotlinType::type_ref(self.error_ty, host, context)?,
            host,
            context,
        )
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

impl<'context> ReturnRender<'context> {
    pub fn new(
        source_name: Name,
        host: &'context KotlinHost,
        context: &'context RenderContext<'context, Native>,
    ) -> Self {
        Self {
            source_name,
            host,
            context,
        }
    }

    pub fn render(&self, returns: Option<&Crossing<Native>>) -> Result<ReturnValue> {
        returns.map_or_else(
            || {
                Ok(ReturnValue {
                    public_ty: None,
                    jvm_ty: None,
                    conversion: ReturnConversion::Void,
                })
            },
            |crossing| self.crossing(crossing),
        )
    }

    fn crossing(&self, crossing: &Crossing<Native>) -> Result<ReturnValue> {
        match crossing {
            Crossing::Direct(ty) => self.direct(ty),
            Crossing::Encoded(encoded) => Ok(ReturnValue {
                public_ty: Some(KotlinType::type_ref(encoded.ty(), self.host, self.context)?),
                jvm_ty: Some(TypeName::byte_array(false)),
                conversion: ReturnConversion::Encoded {
                    codec: encoded.write().clone(),
                    source_name: self.source_name.clone(),
                },
            }),
            Crossing::Handle {
                target, presence, ..
            } => match target {
                HandleTarget::Class(class) => {
                    let handle = ClassHandle::new(*class, *presence, self.context)?;
                    Ok(ReturnValue {
                        public_ty: Some(handle.ty()?),
                        jvm_ty: Some(TypeName::long()),
                        conversion: ReturnConversion::ClassHandle(handle),
                    })
                }
                HandleTarget::Callback(callback) => {
                    let handle = CallbackHandle::new(*callback, *presence, self.context)?;
                    Ok(ReturnValue {
                        public_ty: Some(handle.ty()?),
                        jvm_ty: Some(TypeName::long()),
                        conversion: ReturnConversion::CallbackHandle(handle),
                    })
                }
                HandleTarget::Stream(_) => {
                    Err(KotlinHost::unsupported("callback method stream return"))
                }
            },
            Crossing::ScalarOption { primitive, .. } => {
                let option = ScalarOption::new(*primitive);
                Ok(ReturnValue {
                    public_ty: Some(option.ty()?),
                    jvm_ty: Some(option.carrier()?),
                    conversion: ReturnConversion::ScalarOption(*primitive),
                })
            }
            Crossing::DirectVec { element, .. } => {
                let vector = DirectVector::from_element(element, self.context)?;
                Ok(ReturnValue {
                    public_ty: Some(vector.ty().clone()),
                    jvm_ty: Some(TypeName::byte_array(false)),
                    conversion: ReturnConversion::DirectVector(vector),
                })
            }
            Crossing::Closure(_) => Err(KotlinHost::unsupported("callback method closure return")),
            Crossing::Custom { id, representation } => {
                let returned = self.crossing(representation)?;
                Ok(ReturnValue {
                    public_ty: Some(KotlinType::type_ref(
                        &TypeRef::Custom(*id),
                        self.host,
                        self.context,
                    )?),
                    ..returned
                })
            }
        }
    }

    fn direct(&self, ty: &DirectValueType) -> Result<ReturnValue> {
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
    pub fn public_ty(&self) -> Option<&TypeName> {
        self.public_ty.as_ref()
    }

    pub fn jvm_ty(&self) -> Option<&TypeName> {
        self.jvm_ty.as_ref()
    }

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

    pub fn statements(
        &self,
        call: Expression,
        host: &KotlinHost,
        context: &RenderContext<Native>,
    ) -> Result<Vec<Statement>> {
        match &self.conversion {
            ReturnConversion::Void => Ok(vec![Statement::expression(call)]),
            ReturnConversion::Direct(DirectValueType::Record(_) | DirectValueType::Enum(_)) => {
                Err(KotlinHost::unsupported("callback method direct return"))
            }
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
            _ => {
                let (setup, payload, cleanup) = self.success_value(call, host, context)?;
                Ok(setup
                    .into_iter()
                    .chain(std::iter::once(Statement::return_value(payload)))
                    .chain(cleanup)
                    .collect())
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
    fn throw_buffer(
        &self,
        call: Expression,
        error: Identifier,
        payload: Expression,
        catch_type: TypeName,
        host: &KotlinHost,
        context: &RenderContext<Native>,
    ) -> Result<Expression> {
        let bytes = self.error_expression(payload, host, context)?;
        Ok(call.try_catch(
            error,
            catch_type,
            Expression::throwing(Expression::construct(
                TypeName::new("BoltFfiErrorBufferException"),
                [bytes].into_iter().collect::<ArgumentList>(),
            )),
        ))
    }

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
