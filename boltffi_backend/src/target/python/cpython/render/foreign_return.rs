use boltffi_binding::{
    ClosureReturn, CustomTypeId, DirectValueType, DirectVectorElementType, ErrorChannel, ErrorDecl,
    HandlePresence, HandleTarget, IntoRust, Native, Primitive, ReturnPlan, ReturnPlanRender,
    TypeRef, WritePlan, native,
};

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
        plan: &ReturnPlan<Native, IntoRust>,
        error: &ErrorDecl<Native, IntoRust>,
        c_type: &c::Type,
        bridge: &PythonCExtBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        match (error.channel(), c_type) {
            (ErrorChannel::None, _) => {
                let value = ReturnValue::new(plan, c_type, bridge, context)?;
                Ok(Self {
                    marshaling: value.marshaling.clone(),
                    value,
                    fallible: None,
                })
            }
            (
                ErrorChannel::Encoded {
                    codec,
                    shape: native::BufferShape::Buffer,
                    ..
                },
                c::Type::Fallible(success),
            ) => {
                let value = ReturnValue::new(plan, success, bridge, context)?;
                let error = OwnedPayload::write(codec)?;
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
        plan: &ReturnPlan<Native, IntoRust>,
        c_type: &c::Type,
        bridge: &PythonCExtBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        plan.render_with(&mut ReturnValueRender {
            c_type,
            bridge,
            context,
        })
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

impl<'plan, 'render> ReturnPlanRender<'plan, Native, IntoRust> for ReturnValueRender<'render> {
    type Output = Result<ReturnValue>;

    fn void(&mut self) -> Self::Output {
        Ok(ReturnValue {
            c_type: TypeFragment::anonymous(self.c_type)?,
            default_value: Expression::literal(Literal::compound_zero()),
            wire: false,
            parser: None,
            value: None,
            marshaling: Marshaling::none(),
        })
    }

    fn direct(&mut self, ty: &'plan DirectValueType) -> Self::Output {
        self.direct_slot(direct::NativeSlot::from_direct_value(
            ty,
            self.bridge,
            self.context,
        )?)
    }

    fn encoded(
        &mut self,
        _: &'plan TypeRef,
        codec: &'plan WritePlan,
        shape: native::BufferShape,
    ) -> Self::Output {
        if shape != native::BufferShape::Buffer {
            return Self::unsupported();
        }
        let encoded = OwnedPayload::write(codec)?;
        self.wire_slot(encoded.parser().clone(), encoded.marshaling())
    }

    fn handle(
        &mut self,
        _: &'plan HandleTarget,
        _: native::HandleCarrier,
        _: HandlePresence,
    ) -> Self::Output {
        Self::unsupported()
    }

    fn scalar_option(&mut self, primitive: Primitive) -> Self::Output {
        self.direct_slot(direct::NativeSlot::from_option(primitive)?)
    }

    fn direct_vector(&mut self, element: &'plan DirectVectorElementType) -> Self::Output {
        let element = direct_vector::Element::from_element(element, self.bridge, self.context)?;
        self.wire_slot(
            element.vector_encoder().clone(),
            Marshaling::direct_vector(element),
        )
    }

    fn closure(&mut self, _: &'plan ClosureReturn<Native, IntoRust>) -> Self::Output {
        Self::unsupported()
    }

    fn custom(
        &mut self,
        _: CustomTypeId,
        representation: &'plan ReturnPlan<Native, IntoRust>,
    ) -> Self::Output {
        representation.render_with(self)
    }
}

impl<'render> ReturnValueRender<'render> {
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
