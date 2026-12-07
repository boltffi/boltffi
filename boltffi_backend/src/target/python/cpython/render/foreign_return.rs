use boltffi_binding::{Crossing, Encoded, Native, native};

use crate::{
    bridge::{
        c::{self, Expression, Identifier, Literal, TypeFragment},
        python_cext::PythonCExtBridgeContract,
    },
    core::{Error, RenderContext, Result},
    target::python::{
        codec::{Marshaling, OwnedPayload},
        cpython::render::{direct, direct_vector},
    },
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForeignReturn {
    pub value: ReturnValue,
    pub fallible: Option<FallibleReturn>,
    marshaling: Marshaling,
}

impl ForeignReturn {
    pub fn new(
        plan: Option<&Crossing<Native>>,
        error: Option<&Encoded<Native>>,
        c_type: &c::Type,
        bridge: &PythonCExtBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        match (error, c_type) {
            (None, _) => {
                let value = ReturnValue::new(plan, c_type, bridge, context)?;
                Ok(Self {
                    marshaling: value.marshaling.clone(),
                    value,
                    fallible: None,
                })
            }
            (Some(encoded), c::Type::Fallible(success))
                if encoded.shape() == native::BufferShape::Buffer =>
            {
                let value = ReturnValue::new(plan, success, bridge, context)?;
                let error = OwnedPayload::write(encoded.write())?;
                Ok(Self {
                    marshaling: value.marshaling.or(&error.marshaling()),
                    value,
                    fallible: Some(FallibleReturn {
                        c_type: TypeFragment::anonymous(c_type)?,
                        outcome: Identifier::parse("return_fallible")?,
                        error_parser: error.parser().clone(),
                    }),
                })
            }
            _ => Err(Error::UnsupportedTarget {
                target: "python",
                shape: "foreign callable error channel",
            }),
        }
    }

    pub fn local(&self) -> Option<&Identifier> {
        self.fallible
            .as_ref()
            .map(|fallible| &fallible.outcome)
            .or(self.value.value.as_ref())
    }

    pub fn source(&self) -> &'static str {
        match self.fallible {
            Some(_) => "fallible_payload",
            None => "result",
        }
    }

    pub fn marshaling(&self) -> &Marshaling {
        &self.marshaling
    }

    pub fn uses_wire_payload(&self) -> bool {
        self.value.wire || self.fallible.is_some()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FallibleReturn {
    pub c_type: TypeFragment,
    pub outcome: Identifier,
    pub error_parser: Identifier,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReturnValue {
    pub c_type: TypeFragment,
    pub default_value: Expression,
    pub wire: bool,
    parser: Option<Identifier>,
    value: Option<Identifier>,
    marshaling: Marshaling,
}

impl ReturnValue {
    fn new(
        plan: Option<&Crossing<Native>>,
        c_type: &c::Type,
        bridge: &PythonCExtBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        ReturnValueRender {
            c_type,
            bridge,
            context,
        }
        .crossing(plan)
    }

    pub fn has_value(&self) -> bool {
        self.value.is_some()
    }

    pub fn parser(&self) -> &Identifier {
        self.parser.as_ref().expect("returned value has a parser")
    }

    pub fn value(&self) -> &Identifier {
        self.value.as_ref().expect("returned value has a local")
    }
}

struct ReturnValueRender<'render> {
    c_type: &'render c::Type,
    bridge: &'render PythonCExtBridgeContract,
    context: &'render RenderContext<'render, Native>,
}

impl<'render> ReturnValueRender<'render> {
    fn crossing(&self, crossing: Option<&Crossing<Native>>) -> Result<ReturnValue> {
        let Some(crossing) = crossing else {
            return Ok(ReturnValue {
                c_type: TypeFragment::anonymous(self.c_type)?,
                default_value: Expression::literal(Literal::compound_zero()),
                wire: false,
                parser: None,
                value: None,
                marshaling: Marshaling::none(),
            });
        };
        match crossing {
            Crossing::Direct(ty) => self.direct_slot(direct::NativeSlot::from_direct_value(
                ty,
                self.bridge,
                self.context,
            )?),
            Crossing::Encoded(encoded) => {
                if encoded.shape() != native::BufferShape::Buffer {
                    return Self::unsupported();
                }
                let payload = OwnedPayload::write(encoded.write())?;
                self.wire_slot(payload.parser().clone(), payload.marshaling())
            }
            Crossing::ScalarOption { primitive, .. } => {
                self.direct_slot(direct::NativeSlot::from_option(*primitive)?)
            }
            Crossing::DirectVec { element, .. } => {
                let element =
                    direct_vector::Element::from_element(element, self.bridge, self.context)?;
                self.wire_slot(
                    element.vector_encoder().clone(),
                    Marshaling::direct_vector(element),
                )
            }
            Crossing::Handle { .. } | Crossing::Closure(_) => Self::unsupported(),
            Crossing::Custom { representation, .. } => self.crossing(Some(representation)),
        }
    }

    fn direct_slot(&self, direct: direct::NativeSlot) -> Result<ReturnValue> {
        Ok(ReturnValue {
            c_type: self.slot_type()?,
            default_value: direct.default_value().clone(),
            wire: false,
            parser: Some(direct.parser().clone()),
            value: Some(Identifier::parse("return_value")?),
            marshaling: Marshaling::direct(direct.primitive()),
        })
    }

    fn wire_slot(&self, parser: Identifier, marshaling: Marshaling) -> Result<ReturnValue> {
        Ok(ReturnValue {
            c_type: self.slot_type()?,
            default_value: Expression::literal(Literal::compound_zero()),
            wire: true,
            parser: Some(parser),
            value: Some(Identifier::parse("return_value")?),
            marshaling,
        })
    }

    fn slot_type(&self) -> Result<TypeFragment> {
        match self.c_type {
            c::Type::Void => Err(Error::UnsupportedTarget {
                target: "python",
                shape: "foreign return value without a C slot",
            }),
            c_type => TypeFragment::anonymous(c_type),
        }
    }

    fn unsupported() -> Result<ReturnValue> {
        Err(Error::UnsupportedTarget {
            target: "python",
            shape: "unsupported foreign return",
        })
    }
}
