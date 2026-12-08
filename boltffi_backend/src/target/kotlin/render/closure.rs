use std::collections::{BTreeMap, btree_map::Entry};

use askama::Template as AskamaTemplate;
use boltffi_binding::{
    BuiltinType, CallableDecl, CallbackId, ClassId, ClosureParameter,
    ClosureReturn as IrClosureReturn, CustomTypeId, DirectValueType, DirectVectorElementType,
    Direction, EnumId, ErrorChannel, ExportedCallable, ForeignBody, HandlePresence, HandleTarget,
    IncomingParam, IntoRust, Native, OutOfRust, ParamDecl, ParamPlan, ParamPlanRender, Primitive,
    RecordId, ReturnPlan as BindingReturnPlan, ReturnPlanRender, Surface, TypeRef, TypeRefRender,
    WritePlan,
};

use crate::{
    bridge::jni::{ClosureRegistration, JniBridgeContract},
    core::{Error, RenderContext, RenderedDeclaration, Result},
    target::kotlin::{
        KotlinApiStyle, KotlinHost,
        codec::{ScalarOption, WireBuffer},
        name_style::Name,
        primitive::KotlinPrimitive,
        render::{
            callback::CallbackHandle, class::ClassHandle, direct_vector::DirectVector,
            enumeration::Enumeration, jvm_invocation, record::Record, signature::Parameter,
            type_name::KotlinType,
        },
        syntax::{ArgumentList, Expression, Identifier, Statement, TypeName},
    },
};

use crate::bridge::jni::JNI_BRIDGE;

#[derive(AskamaTemplate)]
#[template(path = "target/kotlin/closure.kt", escape = "none")]
struct ClosureTemplate {
    closure: Closure,
}

pub struct Closure {
    name: TypeName,
    interface_name: TypeName,
    interface_parameters: Vec<Parameter>,
    interface_return: Option<TypeName>,
    parameters: Vec<Parameter>,
    returns: Option<TypeName>,
    setup: Vec<Statement>,
    call: Vec<Statement>,
}

struct ClosureReturnValue {
    public_ty: Option<TypeName>,
    jvm_ty: Option<TypeName>,
    conversion: ReturnConversion,
}

enum ReturnConversion {
    Void,
    DirectPrimitive(Primitive),
    DirectRecord,
    DirectEnum {
        repr: Primitive,
    },
    ClassHandle(ClassHandle),
    CallbackHandle(CallbackHandle),
    Encoded {
        codec: <IntoRust as Direction>::Codec,
        source_name: Name,
    },
    ScalarOption(Primitive),
    DirectVector(DirectVector),
}

struct ReturnRender<'context> {
    source_name: Name,
    host: &'context KotlinHost,
    context: &'context RenderContext<'context, Native>,
}

struct ClosureName<'context> {
    host: &'context KotlinHost,
    context: &'context RenderContext<'context, Native>,
}

struct ClosureTypeName<'context> {
    host: &'context KotlinHost,
    context: &'context RenderContext<'context, Native>,
}

struct ClosureReturnName<'context> {
    host: &'context KotlinHost,
    context: &'context RenderContext<'context, Native>,
}

struct FallibleReturn<'error> {
    source_name: Name,
    error_ty: &'error TypeRef,
    error_codec: &'error WritePlan,
}

pub struct Closures {
    closures: Vec<Closure>,
}

impl Closures {
    pub fn from_declarations(
        declarations: &[RenderedDeclaration<'_, Native>],
        host: &KotlinHost,
        bridge: &JniBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let registrations = ClosureRegistrations::new(bridge.closures());
        let closures = declarations
            .iter()
            .filter(|declaration| !declaration.emitted().primary_chunk().is_empty())
            .map(RenderedDeclaration::declaration)
            .flat_map(ClosureSource::from_declaration)
            .try_fold(BTreeMap::new(), |mut closures, closure| {
                match closures.entry(closure.signature().clone()) {
                    Entry::Occupied(_) => Ok::<_, Error>(closures),
                    Entry::Vacant(entry) => {
                        let registration = registrations.get(closure)?;
                        entry.insert(Closure::from_parameter(
                            closure,
                            registration,
                            host,
                            context,
                        )?);
                        Ok::<_, Error>(closures)
                    }
                }
            })?
            .into_values()
            .collect::<Vec<_>>();
        Ok(Self { closures })
    }

    pub fn render(self) -> Result<Vec<String>> {
        self.closures
            .into_iter()
            .map(|closure| ClosureTemplate { closure }.render().map_err(Error::from))
            .collect()
    }
}

impl Closure {
    pub fn type_name(
        closure: &ClosureParameter<Native, IntoRust>,
        host: &KotlinHost,
        context: &RenderContext<Native>,
    ) -> Result<TypeName> {
        let interface_name = ClosureName::new(host, context).name(closure.invoke())?;
        match closure.presence() {
            HandlePresence::Required => Ok(interface_name),
            HandlePresence::Nullable => Ok(interface_name.nullable()),
        }
    }

    pub fn native_argument(
        closure: &ClosureParameter<Native, IntoRust>,
        value: Expression,
        bridge: &JniBridgeContract,
    ) -> Result<Expression> {
        let registration = ClosureRegistrations::new(bridge.closures()).get(closure)?;
        let bridge_name = TypeName::new(registration.class().class_name());
        let insert = Identifier::parse("insert")?;
        let required = Expression::call(
            bridge_name.clone(),
            insert.clone(),
            [value.clone()].into_iter().collect::<ArgumentList>(),
        );
        match closure.presence() {
            HandlePresence::Required => Ok(required),
            HandlePresence::Nullable => Ok(value.let_or_else(
                Identifier::parse("__boltffi_closure")?,
                Expression::call(
                    bridge_name,
                    insert,
                    [Expression::identifier(Identifier::parse(
                        "__boltffi_closure",
                    )?)]
                    .into_iter()
                    .collect::<ArgumentList>(),
                ),
                Expression::long(0),
            )),
        }
    }

    pub fn name(&self) -> &TypeName {
        &self.name
    }

    pub fn interface_name(&self) -> &TypeName {
        &self.interface_name
    }

    pub fn interface_parameters(&self) -> &[Parameter] {
        &self.interface_parameters
    }

    pub fn interface_return(&self) -> Option<&TypeName> {
        self.interface_return.as_ref()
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

    fn from_parameter(
        closure: &ClosureParameter<Native, IntoRust>,
        registration: &ClosureRegistration,
        host: &KotlinHost,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let callable = closure.invoke();
        let parameters = callable
            .params()
            .iter()
            .map(|parameter| jvm_invocation::Parameter::from_declaration(parameter, host, context))
            .collect::<Result<Vec<_>>>()?;
        let source_name = Name::new(&boltffi_binding::CanonicalName::single("closure"));
        let fallible =
            FallibleReturn::from_channel(source_name.clone(), callable.error().channel())?;
        let returned = callable.returns().plan().render_with(&mut ReturnRender {
            source_name,
            host,
            context,
        })?;
        let implementation = Expression::identifier(Identifier::parse("impl")?);
        let call = Expression::call(
            implementation,
            Identifier::parse("invoke")?,
            parameters
                .iter()
                .map(|parameter| parameter.argument().clone())
                .collect::<ArgumentList>(),
        );
        let call = match &fallible {
            Some(fallible) => fallible.guard(call, host, context)?,
            None => call,
        };
        Ok(Self {
            name: TypeName::new(registration.class().class_name()),
            interface_name: ClosureName::new(host, context).name(callable)?,
            interface_parameters: parameters
                .iter()
                .map(|parameter| parameter.public().clone())
                .collect(),
            interface_return: returned.interface_type(callable.error().channel())?,
            parameters: parameters
                .iter()
                .map(|parameter| parameter.jvm().clone())
                .collect(),
            returns: returned.jvm_ty.clone(),
            setup: parameters
                .iter()
                .flat_map(|parameter| parameter.setup().iter().cloned())
                .collect(),
            call: returned.statements(call, host, context)?,
        })
    }
}

impl<'context> ClosureName<'context> {
    fn new(host: &'context KotlinHost, context: &'context RenderContext<'context, Native>) -> Self {
        Self { host, context }
    }

    fn name(&self, callable: &CallableDecl<Native, ForeignBody>) -> Result<TypeName> {
        let parameters = callable
            .params()
            .iter()
            .map(|parameter| self.parameter(parameter))
            .collect::<Result<Vec<_>>>()?
            .join("");
        let returns = callable
            .returns()
            .plan()
            .render_with(&mut ClosureReturnName::new(self.host, self.context))?;
        let returns = match callable.error().channel() {
            ErrorChannel::None => returns,
            ErrorChannel::Encoded { ty, .. } => Some(format!(
                "Result{}Err{}",
                returns.unwrap_or_else(|| "Void".to_owned()),
                ClosureTypeName::new(self.host, self.context).type_ref(ty)?
            )),
        };
        let signature = match (parameters.is_empty(), returns) {
            (true, None) => "Void".to_owned(),
            (false, None) => parameters,
            (true, Some(returns)) => format!("To{returns}"),
            (false, Some(returns)) => format!("{parameters}To{returns}"),
        };
        Ok(TypeName::new(format!("Closure{signature}")))
    }

    fn parameter(&self, parameter: &ParamDecl<Native, OutOfRust>) -> Result<String> {
        let boltffi_binding::OutgoingParam::Value(plan) = parameter.payload() else {
            return Err(KotlinHost::unsupported("closure nested closure parameter"));
        };
        plan.render_with(&mut ClosureTypeName::new(self.host, self.context))
    }
}

impl<'context> ClosureTypeName<'context> {
    fn new(host: &'context KotlinHost, context: &'context RenderContext<'context, Native>) -> Self {
        Self { host, context }
    }

    fn type_ref(&self, ty: &TypeRef) -> Result<String> {
        ty.render_with(&mut Self::new(self.host, self.context))
    }

    fn direct_type(&self, ty: &DirectValueType) -> Result<String> {
        match ty {
            DirectValueType::Primitive(primitive) => primitive_name(*primitive).map(str::to_owned),
            DirectValueType::Record(record) => Record::type_name_from_id(*record, self.context)
                .map(|name| self.generated_type(name))
                .map(|name| type_name_fragment(&name)),
            DirectValueType::Enum(enumeration) => {
                Enumeration::type_name_from_id(*enumeration, self.context)
                    .map(|name| self.generated_type(name))
                    .map(|name| type_name_fragment(&name))
            }
        }
    }

    fn generated_type(&self, name: TypeName) -> TypeName {
        match self.host.api_layout() {
            KotlinApiStyle::TopLevel => name,
            KotlinApiStyle::ModuleObject => TypeName::qualified(self.host.file(), name),
        }
    }

    fn handle_type(&self, target: &HandleTarget, presence: HandlePresence) -> Result<String> {
        let name = match target {
            HandleTarget::Class(class) => {
                ClassHandle::new(*class, presence, self.context).and_then(|handle| handle.ty())?
            }
            HandleTarget::Callback(callback) => {
                CallbackHandle::new(*callback, presence, self.context)
                    .and_then(|handle| handle.ty())?
            }
            HandleTarget::Stream(_) => {
                return Err(KotlinHost::unsupported("closure stream handle type name"));
            }
        };
        Ok(match presence {
            HandlePresence::Nullable => format!("Opt{}", type_name_fragment(&name)),
            _ => type_name_fragment(&name),
        })
    }

    fn direct_vector_type(&self, element: &DirectVectorElementType) -> Result<String> {
        match element {
            DirectVectorElementType::Primitive(primitive) => {
                primitive_name(primitive.primitive()).map(|name| format!("Vec{name}"))
            }
            DirectVectorElementType::Record(record) => {
                Record::type_name_from_id(*record, self.context)
                    .map(|name| format!("Vec{}", type_name_fragment(&name)))
            }
        }
    }
}

impl<'context> ClosureReturnName<'context> {
    fn new(host: &'context KotlinHost, context: &'context RenderContext<'context, Native>) -> Self {
        Self { host, context }
    }
}

impl<'plan> ParamPlanRender<'plan, Native, OutOfRust> for ClosureTypeName<'_> {
    type Output = Result<String>;

    fn direct(
        &mut self,
        ty: &'plan DirectValueType,
        _receive: <OutOfRust as Direction>::Receive,
    ) -> Self::Output {
        self.direct_type(ty)
    }

    fn encoded(
        &mut self,
        ty: &'plan TypeRef,
        _codec: &'plan <OutOfRust as Direction>::Codec,
        _shape: <Native as Surface>::BufferShape,
        _receive: <OutOfRust as Direction>::Receive,
    ) -> Self::Output {
        self.type_ref(ty)
    }

    fn handle(
        &mut self,
        target: &'plan HandleTarget,
        _carrier: <Native as Surface>::HandleCarrier,
        presence: HandlePresence,
        _receive: <OutOfRust as Direction>::Receive,
    ) -> Self::Output {
        self.handle_type(target, presence)
    }

    fn scalar_option(&mut self, primitive: Primitive) -> Self::Output {
        primitive_name(primitive).map(|name| format!("Opt{name}"))
    }

    fn direct_vector(
        &mut self,
        element: &'plan DirectVectorElementType,
        _: <Native as Surface>::BufferShape,
        _: (),
    ) -> Self::Output {
        self.direct_vector_type(element)
    }

    fn custom(&mut self, id: CustomTypeId, _: &'plan ParamPlan<Native, OutOfRust>) -> Self::Output {
        self.type_ref(&TypeRef::Custom(id))
    }
}

impl<'plan> ReturnPlanRender<'plan, Native, IntoRust> for ClosureReturnName<'_> {
    type Output = Result<Option<String>>;

    fn void(&mut self) -> Self::Output {
        Ok(None)
    }

    fn direct(&mut self, ty: &'plan DirectValueType) -> Self::Output {
        ClosureTypeName::new(self.host, self.context)
            .direct_type(ty)
            .map(Some)
    }

    fn encoded(
        &mut self,
        ty: &'plan TypeRef,
        _codec: &'plan <IntoRust as Direction>::Codec,
        _shape: <Native as Surface>::BufferShape,
    ) -> Self::Output {
        ClosureTypeName::new(self.host, self.context)
            .type_ref(ty)
            .map(Some)
    }

    fn handle(
        &mut self,
        target: &'plan HandleTarget,
        _carrier: <Native as Surface>::HandleCarrier,
        presence: HandlePresence,
    ) -> Self::Output {
        ClosureTypeName::new(self.host, self.context)
            .handle_type(target, presence)
            .map(Some)
    }

    fn scalar_option(&mut self, primitive: Primitive) -> Self::Output {
        primitive_name(primitive).map(|name| Some(format!("Opt{name}")))
    }

    fn direct_vector(&mut self, element: &'plan DirectVectorElementType) -> Self::Output {
        ClosureTypeName::new(self.host, self.context)
            .direct_vector_type(element)
            .map(Some)
    }

    fn closure(&mut self, _: &'plan IrClosureReturn<Native, IntoRust>) -> Self::Output {
        Err(KotlinHost::unsupported("closure return type name"))
    }

    fn custom(
        &mut self,
        id: CustomTypeId,
        _: &'plan BindingReturnPlan<Native, IntoRust>,
    ) -> Self::Output {
        ClosureTypeName::new(self.host, self.context)
            .type_ref(&TypeRef::Custom(id))
            .map(Some)
    }
}

impl TypeRefRender for ClosureTypeName<'_> {
    type Output = Result<String>;

    fn primitive(&mut self, primitive: Primitive) -> Self::Output {
        primitive_name(primitive).map(str::to_owned)
    }

    fn string(&mut self) -> Self::Output {
        Ok("String".to_owned())
    }

    fn interned_string(&mut self, _static_values: &[String]) -> Self::Output {
        // Kotlin does not advertise InternedString capability; the capability gate
        // ensures this branch is never reached for valid bindings.
        unreachable!(
            "InternedString type ref reached Kotlin closure renderer: host does not advertise InternedString capability"
        )
    }

    fn bytes(&mut self) -> Self::Output {
        Ok("Bytes".to_owned())
    }

    fn record(&mut self, id: RecordId) -> Self::Output {
        Record::type_name_from_id(id, self.context)
            .map(|name| self.generated_type(name))
            .map(|name| type_name_fragment(&name))
    }

    fn enumeration(&mut self, id: EnumId) -> Self::Output {
        Enumeration::type_name_from_id(id, self.context)
            .map(|name| self.generated_type(name))
            .map(|name| type_name_fragment(&name))
    }

    fn class(&mut self, id: ClassId) -> Self::Output {
        ClassHandle::new(id, HandlePresence::Required, self.context)
            .and_then(|handle| handle.ty())
            .map(|name| type_name_fragment(&name))
    }

    fn callback(&mut self, id: CallbackId) -> Self::Output {
        CallbackHandle::new(id, HandlePresence::Required, self.context)
            .and_then(|handle| handle.ty())
            .map(|name| type_name_fragment(&name))
    }

    fn custom(&mut self, id: CustomTypeId) -> Self::Output {
        if let Some(mapping) = self.context.custom_type_mapping(id) {
            return Ok(type_name_fragment(&KotlinHost::custom_type_name(mapping)));
        }

        self.context
            .custom_type(id)
            .map(|custom_type| custom_type.representation())
            .ok_or(KotlinHost::unsupported("custom closure type name"))?
            .render_with(self)
    }

    fn builtin(&mut self, kind: BuiltinType) -> Self::Output {
        Ok(type_name_fragment(&KotlinType::builtin(kind)))
    }

    fn optional(&mut self, inner: Self::Output) -> Self::Output {
        Ok(format!("Opt{}", inner?))
    }

    fn sequence(&mut self, element: Self::Output) -> Self::Output {
        Ok(format!("Vec{}", element?))
    }

    fn tuple(&mut self, elements: Vec<Self::Output>) -> Self::Output {
        Ok(format!(
            "Tuple{}",
            elements.into_iter().collect::<Result<Vec<_>>>()?.join("")
        ))
    }

    fn result(&mut self, ok: Self::Output, err: Self::Output) -> Self::Output {
        Ok(format!("Result{}Err{}", ok?, err?))
    }

    fn map(&mut self, key: Self::Output, value: Self::Output) -> Self::Output {
        Ok(format!("Map{}To{}", key?, value?))
    }
}

fn primitive_name(primitive: Primitive) -> Result<&'static str> {
    match primitive {
        Primitive::Bool => Ok("Bool"),
        Primitive::I8 => Ok("I8"),
        Primitive::U8 => Ok("U8"),
        Primitive::I16 => Ok("I16"),
        Primitive::U16 => Ok("U16"),
        Primitive::I32 => Ok("I32"),
        Primitive::U32 => Ok("U32"),
        Primitive::I64 => Ok("I64"),
        Primitive::U64 => Ok("U64"),
        Primitive::ISize => Ok("ISize"),
        Primitive::USize => Ok("USize"),
        Primitive::F32 => Ok("F32"),
        Primitive::F64 => Ok("F64"),
    }
}

fn type_name_fragment(name: &TypeName) -> String {
    name.to_string()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect()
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
        let bytes = self.error_expression(Expression::identifier(error.clone()), host, context)?;
        Ok(call.try_catch(
            error,
            self.error_type(context)?,
            Expression::throwing(Expression::construct(
                TypeName::new("BoltFfiErrorBufferException"),
                [bytes].into_iter().collect::<ArgumentList>(),
            )),
        ))
    }
}

impl<'plan> ReturnPlanRender<'plan, Native, IntoRust> for ReturnRender<'_> {
    type Output = Result<ClosureReturnValue>;

    fn void(&mut self) -> Self::Output {
        Ok(ClosureReturnValue {
            public_ty: None,
            jvm_ty: None,
            conversion: ReturnConversion::Void,
        })
    }

    fn direct(&mut self, ty: &'plan DirectValueType) -> Self::Output {
        match ty {
            DirectValueType::Primitive(primitive) => Ok(ClosureReturnValue {
                public_ty: Some(KotlinPrimitive::new(*primitive).api_type()?),
                jvm_ty: Some(KotlinPrimitive::new(*primitive).native_type()?),
                conversion: ReturnConversion::DirectPrimitive(*primitive),
            }),
            DirectValueType::Record(record) => {
                let ty = Record::type_name_from_id(*record, self.context)
                    .map(|name| self.host.generated_type(name))?;
                Ok(ClosureReturnValue {
                    public_ty: Some(ty.clone()),
                    jvm_ty: Some(TypeName::byte_array(false)),
                    conversion: ReturnConversion::DirectRecord,
                })
            }
            DirectValueType::Enum(enumeration) => {
                let enumeration = Enumeration::from_id(*enumeration, self.host, self.context)?;
                let repr = enumeration.repr()?;
                let ty = self.host.generated_type(enumeration.name().clone());
                Ok(ClosureReturnValue {
                    public_ty: Some(ty),
                    jvm_ty: Some(KotlinPrimitive::new(repr).native_type()?),
                    conversion: ReturnConversion::DirectEnum { repr },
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
        Ok(ClosureReturnValue {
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
                Ok(ClosureReturnValue {
                    public_ty: Some(handle.ty()?),
                    jvm_ty: Some(TypeName::long()),
                    conversion: ReturnConversion::ClassHandle(handle),
                })
            }
            HandleTarget::Callback(callback) => {
                let handle = CallbackHandle::new(*callback, presence, self.context)?;
                Ok(ClosureReturnValue {
                    public_ty: Some(handle.ty()?),
                    jvm_ty: Some(TypeName::long()),
                    conversion: ReturnConversion::CallbackHandle(handle),
                })
            }
            HandleTarget::Stream(_) => Err(KotlinHost::unsupported("closure stream return")),
        }
    }

    fn scalar_option(&mut self, primitive: Primitive) -> Self::Output {
        let option = ScalarOption::new(primitive);
        Ok(ClosureReturnValue {
            public_ty: Some(option.ty()?),
            jvm_ty: Some(option.carrier()?),
            conversion: ReturnConversion::ScalarOption(primitive),
        })
    }

    fn direct_vector(&mut self, element: &'plan DirectVectorElementType) -> Self::Output {
        let vector = DirectVector::from_element(element, self.context)?;
        Ok(ClosureReturnValue {
            public_ty: Some(vector.ty().clone()),
            jvm_ty: Some(TypeName::byte_array(false)),
            conversion: ReturnConversion::DirectVector(vector),
        })
    }

    fn closure(&mut self, _: &'plan IrClosureReturn<Native, IntoRust>) -> Self::Output {
        Err(KotlinHost::unsupported("closure return from closure"))
    }

    fn custom(
        &mut self,
        id: CustomTypeId,
        representation: &'plan BindingReturnPlan<Native, IntoRust>,
    ) -> Self::Output {
        let returned = representation.render_with(self)?;
        Ok(ClosureReturnValue {
            public_ty: Some(KotlinType::type_ref(&TypeRef::Custom(id), self.context)?),
            ..returned
        })
    }
}

impl ClosureReturnValue {
    fn interface_type(
        &self,
        channel: ErrorChannel<'_, Native, IntoRust>,
    ) -> Result<Option<TypeName>> {
        match channel {
            ErrorChannel::None => Ok(self.public_ty.clone()),
            ErrorChannel::Encoded { .. } => Ok(self.public_ty.clone()),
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
            ReturnConversion::DirectPrimitive(primitive) => KotlinPrimitive::new(*primitive)
                .native_argument(call)
                .map(Statement::return_value)
                .map(|statement| vec![statement]),
            ReturnConversion::DirectRecord => Ok(vec![Statement::return_value(
                Record::encode_expression(call)?,
            )]),
            ReturnConversion::DirectEnum { repr } => KotlinPrimitive::new(*repr)
                .native_argument(Expression::property(call, Identifier::parse("value")?))
                .map(Statement::return_value)
                .map(|statement| vec![statement]),
            ReturnConversion::ClassHandle(handle) => handle
                .parameter_argument(call)
                .map(Statement::return_value)
                .map(|statement| vec![statement]),
            ReturnConversion::CallbackHandle(handle) => handle
                .parameter_argument(call)
                .map(Statement::return_value)
                .map(|statement| vec![statement]),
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
        }
    }
}

impl FallibleReturn<'_> {
    fn error_type(&self, context: &RenderContext<Native>) -> Result<TypeName> {
        KotlinType::type_ref(self.error_ty, context)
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

struct ClosureRegistrations<'bridge> {
    registrations: &'bridge [ClosureRegistration],
}

impl<'bridge> ClosureRegistrations<'bridge> {
    fn new(registrations: &'bridge [ClosureRegistration]) -> Self {
        Self { registrations }
    }

    fn get(
        &self,
        closure: &ClosureParameter<Native, IntoRust>,
    ) -> Result<&'bridge ClosureRegistration> {
        self.registrations
            .iter()
            .find(|registration| registration.signature() == closure.signature())
            .ok_or(Error::BrokenBridgeContract {
                bridge: JNI_BRIDGE,
                invariant: "closure parameter has no JNI registration",
            })
    }
}

struct ClosureSource;

impl ClosureSource {
    fn from_declaration<'binding>(
        declaration: boltffi_binding::DeclarationRef<'binding, Native>,
    ) -> Box<dyn Iterator<Item = &'binding ClosureParameter<Native, IntoRust>> + 'binding> {
        match declaration {
            boltffi_binding::DeclarationRef::Function(function) => {
                Self::from_callable(function.callable())
            }
            boltffi_binding::DeclarationRef::Class(class) => Box::new(
                class
                    .initializers()
                    .iter()
                    .flat_map(|initializer| Self::from_callable(initializer.callable()))
                    .chain(
                        class
                            .methods()
                            .iter()
                            .flat_map(|method| Self::from_callable(method.callable())),
                    ),
            ),
            _ => Box::new(std::iter::empty()),
        }
    }

    fn from_callable<'binding>(
        callable: &'binding ExportedCallable<Native>,
    ) -> Box<dyn Iterator<Item = &'binding ClosureParameter<Native, IntoRust>> + 'binding> {
        Box::new(callable.params().iter().filter_map(|parameter| {
            let IncomingParam::Closure(closure) = parameter.payload() else {
                return None;
            };
            Some(closure)
        }))
    }
}
