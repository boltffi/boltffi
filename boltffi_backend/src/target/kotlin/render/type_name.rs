use boltffi_binding::{
    BuiltinType, CallbackId, ClassId, Crossing, CustomTypeId, DirectValueType,
    DirectVectorElementType, EnumId, HandleTarget, Native, Primitive, RecordId, TypeRef,
    TypeRefRender,
};

use crate::{
    bridge::jni::{JniType, NativeReturn},
    core::{RenderContext, Result},
    target::kotlin::{
        KotlinHost, KotlinTimeTypes,
        codec::ScalarOption,
        name_style::KotlinPackage,
        primitive::KotlinPrimitive,
        render::{
            callback::CallbackHandle, class::ClassHandle, direct_vector::DirectVector,
            enumeration::Enumeration, equality::Comparison, record::Record,
        },
        syntax::{Identifier, TypeName},
        tuple::Arity,
    },
};

pub struct KotlinType;

impl KotlinType {
    pub fn primitive(primitive: Primitive) -> Result<TypeName> {
        KotlinPrimitive::new(primitive).api_type()
    }

    pub fn builtin(kind: BuiltinType, host: &KotlinHost) -> TypeName {
        match kind {
            BuiltinType::Duration => TypeName::new(match host.time_types {
                KotlinTimeTypes::Java => "java.time.Duration",
                KotlinTimeTypes::Kotlin => "kotlin.time.Duration",
            }),
            BuiltinType::SystemTime => TypeName::new(match host.time_types {
                KotlinTimeTypes::Java => "java.time.Instant",
                KotlinTimeTypes::Kotlin => "kotlin.time.Instant",
            }),
            BuiltinType::Uuid => TypeName::new("java.util.UUID"),
            BuiltinType::Url => TypeName::new("java.net.URI"),
        }
    }

    pub fn jni(jni_type: JniType) -> Result<TypeName> {
        match jni_type {
            JniType::Boolean => Ok(TypeName::boolean()),
            JniType::Byte => Ok(TypeName::byte()),
            JniType::Short => Ok(TypeName::short()),
            JniType::Int => Ok(TypeName::int()),
            JniType::Long => Ok(TypeName::long()),
            JniType::Float => Ok(TypeName::float()),
            JniType::Double => Ok(TypeName::double()),
        }
    }

    pub fn jni_array(jni_type: JniType) -> Result<TypeName> {
        match jni_type {
            JniType::Boolean => Ok(TypeName::new("BooleanArray")),
            JniType::Byte => Ok(TypeName::new("ByteArray")),
            JniType::Short => Ok(TypeName::new("ShortArray")),
            JniType::Int => Ok(TypeName::new("IntArray")),
            JniType::Long => Ok(TypeName::new("LongArray")),
            JniType::Float => Ok(TypeName::new("FloatArray")),
            JniType::Double => Ok(TypeName::new("DoubleArray")),
        }
    }

    pub fn jni_array_of(jni_type: JniType) -> Result<Identifier> {
        Identifier::parse(match jni_type {
            JniType::Boolean => "booleanArrayOf",
            JniType::Byte => "byteArrayOf",
            JniType::Short => "shortArrayOf",
            JniType::Int => "intArrayOf",
            JniType::Long => "longArrayOf",
            JniType::Float => "floatArrayOf",
            JniType::Double => "doubleArrayOf",
        })
    }

    pub fn native_return(return_value: &NativeReturn) -> Result<TypeName> {
        match return_value {
            NativeReturn::Void | NativeReturn::Status | NativeReturn::Deferred(_) => {
                Ok(TypeName::unit())
            }
            NativeReturn::Value(scalar) => Self::jni(scalar.jni_type()),
            NativeReturn::Option(option) => {
                Self::jni_array(option.element()).map(TypeName::nullable)
            }
            NativeReturn::Bytes | NativeReturn::Record(_) | NativeReturn::StatusWriteback(_) => {
                Ok(TypeName::byte_array(true))
            }
            NativeReturn::Callback(_) | NativeReturn::Closure(_) => Ok(TypeName::long()),
            NativeReturn::Fallible(fallible) => Self::native_return(fallible.success()),
        }
    }

    pub fn type_ref(
        ty: &TypeRef,
        host: &KotlinHost,
        context: &RenderContext<Native>,
    ) -> Result<TypeName> {
        ty.render_with(&mut KotlinTypeRef::new(host, context))
            .map(ApiType::into_type)
    }

    pub fn primitive_comparison(primitive: Primitive) -> Comparison {
        match primitive {
            Primitive::F32 | Primitive::F64 => Comparison::Float { nullable: false },
            _ => Comparison::Value,
        }
    }

    pub fn comparison(
        ty: &TypeRef,
        host: &KotlinHost,
        context: &RenderContext<Native>,
    ) -> Result<Comparison> {
        ty.render_with(&mut KotlinTypeRef::new(host, context))
            .map(|ty| ty.comparison)
    }

    pub fn type_ref_with_package(
        ty: &TypeRef,
        host: &KotlinHost,
        context: &RenderContext<Native>,
        package: &KotlinPackage,
    ) -> Result<TypeName> {
        ty.render_with(&mut KotlinTypeRef::new(host, context).package(package))
            .map(ApiType::into_type)
    }

    pub fn direct_vector_element(
        element: &DirectVectorElementType,
        context: &RenderContext<Native>,
    ) -> Result<TypeName> {
        DirectVector::from_element(element, context).map(|vector| vector.ty().clone())
    }
}

struct KotlinTypeRef<'context> {
    host: &'context KotlinHost,
    context: &'context RenderContext<'context, Native>,
    package: Option<KotlinPackage>,
}

struct ApiType {
    ty: TypeName,
    primitive: Option<Primitive>,
    comparison: Comparison,
}

impl<'context> KotlinTypeRef<'context> {
    pub fn new(host: &'context KotlinHost, context: &'context RenderContext<Native>) -> Self {
        Self {
            host,
            context,
            package: None,
        }
    }

    pub fn package(mut self, package: &KotlinPackage) -> Self {
        self.package = Some(package.clone());
        self
    }

    fn qualify(&self, ty: TypeName) -> TypeName {
        self.package
            .as_ref()
            .map_or(ty.clone(), |package| TypeName::qualified(package, ty))
    }
}

impl TypeRefRender for KotlinTypeRef<'_> {
    type Output = Result<ApiType>;

    fn primitive(&mut self, primitive: Primitive) -> Self::Output {
        KotlinType::primitive(primitive).map(|ty| ApiType {
            ty,
            primitive: Some(primitive),
            comparison: KotlinType::primitive_comparison(primitive),
        })
    }

    fn string(&mut self) -> Self::Output {
        Ok(ApiType::new(TypeName::string()))
    }

    fn interned_string(&mut self, _static_values: &[String]) -> Self::Output {
        // Kotlin does not advertise InternedString capability; the capability gate
        // ensures this branch is never reached for valid bindings.
        unreachable!(
            "InternedString type ref reached Kotlin renderer: host does not advertise InternedString capability"
        )
    }

    fn bytes(&mut self) -> Self::Output {
        Ok(ApiType::new(TypeName::byte_array(false)).compared(Comparison::Array))
    }

    fn record(&mut self, id: RecordId) -> Self::Output {
        Record::type_name_from_id(id, self.context).map(|record| ApiType::new(self.qualify(record)))
    }

    fn enumeration(&mut self, id: EnumId) -> Self::Output {
        Enumeration::type_name_from_id(id, self.context)
            .map(|enumeration| ApiType::new(self.qualify(enumeration)))
    }

    fn class(&mut self, _id: ClassId) -> Self::Output {
        Err(KotlinHost::unsupported("class type"))
    }

    fn callback(&mut self, _id: CallbackId) -> Self::Output {
        Err(KotlinHost::unsupported("callback type"))
    }

    fn custom(&mut self, id: CustomTypeId) -> Self::Output {
        if let Some(mapping) = self.context.custom_type_mapping(id) {
            return Ok(ApiType::new(KotlinHost::custom_type_name(mapping)));
        }

        self.context
            .custom_type(id)
            .map(|custom_type| custom_type.representation())
            .ok_or(KotlinHost::unsupported("custom type without declaration"))?
            .render_with(self)
            .map(|inner| ApiType::new(inner.ty).compared(inner.comparison))
    }

    fn builtin(&mut self, kind: BuiltinType) -> Self::Output {
        Ok(ApiType::new(KotlinType::builtin(kind, self.host)))
    }

    fn optional(&mut self, inner: Self::Output) -> Self::Output {
        inner.map(|inner| ApiType::new(inner.ty.nullable()).compared(inner.comparison.optional()))
    }

    fn sequence(&mut self, element: Self::Output) -> Self::Output {
        let element = element?;
        match element.primitive {
            Some(primitive) => KotlinPrimitive::new(primitive)
                .direct_vector_type()
                .map(|ty| ApiType::new(ty).compared(Comparison::Array)),
            None => Ok(ApiType::new(TypeName::list(element.ty))
                .compared(Comparison::sequence(element.comparison))),
        }
    }

    fn tuple(&mut self, elements: Vec<Self::Output>) -> Self::Output {
        let arity = Arity::from_count(elements.len())?;
        let elements = elements.into_iter().collect::<Result<Vec<_>>>()?;
        let ty = arity.type_name(elements.iter().map(|element| element.ty.clone()).collect())?;
        let fields = arity
            .fields()
            .iter()
            .zip(elements)
            .map(|(field, element)| Ok((Identifier::parse(*field)?, element.comparison)))
            .collect::<Result<Vec<_>>>()?;
        Ok(ApiType::new(ty).compared(Comparison::tuple(fields)))
    }

    fn result(&mut self, ok: Self::Output, err: Self::Output) -> Self::Output {
        let ok = ok?;
        let err = err?;
        Ok(ApiType::new(TypeName::result(ok.ty, err.ty))
            .compared(Comparison::result(ok.comparison, err.comparison)))
    }

    fn map(&mut self, key: Self::Output, value: Self::Output) -> Self::Output {
        let key = key?;
        let value = value?;
        Ok(ApiType::new(TypeName::map(key.ty, value.ty))
            .compared(Comparison::map(key.comparison, value.comparison)))
    }
}

impl ApiType {
    fn new(ty: TypeName) -> Self {
        Self {
            ty,
            primitive: None,
            comparison: Comparison::Value,
        }
    }

    fn compared(mut self, comparison: Comparison) -> Self {
        self.comparison = comparison;
        self
    }

    fn into_type(self) -> TypeName {
        self.ty
    }
}

pub struct ParameterType<'context> {
    host: &'context KotlinHost,
    context: &'context RenderContext<'context, Native>,
    package: Option<KotlinPackage>,
}

impl<'context> ParameterType<'context> {
    pub fn new(
        host: &'context KotlinHost,
        context: &'context RenderContext<'context, Native>,
    ) -> Self {
        Self {
            host,
            context,
            package: None,
        }
    }

    pub fn package(mut self, package: Option<&KotlinPackage>) -> Self {
        self.package = package.cloned();
        self
    }

    fn qualify(&self, ty: TypeName) -> TypeName {
        self.package
            .as_ref()
            .map_or(ty.clone(), |package| TypeName::qualified(package, ty))
    }
}

impl ParameterType<'_> {
    pub fn crossing(&self, crossing: &Crossing<Native>) -> Result<TypeName> {
        match crossing {
            Crossing::Direct(ty) => match ty {
                DirectValueType::Primitive(primitive) => KotlinType::primitive(*primitive),
                DirectValueType::Record(record) => Record::type_name_from_id(*record, self.context)
                    .map(|record| self.qualify(record)),
                DirectValueType::Enum(enumeration) => {
                    Enumeration::type_name_from_id(*enumeration, self.context)
                        .map(|enumeration| self.qualify(enumeration))
                }
            },
            Crossing::Encoded(encoded) => self.type_ref(encoded.ty()),
            Crossing::Handle {
                target, presence, ..
            } => match target {
                HandleTarget::Class(class) => {
                    ClassHandle::new(*class, *presence, self.context).and_then(|handle| handle.ty())
                }
                HandleTarget::Callback(callback) => {
                    CallbackHandle::new(*callback, *presence, self.context)
                        .and_then(|handle| handle.ty())
                }
                HandleTarget::Stream(_) => {
                    Err(KotlinHost::unsupported("handle function parameter"))
                }
            },
            Crossing::ScalarOption { primitive, .. } => ScalarOption::new(*primitive).ty(),
            Crossing::DirectVec { element, .. } => {
                KotlinType::direct_vector_element(element, self.context)
            }
            Crossing::Closure(_) => Err(KotlinHost::unsupported("closure function parameter")),
            Crossing::Custom { id, .. } => self.type_ref(&TypeRef::Custom(*id)),
        }
    }

    fn type_ref(&self, ty: &TypeRef) -> Result<TypeName> {
        match &self.package {
            Some(package) => {
                KotlinType::type_ref_with_package(ty, self.host, self.context, package)
            }
            None => KotlinType::type_ref(ty, self.host, self.context),
        }
    }
}
