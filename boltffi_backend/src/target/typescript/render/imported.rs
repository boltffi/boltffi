use boltffi_binding::{
    Crossing, DirectValueType, DirectVectorElementType, EnumDecl, HandlePresence, HandleTarget,
    Primitive, TypeRef, Wasm32, wasm32,
};

use crate::core::{Error, RenderContext, Result};

use super::super::{
    codec::Reader,
    name_style::Name,
    primitive::Scalar,
    syntax::{ArgumentList, Expression, Identifier, Statement, TypeName},
};
use super::{Type, direct_vector::DirectVector, scalar_option::ScalarOption};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Parameter {
    pub class_release: Option<Identifier>,
    pub name: Identifier,
    pub public_type: TypeName,
    pub bindings: Vec<Binding>,
    pub setup: Vec<Statement>,
    pub argument: Expression,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Binding {
    pub name: Identifier,
    pub carrier_type: TypeName,
}

impl Parameter {
    pub fn from_declaration(
        parameter: &boltffi_binding::Param<Wasm32>,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        let name = Name::new(parameter.name()).identifier()?;
        let parameter = Self::crossing(
            Identifier::parse(format!("__boltffi_arg_{name}"))?,
            parameter.crossing(),
            context,
        )?;
        Ok(Self { name, ..parameter })
    }

    fn crossing(
        name: Identifier,
        crossing: &Crossing<Wasm32>,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        match crossing {
            Crossing::Direct(ty) => Self::direct(name, ty, context),
            Crossing::Encoded(encoded) => match encoded.shape() {
                wasm32::BufferShape::Span => {
                    Self::encoded(name, encoded.ty(), encoded.read(), context)
                }
                _ => Err(Self::unsupported("imported encoded parameter shape")),
            },
            Crossing::Handle {
                target, presence, ..
            } => Self::handle(name, target, *presence, context),
            Crossing::ScalarOption { primitive, .. } => Self::scalar_option(name, *primitive),
            Crossing::DirectVec { element, .. } => Self::direct_vector(name, element, context),
            Crossing::Custom { id, representation } => {
                let parameter = Self::crossing(name, representation, context)?;
                Ok(Self {
                    public_type: Type::from_ref(&TypeRef::Custom(*id), context)?,
                    ..parameter
                })
            }
            Crossing::Closure(_) => Err(Self::unsupported("outgoing closure parameter")),
        }
    }

    pub fn primitive(name: Identifier, primitive: Primitive) -> Result<Self> {
        let scalar = Scalar::new(primitive)?;
        let value = Expression::identifier(name.clone());
        Ok(Self {
            class_release: None,
            name: name.clone(),
            public_type: scalar.ty(),
            bindings: vec![Binding {
                name,
                carrier_type: scalar.carrier_type(),
            }],
            setup: Vec::new(),
            argument: scalar.lift(value),
        })
    }

    fn direct(
        name: Identifier,
        ty: &DirectValueType,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        match ty {
            DirectValueType::Primitive(primitive) => Self::primitive(name, *primitive),
            DirectValueType::Enum(id) => {
                let enumeration = context
                    .enumeration(*id)
                    .ok_or_else(|| Self::unsupported("imported enum without declaration"))?;
                let EnumDecl::CStyle(enumeration) = enumeration else {
                    return Err(Self::unsupported("direct data enum parameter"));
                };
                let public_type = Name::new(enumeration.name()).type_name();
                let mut parameter = Self::primitive(name, enumeration.repr().primitive())?;
                parameter.public_type = public_type.clone();
                parameter.argument = parameter.argument.cast(public_type);
                Ok(parameter)
            }
            DirectValueType::Record(id) => {
                let record = context
                    .record(*id)
                    .ok_or_else(|| Self::unsupported("imported record without declaration"))?;
                let size = match record {
                    boltffi_binding::RecordDecl::Direct(record) => record.layout().size().get(),
                    _ => return Err(Self::unsupported("encoded imported direct record")),
                };
                let pointer = Identifier::parse(format!("{name}Pointer"))?;
                let reader = Identifier::parse(format!("{name}Reader"))?;
                Ok(Self {
                    class_release: None,
                    name: name.clone(),
                    public_type: Name::new(record.name()).type_name(),
                    bindings: vec![Binding {
                        name: pointer.clone(),
                        carrier_type: TypeName::number(),
                    }],
                    setup: vec![
                        Statement::constant(
                            reader.clone(),
                            Expression::call(
                                Expression::identifier(Identifier::known("_module")),
                                Identifier::known("readerFromMemory"),
                                [Expression::identifier(pointer), Expression::integer(size)]
                                    .into_iter()
                                    .collect::<ArgumentList>(),
                            ),
                        ),
                        Statement::constant(
                            name.clone(),
                            Expression::call(
                                Expression::identifier(
                                    Name::new(record.name()).codec_identifier()?,
                                ),
                                Identifier::known("decode"),
                                [Expression::identifier(reader)]
                                    .into_iter()
                                    .collect::<ArgumentList>(),
                            ),
                        ),
                    ],
                    argument: Expression::identifier(name),
                })
            }
        }
    }

    fn encoded(
        name: Identifier,
        ty: &TypeRef,
        codec: &boltffi_binding::ReadPlan,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        let span = Identifier::parse(format!("{name}Span"))?;
        let reader = Identifier::parse(format!("{name}Reader"))?;
        let decoded = codec.render_with(&mut Reader::new(reader.clone(), context))?;
        Ok(Self {
            class_release: None,
            name: name.clone(),
            public_type: Type::from_ref(ty, context)?,
            bindings: vec![Binding {
                name: span.clone(),
                carrier_type: TypeName::number(),
            }],
            setup: vec![
                Statement::constant(
                    reader,
                    Expression::call(
                        Expression::identifier(Identifier::known("_module")),
                        Identifier::known("readerFromSpan"),
                        [Expression::identifier(span)]
                            .into_iter()
                            .collect::<ArgumentList>(),
                    ),
                ),
                Statement::constant(name.clone(), decoded.into_expression()),
            ],
            argument: Expression::identifier(name),
        })
    }

    fn scalar_option(name: Identifier, primitive: Primitive) -> Result<Self> {
        let option = ScalarOption::new(primitive)?;
        let value = Expression::identifier(name.clone());
        Ok(Self {
            class_release: None,
            name: name.clone(),
            public_type: Scalar::new(primitive)?.ty().nullable(),
            bindings: vec![Binding {
                name,
                carrier_type: option.carrier_type(),
            }],
            setup: Vec::new(),
            argument: Expression::call(
                Expression::identifier(Identifier::known("_module")),
                option.unpack_method(),
                [value].into_iter().collect::<ArgumentList>(),
            ),
        })
    }

    fn direct_vector(
        name: Identifier,
        element: &DirectVectorElementType,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        let vector = DirectVector::outgoing(element, context)?;
        let span = Identifier::parse(format!("{name}Span"))?;
        let runtime = Expression::identifier(Identifier::known("_module"));
        let pointer = Expression::call(
            runtime.clone(),
            Identifier::known("spanPointer"),
            [Expression::identifier(span.clone())].into_iter().collect(),
        );
        let count = Expression::call(
            runtime,
            Identifier::known("spanLength"),
            [Expression::identifier(span.clone())].into_iter().collect(),
        );
        Ok(Self {
            class_release: None,
            name: name.clone(),
            public_type: vector.return_type(),
            bindings: vec![Binding {
                name: span,
                carrier_type: TypeName::number(),
            }],
            setup: vec![Statement::constant(
                name.clone(),
                vector.borrow(pointer, count),
            )],
            argument: Expression::identifier(name),
        })
    }

    fn handle(
        name: Identifier,
        target: &HandleTarget,
        presence: HandlePresence,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        let HandleTarget::Class(class) = target else {
            return Err(Self::unsupported("imported handle parameter"));
        };
        let declaration = context
            .class(*class)
            .ok_or_else(|| Self::unsupported("imported class without declaration"))?;
        let class = Name::new(declaration.name()).type_name();
        let binding = name.clone();
        let local = Identifier::parse(format!("{binding}_value"))?;
        let value = Expression::identifier(binding.clone());
        let wrap = Expression::static_call(
            &class,
            Identifier::known("_fromHandle"),
            [value.clone()].into_iter().collect(),
        );
        let (public_type, wrap) = match presence {
            HandlePresence::Required => (class, wrap),
            HandlePresence::Nullable => (
                class.nullable(),
                value
                    .strict_equal(Expression::integer(0))
                    .conditional(Expression::null(), wrap),
            ),
        };
        Ok(Self {
            class_release: Some(Identifier::parse(declaration.release().name().as_str())?),
            name,
            public_type,
            bindings: vec![Binding {
                name: binding,
                carrier_type: TypeName::number(),
            }],
            setup: vec![Statement::assignment(local.clone(), wrap)],
            argument: Expression::identifier(local),
        })
    }

    fn unsupported(shape: &'static str) -> Error {
        Error::UnsupportedTarget {
            target: "typescript",
            shape,
        }
    }
}
