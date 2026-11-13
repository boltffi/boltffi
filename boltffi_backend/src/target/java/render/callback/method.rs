use super::*;
use crate::core::Error;

use super::completion::Completion;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Method {
    name: Identifier,
    jvm_name: Identifier,
    public_parameters: Vec<Parameter<ValueType>>,
    jvm_parameters: Vec<Parameter<ValueType>>,
    public_return: ReturnType,
    jvm_return: ReturnType,
    setup: Vec<Statement>,
    body: Vec<Statement>,
    asynchronous: Option<AsyncBody>,
    doc: Option<Javadoc>,
    wire_runtime: bool,
    direct_vector_runtime: bool,
    transfers_classes: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AsyncBody {
    call: Expression,
    success: Vec<Statement>,
    error_type: Option<TypeName>,
    error: Vec<Statement>,
    completion: Completion,
}

struct InvocationParameter {
    public: Parameter<ValueType>,
    jvm: Parameter<ValueType>,
    setup: Vec<Statement>,
    argument: Expression,
    wire_runtime: bool,
    direct_vector_runtime: bool,
}

struct InvocationParameterRender<'context> {
    source: Name,
    name: Identifier,
    version: JavaVersion,
    context: &'context RenderContext<'context, Native>,
}

enum InvocationReturnConversion {
    Void,
    Direct,
    DirectRecord,
    DirectEnum,
    DirectVector(DirectVector),
    Encoded {
        source: Name,
        ty: TypeName,
        codec: WritePlan,
    },
    ScalarOption(ScalarOption),
    ClassHandle(ClassHandle),
    CallbackHandle(CallbackHandle),
}

struct InvocationReturn {
    public: ReturnType,
    jvm: ReturnType,
    conversion: InvocationReturnConversion,
    wire_runtime: bool,
    direct_vector_runtime: bool,
}

struct InvocationReturnRender<'context> {
    source: Name,
    version: JavaVersion,
    context: &'context RenderContext<'context, Native>,
}

struct FallibleReturn {
    source: Name,
    error_ty: TypeRef,
    error_codec: WritePlan,
}

struct MethodPlan {
    transfers_classes: bool,
    source: Name,
    name: Identifier,
    jvm_name: Identifier,
    doc: Option<Javadoc>,
    completion: Option<Completion>,
}

impl Method {
    pub fn from_declaration(
        source: &ImportedMethodDecl<Native, VTableSlot>,
        method: &JniCallbackMethod,
        bridge: &JniBridgeContract,
        version: JavaVersion,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        if source.target().as_str() != method.method().as_str() {
            return Err(JavaHost::broken_bridge_contract(
                "callback method matches the JNI registration",
            ));
        }
        let completion = match source.callable().execution() {
            ExecutionDecl::Synchronous(_) => None,
            ExecutionDecl::Asynchronous(native::AsyncProtocol::CallbackCompletion) => {
                Some(Completion::from_method(method, bridge, version)?)
            }
            ExecutionDecl::Asynchronous(_) => {
                return Err(JavaHost::unsupported("asynchronous callback protocol"));
            }
        };
        Self::build(
            source.callable(),
            MethodPlan {
                transfers_classes: method.transfers_classes(),
                source: Name::new(source.name()),
                name: Name::new(source.name()).function(version)?,
                jvm_name: Identifier::parse_for(method.method().as_str(), version)?,
                doc: source.meta().doc().map(Javadoc::new),
                completion,
            },
            version,
            context,
        )
    }

    pub fn from_closure(
        closure: &IrClosureParameter<Native, IntoRust>,
        registration: &ClosureRegistration,
        version: JavaVersion,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        if closure.signature() != registration.signature() {
            return Err(JavaHost::broken_bridge_contract(
                "closure signature matches the JNI registration",
            ));
        }
        if !matches!(closure.invoke().execution(), ExecutionDecl::Synchronous(_)) {
            return Err(JavaHost::unsupported("asynchronous closure invocation"));
        }
        Self::build(
            closure.invoke(),
            MethodPlan {
                transfers_classes: false,
                source: Name::new(&CanonicalName::single("closure")),
                name: Identifier::known("invoke"),
                jvm_name: Identifier::known("call"),
                doc: None,
                completion: None,
            },
            version,
            context,
        )
    }

    fn build(
        callable: &CallableDecl<Native, ForeignBody>,
        plan: MethodPlan,
        version: JavaVersion,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let MethodPlan {
            transfers_classes,
            source,
            name,
            jvm_name,
            doc,
            completion,
        } = plan;
        let fallible = FallibleReturn::from_channel(source.clone(), callable.error().channel())?;
        let mut parameters = callable
            .params()
            .iter()
            .map(|parameter| InvocationParameter::from_declaration(parameter, version, context))
            .collect::<Result<Vec<_>>>()?;
        if transfers_classes {
            parameters
                .iter_mut()
                .enumerate()
                .try_for_each(|(index, parameter)| {
                    let local =
                        Identifier::parse_for(format!("__boltffiArgument{index}"), version)?;
                    parameter.setup.push(Statement::value(
                        parameter.public.ty().type_name(),
                        local.clone(),
                        parameter.argument.clone(),
                    ));
                    parameter.argument = Expression::identifier(local);
                    Ok::<_, Error>(())
                })?;
        }
        let returned = callable
            .returns()
            .plan()
            .render_with(&mut InvocationReturnRender {
                source,
                version,
                context,
            })?;
        let implementation = Expression::identifier(Identifier::known("implementation"));
        let call = implementation.call(
            name.clone(),
            parameters
                .iter()
                .map(|parameter| parameter.argument.clone())
                .collect(),
        );
        let jvm_parameters = parameters
            .iter()
            .map(|parameter| parameter.jvm.clone())
            .chain(
                completion
                    .as_ref()
                    .map(Completion::parameters)
                    .into_iter()
                    .flatten(),
            )
            .collect();
        let asynchronous = completion
            .as_ref()
            .map(|completion| {
                AsyncBody::new(
                    call.clone(),
                    &returned,
                    fallible.as_ref(),
                    completion,
                    version,
                    context,
                )
            })
            .transpose()?;
        Ok(Self {
            name,
            transfers_classes,
            jvm_name,
            public_parameters: parameters
                .iter()
                .map(|parameter| parameter.public.clone())
                .collect(),
            jvm_parameters,
            public_return: match completion.as_ref() {
                Some(_) => returned.public.future(version),
                None => returned.public.clone(),
            },
            jvm_return: match &completion {
                Some(_) => ReturnType::Void,
                None => returned.jvm.clone(),
            },
            setup: parameters
                .iter()
                .flat_map(|parameter| parameter.setup.iter().cloned())
                .collect(),
            body: match (&completion, &fallible) {
                (Some(_), _) => Vec::new(),
                (None, Some(fallible)) => {
                    returned.fallible_statements(call, fallible, version, context)?
                }
                (None, None) => returned.statements(call, version, context)?,
            },
            asynchronous,
            doc,
            wire_runtime: returned.wire_runtime
                || parameters.iter().any(|parameter| parameter.wire_runtime),
            direct_vector_runtime: returned.direct_vector_runtime
                || parameters
                    .iter()
                    .any(|parameter| parameter.direct_vector_runtime),
        })
    }

    pub fn name(&self) -> &Identifier {
        &self.name
    }

    pub fn transfers_classes(&self) -> bool {
        self.transfers_classes
    }

    pub fn jvm_name(&self) -> &Identifier {
        &self.jvm_name
    }

    pub fn public_parameters(&self) -> &[Parameter<ValueType>] {
        &self.public_parameters
    }

    pub fn jvm_parameters(&self) -> &[Parameter<ValueType>] {
        &self.jvm_parameters
    }

    pub fn public_return(&self) -> &ReturnType {
        &self.public_return
    }

    pub fn jvm_return(&self) -> &ReturnType {
        &self.jvm_return
    }

    pub fn setup(&self) -> &[Statement] {
        &self.setup
    }

    pub fn body(&self) -> &[Statement] {
        &self.body
    }

    pub fn asynchronous(&self) -> Option<&AsyncBody> {
        self.asynchronous.as_ref()
    }

    pub fn is_asynchronous(&self) -> bool {
        self.asynchronous.is_some()
    }

    pub fn doc(&self) -> Option<&Javadoc> {
        self.doc.as_ref()
    }

    pub fn requires_wire_runtime(&self) -> bool {
        self.wire_runtime
    }

    pub fn requires_direct_vector_runtime(&self) -> bool {
        self.direct_vector_runtime
    }
}

impl AsyncBody {
    pub fn call(&self) -> &Expression {
        &self.call
    }

    pub fn success(&self) -> &[Statement] {
        &self.success
    }

    pub fn error_type(&self) -> Option<&TypeName> {
        self.error_type.as_ref()
    }

    pub fn error(&self) -> &[Statement] {
        &self.error
    }

    pub fn failure(&self, exception: &'static str) -> Statement {
        self.completion
            .failure(Expression::identifier(Identifier::known(exception)))
    }

    fn new(
        call: Expression,
        returned: &InvocationReturn,
        fallible: Option<&FallibleReturn>,
        completion: &Completion,
        version: JavaVersion,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let result = Expression::identifier(Identifier::known("__boltffi_result"));
        let error = Expression::identifier(Identifier::known("__boltffi_error"));
        Ok(Self {
            call,
            success: returned.completion_statements(result, completion, version, context)?,
            error_type: fallible
                .map(|fallible| fallible.catch_type(version, context))
                .transpose()?,
            error: fallible
                .map(|fallible| {
                    fallible.raise(
                        error,
                        |exception| completion.failure(exception),
                        version,
                        context,
                    )
                })
                .transpose()?
                .unwrap_or_default(),
            completion: completion.clone(),
        })
    }
}

impl InvocationParameter {
    fn from_declaration(
        parameter: &ParamDecl<Native, OutOfRust>,
        version: JavaVersion,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let source = Name::new(parameter.name());
        let name = source.parameter(version)?;
        let plan = parameter
            .payload()
            .as_value()
            .ok_or(JavaHost::unsupported("callback closure parameter"))?;
        plan.render_with(&mut InvocationParameterRender {
            source,
            name,
            version,
            context,
        })
    }
}

impl<'plan> ParamPlanRender<'plan, Native, OutOfRust> for InvocationParameterRender<'_> {
    type Output = Result<InvocationParameter>;

    fn direct(
        &mut self,
        ty: &'plan DirectValueType,
        _: <OutOfRust as Direction>::Receive,
    ) -> Self::Output {
        let value = Expression::identifier(self.name.clone());
        match ty {
            DirectValueType::Primitive(primitive) => {
                let primitive = Primitive::try_from(*primitive)?;
                let parameter = Parameter::new(self.name.clone(), ValueType::Primitive(primitive));
                Ok(InvocationParameter {
                    public: parameter.clone(),
                    jvm: parameter,
                    setup: Vec::new(),
                    argument: value,
                    wire_runtime: false,
                    direct_vector_runtime: false,
                })
            }
            DirectValueType::Record(record) => {
                let record = Record::type_name_for(*record, self.context, self.version)?;
                Ok(InvocationParameter {
                    public: Parameter::new(
                        self.name.clone(),
                        ValueType::Reference(TypeName::named(record.clone())),
                    ),
                    jvm: Parameter::new(
                        self.name.clone(),
                        ValueType::Reference(Self::byte_array()),
                    ),
                    setup: Vec::new(),
                    argument: Expression::static_call(
                        TypeName::named(record),
                        Identifier::known("fromByteArray"),
                        [value].into_iter().collect(),
                    ),
                    wire_runtime: false,
                    direct_vector_runtime: false,
                })
            }
            DirectValueType::Enum(enumeration) => {
                let id = *enumeration;
                let enumeration = Enumeration::type_name_for(id, self.context, self.version)?;
                let carrier = Enumeration::c_style_primitive(id, self.context)?;
                Ok(InvocationParameter {
                    public: Parameter::new(
                        self.name.clone(),
                        ValueType::Reference(TypeName::named(enumeration.clone())),
                    ),
                    jvm: Parameter::new(self.name.clone(), ValueType::Primitive(carrier)),
                    setup: Vec::new(),
                    argument: Expression::static_call(
                        TypeName::named(enumeration),
                        Identifier::known("fromValue"),
                        [value].into_iter().collect(),
                    ),
                    wire_runtime: false,
                    direct_vector_runtime: false,
                })
            }
        }
    }

    fn encoded(
        &mut self,
        ty: &'plan TypeRef,
        codec: &'plan <OutOfRust as Direction>::Codec,
        _: native::BufferShape,
        _: <OutOfRust as Direction>::Receive,
    ) -> Self::Output {
        let reader = self.source.generated("reader", self.version)?;
        let decoded = self.source.generated("value", self.version)?;
        let value = codec
            .render_with(&mut Reader::new(reader.clone(), self.version, self.context))?
            .into_expression();
        Ok(InvocationParameter {
            public: Parameter::new(
                self.name.clone(),
                ValueType::Reference(JavaType::type_ref(ty, self.version, self.context)?),
            ),
            jvm: Parameter::new(self.name.clone(), ValueType::Reference(Self::byte_array())),
            setup: vec![
                Statement::value(
                    TypeName::named(TypeIdentifier::known("WireReader", self.version)),
                    reader,
                    Expression::construct(
                        TypeName::named(TypeIdentifier::known("WireReader", self.version)),
                        [Expression::identifier(self.name.clone())]
                            .into_iter()
                            .collect(),
                    ),
                ),
                Statement::value(
                    JavaType::type_ref(ty, self.version, self.context)?,
                    decoded.clone(),
                    value,
                ),
            ],
            argument: Expression::identifier(decoded),
            wire_runtime: true,
            direct_vector_runtime: false,
        })
    }

    fn handle(
        &mut self,
        target: &'plan HandleTarget,
        carrier: native::HandleCarrier,
        presence: HandlePresence,
        _: <OutOfRust as Direction>::Receive,
    ) -> Self::Output {
        let value = Expression::identifier(self.name.clone());
        match target {
            HandleTarget::Class(class) => {
                let handle =
                    ClassHandle::new(*class, carrier, presence, self.version, self.context, None)?;
                let raw = self.source.generated("handle", self.version)?;
                Ok(InvocationParameter {
                    public: Parameter::new(
                        self.name.clone(),
                        ValueType::Reference(handle.ty().clone()),
                    ),
                    jvm: Parameter::new(raw.clone(), ValueType::Primitive(handle.carrier())),
                    setup: Vec::new(),
                    argument: handle.value_expression(Expression::identifier(raw))?,
                    wire_runtime: false,
                    direct_vector_runtime: false,
                })
            }
            HandleTarget::Callback(callback) => {
                let handle = CallbackHandle::new(
                    *callback,
                    carrier,
                    presence,
                    self.version,
                    self.context,
                    None,
                )?;
                Ok(InvocationParameter {
                    public: Parameter::new(
                        self.name.clone(),
                        ValueType::Reference(handle.ty().clone()),
                    ),
                    jvm: Parameter::new(self.name.clone(), ValueType::Primitive(handle.carrier())),
                    setup: Vec::new(),
                    argument: handle.value_expression(value)?,
                    wire_runtime: false,
                    direct_vector_runtime: false,
                })
            }
            _ => Err(JavaHost::unsupported("callback handle parameter")),
        }
    }

    fn scalar_option(&mut self, primitive: BindingPrimitive) -> Self::Output {
        let option = ScalarOption::new(Primitive::try_from(primitive)?, self.version);
        Ok(InvocationParameter {
            public: Parameter::new(self.name.clone(), ValueType::Reference(option.ty())),
            jvm: Parameter::new(self.name.clone(), ValueType::Reference(option.carrier())),
            setup: Vec::new(),
            argument: option.value(self.name.clone()),
            wire_runtime: false,
            direct_vector_runtime: false,
        })
    }

    fn direct_vector(
        &mut self,
        element: &'plan boltffi_binding::DirectVectorElementType,
        _: native::BufferShape,
        _: (),
    ) -> Self::Output {
        let vector = DirectVector::from_element(element, self.version, self.context)?;
        Ok(InvocationParameter {
            public: Parameter::new(self.name.clone(), ValueType::Reference(vector.ty().clone())),
            jvm: Parameter::new(
                self.name.clone(),
                ValueType::Reference(vector.parameter_jvm_type()),
            ),
            setup: Vec::new(),
            argument: vector.decoded_argument(Expression::identifier(self.name.clone())),
            wire_runtime: false,
            direct_vector_runtime: true,
        })
    }

    fn custom(
        &mut self,
        _: CustomTypeId,
        representation: &'plan ParamPlan<Native, OutOfRust>,
    ) -> Self::Output {
        representation.render_with(self)
    }
}

impl InvocationParameterRender<'_> {
    fn byte_array() -> TypeName {
        TypeName::array(TypeName::primitive(Primitive::Byte))
    }
}

impl<'plan> ReturnPlanRender<'plan, Native, boltffi_binding::IntoRust>
    for InvocationReturnRender<'_>
{
    type Output = Result<InvocationReturn>;

    fn void(&mut self) -> Self::Output {
        Ok(InvocationReturn {
            public: ReturnType::Void,
            jvm: ReturnType::Void,
            conversion: InvocationReturnConversion::Void,
            wire_runtime: false,
            direct_vector_runtime: false,
        })
    }

    fn direct(&mut self, ty: &'plan DirectValueType) -> Self::Output {
        match ty {
            DirectValueType::Primitive(primitive) => {
                let value =
                    ReturnType::Value(ValueType::Primitive(Primitive::try_from(*primitive)?));
                Ok(InvocationReturn {
                    public: value.clone(),
                    jvm: value,
                    conversion: InvocationReturnConversion::Direct,
                    wire_runtime: false,
                    direct_vector_runtime: false,
                })
            }
            DirectValueType::Record(record) => {
                let record = Record::type_name_for(*record, self.context, self.version)?;
                Ok(InvocationReturn {
                    public: ReturnType::Value(ValueType::Reference(TypeName::named(record))),
                    jvm: ReturnType::Value(ValueType::Reference(
                        InvocationParameterRender::byte_array(),
                    )),
                    conversion: InvocationReturnConversion::DirectRecord,
                    wire_runtime: false,
                    direct_vector_runtime: false,
                })
            }
            DirectValueType::Enum(enumeration) => {
                let name = Enumeration::type_name_for(*enumeration, self.context, self.version)?;
                let carrier = Enumeration::c_style_primitive(*enumeration, self.context)?;
                Ok(InvocationReturn {
                    public: ReturnType::Value(ValueType::Reference(TypeName::named(name))),
                    jvm: ReturnType::Value(ValueType::Primitive(carrier)),
                    conversion: InvocationReturnConversion::DirectEnum,
                    wire_runtime: false,
                    direct_vector_runtime: false,
                })
            }
        }
    }

    fn encoded(
        &mut self,
        ty: &'plan TypeRef,
        codec: &'plan <IntoRust as Direction>::Codec,
        _: native::BufferShape,
    ) -> Self::Output {
        let ty = JavaType::type_ref(ty, self.version, self.context)?;
        Ok(InvocationReturn {
            public: ReturnType::Value(ValueType::Reference(ty.clone())),
            jvm: ReturnType::Value(ValueType::Reference(InvocationParameterRender::byte_array())),
            conversion: InvocationReturnConversion::Encoded {
                source: self.source.clone(),
                ty,
                codec: codec.clone(),
            },
            wire_runtime: true,
            direct_vector_runtime: false,
        })
    }

    fn handle(
        &mut self,
        target: &'plan HandleTarget,
        carrier: native::HandleCarrier,
        presence: HandlePresence,
    ) -> Self::Output {
        match target {
            HandleTarget::Class(class) => {
                let handle =
                    ClassHandle::new(*class, carrier, presence, self.version, self.context, None)?;
                Ok(InvocationReturn {
                    public: ReturnType::Value(ValueType::Reference(handle.ty().clone())),
                    jvm: ReturnType::Value(ValueType::Primitive(handle.carrier())),
                    conversion: InvocationReturnConversion::ClassHandle(handle),
                    wire_runtime: false,
                    direct_vector_runtime: false,
                })
            }
            HandleTarget::Callback(callback) => {
                let handle = CallbackHandle::new(
                    *callback,
                    carrier,
                    presence,
                    self.version,
                    self.context,
                    None,
                )?;
                Ok(InvocationReturn {
                    public: ReturnType::Value(ValueType::Reference(handle.ty().clone())),
                    jvm: ReturnType::Value(ValueType::Primitive(handle.carrier())),
                    conversion: InvocationReturnConversion::CallbackHandle(handle),
                    wire_runtime: false,
                    direct_vector_runtime: false,
                })
            }
            _ => Err(JavaHost::unsupported("callback handle return")),
        }
    }

    fn scalar_option(&mut self, primitive: BindingPrimitive) -> Self::Output {
        let option = ScalarOption::new(Primitive::try_from(primitive)?, self.version);
        Ok(InvocationReturn {
            public: ReturnType::Value(ValueType::Reference(option.ty())),
            jvm: ReturnType::Value(ValueType::Reference(option.carrier())),
            conversion: InvocationReturnConversion::ScalarOption(option),
            wire_runtime: false,
            direct_vector_runtime: false,
        })
    }

    fn direct_vector(
        &mut self,
        element: &'plan boltffi_binding::DirectVectorElementType,
    ) -> Self::Output {
        let vector = DirectVector::from_element(element, self.version, self.context)?;
        Ok(InvocationReturn {
            public: ReturnType::Value(ValueType::Reference(vector.ty().clone())),
            jvm: ReturnType::Value(ValueType::Reference(InvocationParameterRender::byte_array())),
            conversion: InvocationReturnConversion::DirectVector(vector),
            wire_runtime: false,
            direct_vector_runtime: true,
        })
    }

    fn closure(
        &mut self,
        _: &'plan boltffi_binding::ClosureReturn<Native, boltffi_binding::IntoRust>,
    ) -> Self::Output {
        Err(JavaHost::unsupported("callback closure return"))
    }

    fn custom(
        &mut self,
        _: CustomTypeId,
        representation: &'plan ReturnPlan<Native, IntoRust>,
    ) -> Self::Output {
        representation.render_with(self)
    }
}

impl InvocationReturn {
    fn completion_statements(
        &self,
        value: Expression,
        completion: &Completion,
        version: JavaVersion,
        context: &RenderContext<Native>,
    ) -> Result<Vec<Statement>> {
        let statements = match (&self.conversion, completion.payload()) {
            (InvocationReturnConversion::Void, None) => vec![completion.success(None)],
            (
                InvocationReturnConversion::Direct,
                Some(CallbackCompletionPayloadValue::Scalar(_)),
            ) => vec![completion.success(Some(value))],
            (
                InvocationReturnConversion::DirectRecord,
                Some(CallbackCompletionPayloadValue::Record),
            ) => vec![completion.success(Some(
                value.call(Identifier::known("toByteArray"), ArgumentList::default()),
            ))],
            (
                InvocationReturnConversion::DirectEnum,
                Some(CallbackCompletionPayloadValue::Scalar(_)),
            ) => vec![completion.success(Some(
                value.call(Identifier::known("nativeValue"), ArgumentList::default()),
            ))],
            (
                InvocationReturnConversion::DirectVector(vector),
                Some(CallbackCompletionPayloadValue::Bytes),
            ) => vec![completion.success(Some(vector.callback_return_expression(value)))],
            (
                InvocationReturnConversion::ClassHandle(handle),
                Some(CallbackCompletionPayloadValue::Scalar(_)),
            ) => vec![completion.success(Some(handle.native_argument(value)?))],
            (
                InvocationReturnConversion::CallbackHandle(handle),
                Some(CallbackCompletionPayloadValue::CallbackHandle),
            ) => vec![completion.success(Some(handle.native_argument(value)?))],
            (
                InvocationReturnConversion::Encoded { source, codec, .. },
                Some(CallbackCompletionPayloadValue::Bytes),
            ) => Self::completion_bytes(
                WireBuffer::new(source, version)?.write(codec, value, context)?,
                completion,
            ),
            (
                InvocationReturnConversion::ScalarOption(option),
                Some(CallbackCompletionPayloadValue::Option(_)),
            ) => {
                let optional = Identifier::known("__boltffi_optional");
                vec![
                    Statement::value(option.ty(), optional.clone(), value),
                    completion.success(Some(option.argument(optional))),
                ]
            }
            _ => {
                return Err(JavaHost::broken_bridge_contract(
                    "async callback return matches its completion payload",
                ));
            }
        };
        Ok(statements)
    }

    fn completion_bytes(
        write: crate::target::java::codec::EncodedWrite,
        completion: &Completion,
    ) -> Vec<Statement> {
        let (acquire, prepare, bytes, cleanup) = write.into_bytes_parts();
        acquire
            .into_iter()
            .chain(std::iter::once(Statement::try_finally(
                prepare
                    .into_iter()
                    .chain(std::iter::once(completion.success(Some(bytes))))
                    .collect(),
                cleanup,
            )))
            .collect()
    }

    fn fallible_statements(
        &self,
        call: Expression,
        fallible: &FallibleReturn,
        version: JavaVersion,
        context: &RenderContext<Native>,
    ) -> Result<Vec<Statement>> {
        let error = Identifier::known("__boltffi_error");
        let raise = fallible.raise(
            Expression::identifier(error.clone()),
            Statement::throw_value,
            version,
            context,
        )?;
        Ok(vec![Statement::try_catch(
            self.statements(call, version, context)?,
            fallible.catch_type(version, context)?,
            error,
            raise,
        )])
    }

    fn statements(
        &self,
        call: Expression,
        version: JavaVersion,
        context: &RenderContext<Native>,
    ) -> Result<Vec<Statement>> {
        match &self.conversion {
            InvocationReturnConversion::Void => Ok(vec![Statement::expression(call)]),
            InvocationReturnConversion::Direct => Ok(vec![Statement::return_value(call)]),
            InvocationReturnConversion::DirectRecord => Ok(vec![Statement::return_value(
                call.call(Identifier::known("toByteArray"), ArgumentList::default()),
            )]),
            InvocationReturnConversion::DirectEnum => Ok(vec![Statement::return_value(
                call.call(Identifier::known("nativeValue"), ArgumentList::default()),
            )]),
            InvocationReturnConversion::DirectVector(vector) => Ok(vec![Statement::return_value(
                vector.callback_return_expression(call),
            )]),
            InvocationReturnConversion::Encoded { source, ty, codec } => {
                self.encoded_statements(source, ty.clone(), codec, call, version, context)
            }
            InvocationReturnConversion::ScalarOption(option) => {
                let result = Identifier::known("__boltffi_result");
                Ok(vec![
                    Statement::value(option.ty(), result.clone(), call),
                    Statement::return_value(option.argument(result)),
                ])
            }
            InvocationReturnConversion::ClassHandle(handle) => handle
                .native_argument(call)
                .map(Statement::return_value)
                .map(|statement| vec![statement]),
            InvocationReturnConversion::CallbackHandle(handle) => handle
                .native_argument(call)
                .map(Statement::return_value)
                .map(|statement| vec![statement]),
        }
    }

    fn encoded_statements(
        &self,
        source: &Name,
        ty: TypeName,
        codec: &WritePlan,
        call: Expression,
        version: JavaVersion,
        context: &RenderContext<Native>,
    ) -> Result<Vec<Statement>> {
        let result = Identifier::known("__boltffi_result");
        let write = WireBuffer::new(source, version)?.write(
            codec,
            Expression::identifier(result.clone()),
            context,
        )?;
        Ok(std::iter::once(Statement::value(ty, result, call))
            .chain(Self::bytes_return(write))
            .collect())
    }

    fn bytes_return(write: crate::target::java::codec::EncodedWrite) -> Vec<Statement> {
        let (acquire, prepare, bytes, cleanup) = write.into_bytes_parts();
        acquire
            .into_iter()
            .chain(std::iter::once(Statement::try_finally(
                prepare
                    .into_iter()
                    .chain(std::iter::once(Statement::return_value(bytes)))
                    .collect(),
                cleanup,
            )))
            .collect()
    }
}

impl FallibleReturn {
    fn from_channel(
        source: Name,
        channel: ErrorChannel<'_, Native, IntoRust>,
    ) -> Result<Option<Self>> {
        match channel {
            ErrorChannel::None => Ok(None),
            ErrorChannel::Encoded { ty, codec, .. } => Ok(Some(Self {
                source,
                error_ty: ty.clone(),
                error_codec: codec.clone(),
            })),
        }
    }

    fn catch_type(
        &self,
        version: JavaVersion,
        context: &RenderContext<Native>,
    ) -> Result<TypeName> {
        match &self.error_ty {
            TypeRef::String => Ok(TypeName::named(TypeIdentifier::known(
                "RuntimeException",
                version,
            ))),
            TypeRef::Record(record) => {
                Record::type_name_for(*record, context, version).map(TypeName::named)
            }
            TypeRef::Enum(enumeration) => {
                let name =
                    TypeName::named(Enumeration::type_name_for(*enumeration, context, version)?);
                match context
                    .enumeration(*enumeration)
                    .ok_or(JavaHost::broken_bridge_contract(
                        "callback enum error was not found in render context",
                    ))? {
                    boltffi_binding::EnumDecl::CStyle(_) => Ok(TypeName::nested(
                        name,
                        TypeIdentifier::known("Exception", version),
                    )),
                    boltffi_binding::EnumDecl::Data(enumeration)
                        if enumeration.variants().iter().all(|variant| {
                            matches!(variant.payload(), DataVariantPayload::Unit)
                        }) =>
                    {
                        Ok(TypeName::nested(
                            name,
                            TypeIdentifier::known("Exception", version),
                        ))
                    }
                    boltffi_binding::EnumDecl::Data(_) => Ok(name),
                }
            }
            _ => Err(JavaHost::unsupported("callback error type")),
        }
    }

    fn raise(
        &self,
        error: Expression,
        raise: impl FnOnce(Expression) -> Statement,
        version: JavaVersion,
        context: &RenderContext<Native>,
    ) -> Result<Vec<Statement>> {
        let write = WireBuffer::new(&self.source, version)?.write(
            &self.error_codec,
            self.payload(error, context)?,
            context,
        )?;
        let (acquire, prepare, bytes, cleanup) = write.into_bytes_parts();
        let exception = Expression::construct(
            TypeName::named(TypeIdentifier::known(
                "BoltFfiErrorBufferException",
                version,
            )),
            [bytes].into_iter().collect(),
        );
        Ok(acquire
            .into_iter()
            .chain(std::iter::once(Statement::try_finally(
                prepare
                    .into_iter()
                    .chain(std::iter::once(raise(exception)))
                    .collect(),
                cleanup,
            )))
            .collect())
    }

    fn payload(&self, error: Expression, context: &RenderContext<Native>) -> Result<Expression> {
        Ok(match &self.error_ty {
            TypeRef::String => error.call(Identifier::known("getMessage"), ArgumentList::default()),
            TypeRef::Record(_) => error,
            TypeRef::Enum(enumeration) => {
                match context
                    .enumeration(*enumeration)
                    .ok_or(JavaHost::broken_bridge_contract(
                        "callback enum error was not found in render context",
                    ))? {
                    boltffi_binding::EnumDecl::CStyle(_) => {
                        error.call(Identifier::known("getError"), ArgumentList::default())
                    }
                    boltffi_binding::EnumDecl::Data(enumeration)
                        if enumeration.variants().iter().all(|variant| {
                            matches!(variant.payload(), DataVariantPayload::Unit)
                        }) =>
                    {
                        error.call(Identifier::known("getError"), ArgumentList::default())
                    }
                    boltffi_binding::EnumDecl::Data(_) => error,
                }
            }
            _ => return Err(JavaHost::unsupported("callback error type")),
        })
    }
}
