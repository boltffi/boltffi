use std::collections::{BTreeMap, btree_map::Entry};

use askama::Template as AskamaTemplate;
use boltffi_binding::{
    BuiltinType, CallbackId, ClassId, Closure as IrClosure, Crossing, CustomTypeId,
    DirectValueType, DirectVectorElementType, EnumId, HandlePresence, HandleTarget, Native,
    Primitive, RecordId, Signature, TypeRef, TypeRefRender,
};

use crate::{
    bridge::jni::{ClosureRegistration, JniBridgeContract},
    core::{Error, RenderContext, RenderedDeclaration, Result},
    target::kotlin::{
        KotlinApiStyle, KotlinHost,
        name_style::Name,
        render::{
            callback::{CallbackHandle, FallibleReturn, ReturnRender},
            class::ClassHandle,
            enumeration::Enumeration,
            jvm_invocation,
            record::Record,
            signature::Parameter,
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

struct ClosureName<'context> {
    host: &'context KotlinHost,
    context: &'context RenderContext<'context, Native>,
}

struct ClosureTypeName<'context> {
    host: &'context KotlinHost,
    context: &'context RenderContext<'context, Native>,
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
        closure: &IrClosure<Native>,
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
        closure: &IrClosure<Native>,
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
        closure: &IrClosure<Native>,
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
        let fallible = FallibleReturn::from_error(source_name.clone(), callable.error());
        let returned = ReturnRender::new(source_name, host, context).render(callable.returns())?;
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
            Some(fallible) => fallible.guard_declared(call, host, context)?,
            None => call,
        };
        Ok(Self {
            name: TypeName::new(registration.class().class_name()),
            interface_name: ClosureName::new(host, context).name(callable)?,
            interface_parameters: parameters
                .iter()
                .map(|parameter| parameter.public().clone())
                .collect(),
            interface_return: returned.public_ty().cloned(),
            parameters: parameters
                .iter()
                .map(|parameter| parameter.jvm().clone())
                .collect(),
            returns: returned.jvm_ty().cloned(),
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

    fn name(&self, callable: &Signature<Native>) -> Result<TypeName> {
        let type_name = ClosureTypeName::new(self.host, self.context);
        let parameters = callable
            .params()
            .iter()
            .map(|parameter| type_name.crossing(parameter.crossing()))
            .collect::<Result<Vec<_>>>()?
            .join("");
        let returns = callable
            .returns()
            .map(|returned| type_name.crossing(returned))
            .transpose()?;
        let returns = match callable.error() {
            None => returns,
            Some(error) => Some(format!(
                "Result{}Err{}",
                returns.unwrap_or_else(|| "Void".to_owned()),
                type_name.type_ref(error.ty())?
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
}

impl<'context> ClosureTypeName<'context> {
    fn new(host: &'context KotlinHost, context: &'context RenderContext<'context, Native>) -> Self {
        Self { host, context }
    }

    fn type_ref(&self, ty: &TypeRef) -> Result<String> {
        ty.render_with(&mut Self::new(self.host, self.context))
    }

    fn crossing(&self, crossing: &Crossing<Native>) -> Result<String> {
        match crossing {
            Crossing::Direct(ty) => self.direct_type(ty),
            Crossing::Encoded(encoded) => self.type_ref(encoded.ty()),
            Crossing::Handle {
                target, presence, ..
            } => self.handle_type(target, *presence),
            Crossing::ScalarOption { primitive, .. } => {
                primitive_name(*primitive).map(|name| format!("Opt{name}"))
            }
            Crossing::DirectVec { element, .. } => self.direct_vector_type(element),
            Crossing::Closure(_) => {
                Err(KotlinHost::unsupported("closure nested closure type name"))
            }
            Crossing::Custom { id, .. } => self.type_ref(&TypeRef::Custom(*id)),
        }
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
        Ok(type_name_fragment(&KotlinType::builtin(kind, self.host)))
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

struct ClosureRegistrations<'bridge> {
    registrations: &'bridge [ClosureRegistration],
}

impl<'bridge> ClosureRegistrations<'bridge> {
    fn new(registrations: &'bridge [ClosureRegistration]) -> Self {
        Self { registrations }
    }

    fn get(&self, closure: &IrClosure<Native>) -> Result<&'bridge ClosureRegistration> {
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
    ) -> Box<dyn Iterator<Item = &'binding IrClosure<Native>> + 'binding> {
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
        callable: &'binding Signature<Native>,
    ) -> Box<dyn Iterator<Item = &'binding IrClosure<Native>> + 'binding> {
        Box::new(
            callable
                .params()
                .iter()
                .filter_map(|parameter| parameter.crossing().as_closure()),
        )
    }
}
