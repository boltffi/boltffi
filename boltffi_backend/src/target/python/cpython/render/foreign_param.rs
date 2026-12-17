use boltffi_binding::{
    Crossing, DirectValueType, DirectVectorElementType, Native, Param, ReadPlan, native,
};

use crate::{
    bridge::{
        c::{self, Identifier, TypeFragment},
        python_cext::PythonCExtBridgeContract,
    },
    core::{Error, RenderContext, Result},
    target::python::{
        codec::{BorrowedPayload, Marshaling},
        cpython::render::{class, direct, direct_vector, primitive},
        name_style::Name,
    },
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Position {
    Closure,
    Callback,
}

impl Position {
    fn unsupported(self) -> Error {
        Error::UnsupportedTarget {
            target: "python",
            shape: match self {
                Self::Closure => "unsupported closure argument",
                Self::Callback => "unsupported callback method parameter",
            },
        }
    }

    fn abi_mismatch(self) -> Error {
        Error::UnsupportedTarget {
            target: "python",
            shape: match self {
                Self::Closure => "closure argument ABI",
                Self::Callback => "callback method parameter ABI mismatch",
            },
        }
    }

    fn local_name(self, parameter: &Param<Native>) -> Result<Identifier> {
        let text = Name::new(parameter.name()).function_text()?;
        match self {
            Self::Closure => Identifier::escape(text),
            Self::Callback => Identifier::parse(format!("__boltffi_arg_{text}")),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForeignParam {
    pub class_release: Option<Identifier>,
    pub declarations: Vec<c::Statement>,
    pub name: Identifier,
    pub object: Identifier,
    pub expression: c::Expression,
    pub marshaling: Marshaling,
}

impl ForeignParam {
    pub fn arity(parameter: &Param<Native>, position: Position) -> Result<usize> {
        match parameter.crossing().resolved() {
            Crossing::Direct(_) | Crossing::DirectVec { .. } => Ok(1),
            Crossing::Encoded(encoded) => match encoded.shape() {
                native::BufferShape::Span => Ok(1),
                _ => Err(position.unsupported()),
            },
            Crossing::Handle { .. } if position == Position::Callback => Ok(1),
            Crossing::Handle { .. }
            | Crossing::ScalarOption { .. }
            | Crossing::Closure(_)
            | Crossing::Custom { .. } => Err(position.unsupported()),
        }
    }

    pub fn new(
        parameter: &Param<Native>,
        position: Position,
        c_types: &[c::Type],
        bridge: &PythonCExtBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let name = position.local_name(parameter)?;
        let object = Identifier::parse(format!("{name}_object"))?;
        match parameter.crossing().resolved() {
            Crossing::Direct(ty) => {
                Self::direct(position, name, object, ty, c_types, bridge, context)
            }
            Crossing::Encoded(encoded) => match encoded.shape() {
                native::BufferShape::Span => {
                    Self::encoded(position, name, object, encoded.read(), c_types)
                }
                _ => Err(position.unsupported()),
            },
            Crossing::Handle {
                target, carrier, ..
            } if position == Position::Callback => {
                let (boltffi_binding::HandleTarget::Class(class), [ty]) = (target, c_types) else {
                    return Err(position.abi_mismatch());
                };
                let declaration = context.class(*class).ok_or(Error::UnsupportedTarget {
                    target: "python",
                    shape: "callback class without declaration",
                })?;
                let symbols = class::Symbols::new(declaration)?;
                let release = bridge.loaded_function(declaration.release()).ok_or(
                    Error::UnsupportedTarget {
                        target: "python",
                        shape: "callback class release without C bridge symbol",
                    },
                )?;
                Ok(Self {
                    class_release: Some(release.storage_name().clone()),
                    declarations: vec![TypeFragment::declaration(ty, name.as_str())?],
                    expression: c::Expression::call(
                        symbols.boxer()?,
                        c::ArgumentList::from_iter([c::Expression::identifier(name.clone())]),
                    ),
                    name,
                    object,
                    marshaling: Marshaling::direct(Some(primitive::Runtime::native_handle(
                        *carrier,
                    )?)),
                })
            }
            Crossing::DirectVec { element, .. } => {
                Self::direct_vector(position, name, object, element, c_types, bridge, context)
            }
            Crossing::Handle { .. }
            | Crossing::ScalarOption { .. }
            | Crossing::Closure(_)
            | Crossing::Custom { .. } => Err(position.unsupported()),
        }
    }

    fn direct(
        position: Position,
        name: Identifier,
        object: Identifier,
        ty: &DirectValueType,
        c_types: &[c::Type],
        bridge: &PythonCExtBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let [c_type] = c_types else {
            return Err(position.abi_mismatch());
        };
        let direct = direct::NativeSlot::from_direct_value(ty, bridge, context)?;
        Ok(Self {
            class_release: None,
            declarations: vec![TypeFragment::declaration(c_type, name.as_str())?],
            expression: direct.box_expression(name.clone()),
            name,
            object,
            marshaling: Marshaling::direct(direct.primitive()),
        })
    }

    fn encoded(
        position: Position,
        name: Identifier,
        object: Identifier,
        codec: &ReadPlan,
        c_types: &[c::Type],
    ) -> Result<Self> {
        let [span] = c_types else {
            return Err(position.abi_mismatch());
        };
        let span_name = Identifier::parse(format!("{name}_span"))?;
        let payload = BorrowedPayload::read(codec, span_name.clone())?;
        let marshaling = payload.marshaling();
        let expression = payload.expression();
        Ok(Self {
            class_release: None,
            declarations: vec![TypeFragment::declaration(span, span_name.as_str())?],
            name,
            object,
            expression,
            marshaling,
        })
    }

    fn direct_vector(
        position: Position,
        name: Identifier,
        object: Identifier,
        element: &DirectVectorElementType,
        c_types: &[c::Type],
        bridge: &PythonCExtBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let [span] = c_types else {
            return Err(position.abi_mismatch());
        };
        let span_name = Identifier::parse(format!("{name}_span"))?;
        let element = direct_vector::Element::from_element(element, bridge, context)?;
        Ok(Self {
            class_release: None,
            declarations: vec![TypeFragment::declaration(span, span_name.as_str())?],
            name,
            object,
            expression: element.box_span(span_name),
            marshaling: Marshaling::direct_vector(element),
        })
    }
}
