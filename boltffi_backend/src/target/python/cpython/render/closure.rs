use askama::Template as AskamaTemplate;
use boltffi_binding::{
    ClosureParameter, CustomTypeId, DirectValueType, DirectVectorElementType, HandlePresence,
    HandleTarget, IntoRust, Native, OutOfRust, OutgoingParam, ParamDecl, ParamPlan,
    ParamPlanRender, Primitive, ReadPlan, TypeRef, native,
};

use crate::{
    bridge::{
        c::{self, Identifier, TypeFragment},
        python_cext::PythonCExtBridgeContract,
    },
    core::{Error, RenderContext, Result},
    target::python::{
        codec::{BorrowedPayload, Marshaling},
        cpython::render::{direct, direct_vector, primitive},
        name_style::Name,
    },
};

use super::foreign_return::ForeignReturn;

#[derive(AskamaTemplate)]
#[template(path = "target/python/closure.c", escape = "none")]
struct Template {
    invoke: Identifier,
    release: Identifier,
    parser: Identifier,
    carrier: TypeFragment,
    copy_buffer_storage: Identifier,
    params: Vec<Argument>,
    c_return: TypeFragment,
    returned: ForeignReturn,
    wire_payload: bool,
    nullable: bool,
}

pub struct Parameter {
    carrier_declaration: c::Statement,
    carrier: Identifier,
    parser: Identifier,
    release_needed: Identifier,
    source: String,
    primitives: Vec<primitive::Runtime>,
    direct_vectors: Vec<direct_vector::Element>,
    string_argument: bool,
    bytes_argument: bool,
    raw_wire_argument: bool,
}

impl Parameter {
    pub fn new(
        owner: &str,
        index: usize,
        name: Identifier,
        parameter: &ClosureParameter<Native, IntoRust>,
        c_parameters: &[c::Parameter],
        bridge: &PythonCExtBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let carrier = c_parameters.first().ok_or(Error::UnsupportedTarget {
            target: "python",
            shape: "closure parameter ABI",
        })?;
        let signature = Signature::new(parameter, carrier.ty(), bridge, context)?;
        let prefix = Identifier::escape(format!("{owner}_{index}_{name}"))?;
        let invoke = Identifier::parse(format!("boltffi_python_closure_{prefix}_invoke"))?;
        let release = Identifier::parse(format!("boltffi_python_closure_{prefix}_release"))?;
        let parser = Identifier::parse(format!("boltffi_python_parse_closure_{prefix}"))?;
        let carrier_name = Identifier::parse(carrier.name())?;
        let release_needed = Identifier::escape(format!("{name}_release_needed"))?;
        let copy_buffer_storage = Self::copy_buffer_storage(bridge)?;
        let source = Template {
            invoke,
            release,
            parser: parser.clone(),
            carrier: TypeFragment::anonymous(carrier.ty())?,
            copy_buffer_storage,
            wire_payload: signature.returned.uses_wire_payload(),
            nullable: parameter.presence() == HandlePresence::Nullable,
            params: signature.params.clone(),
            c_return: signature.c_return.clone(),
            returned: signature.returned.clone(),
        }
        .render()?;
        Ok(Self {
            carrier_declaration: TypeFragment::declaration(carrier.ty(), carrier_name.as_str())?,
            carrier: carrier_name,
            parser,
            release_needed,
            source,
            primitives: signature.primitives(),
            direct_vectors: signature.direct_vectors(),
            string_argument: signature.has_string_argument(),
            bytes_argument: signature.has_bytes_argument(),
            raw_wire_argument: signature.has_raw_wire_argument(),
        })
    }

    pub fn carrier_declaration(&self) -> &c::Statement {
        &self.carrier_declaration
    }

    pub fn carrier(&self) -> &Identifier {
        &self.carrier
    }

    pub fn declaration(&self) -> &str {
        &self.source
    }

    pub fn parser(&self) -> &Identifier {
        &self.parser
    }

    pub fn release_needed(&self) -> &Identifier {
        &self.release_needed
    }

    pub fn primitives(&self) -> impl Iterator<Item = primitive::Runtime> + '_ {
        self.primitives.iter().copied()
    }

    pub fn direct_vector_elements(&self) -> impl Iterator<Item = direct_vector::Element> + '_ {
        self.direct_vectors.iter().cloned()
    }

    pub fn has_string_argument(&self) -> bool {
        self.string_argument
    }

    pub fn has_bytes_argument(&self) -> bool {
        self.bytes_argument
    }

    pub fn has_raw_wire_argument(&self) -> bool {
        self.raw_wire_argument
    }

    fn copy_buffer_storage(bridge: &PythonCExtBridgeContract) -> Result<Identifier> {
        Ok(bridge.buffer_from_bytes()?.storage_name().clone())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Signature {
    params: Vec<Argument>,
    c_return: TypeFragment,
    returned: ForeignReturn,
}

impl Signature {
    fn new(
        parameter: &ClosureParameter<Native, IntoRust>,
        carrier: &c::Type,
        bridge: &PythonCExtBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let c::Type::Closure { call, .. } = carrier else {
            return Err(Error::UnsupportedTarget {
                target: "python",
                shape: "closure parameter ABI",
            });
        };
        let c::Type::FunctionPointer {
            returns,
            params: call_params,
        } = call.as_ref()
        else {
            return Err(Error::UnsupportedTarget {
                target: "python",
                shape: "closure call ABI",
            });
        };
        let invoke = parameter.invoke();
        let arity = invoke
            .params()
            .iter()
            .map(Argument::arity)
            .collect::<Result<Vec<_>>>()?;
        let value_count = arity.iter().sum::<usize>();
        let value_start = 1;
        if call_params.len() != value_start + value_count {
            return Err(Error::UnsupportedTarget {
                target: "python",
                shape: "closure invoke ABI",
            });
        }
        let param_types = arity
            .iter()
            .scan(value_start, |offset, count| {
                let start = *offset;
                *offset += *count;
                Some(&call_params[start..*offset])
            })
            .collect::<Vec<_>>();
        let params = invoke
            .params()
            .iter()
            .zip(param_types)
            .map(|(parameter, c_types)| Argument::new(parameter, c_types, bridge, context))
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            params,
            c_return: TypeFragment::anonymous(returns)?,
            returned: ForeignReturn::new(
                invoke.returns().plan(),
                invoke.error(),
                returns,
                bridge,
                context,
            )?,
        })
    }

    fn primitives(&self) -> Vec<primitive::Runtime> {
        self.params
            .iter()
            .filter_map(Argument::primitive)
            .chain(self.returned.marshaling().primitive())
            .collect()
    }

    fn direct_vectors(&self) -> Vec<direct_vector::Element> {
        self.params
            .iter()
            .filter_map(Argument::direct_vector_element)
            .chain(self.returned.marshaling().direct_vector_element())
            .collect()
    }

    fn has_string_argument(&self) -> bool {
        self.params.iter().any(Argument::has_string) || self.returned.marshaling().has_string()
    }

    fn has_bytes_argument(&self) -> bool {
        self.params.iter().any(Argument::has_bytes) || self.returned.marshaling().has_bytes()
    }

    fn has_raw_wire_argument(&self) -> bool {
        self.params.iter().any(Argument::has_raw_wire) || self.returned.marshaling().has_raw_wire()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Argument {
    declarations: Vec<c::Statement>,
    object: Identifier,
    expression: c::Expression,
    marshaling: Marshaling,
}

impl Argument {
    fn arity(parameter: &ParamDecl<Native, OutOfRust>) -> Result<usize> {
        match parameter.payload() {
            OutgoingParam::Value(plan) => plan.render_with(&mut ClosureArgumentArity),
            OutgoingParam::Closure(_) => Err(Error::UnsupportedTarget {
                target: "python",
                shape: "unknown closure argument",
            }),
        }
    }

    fn new(
        parameter: &ParamDecl<Native, OutOfRust>,
        c_types: &[c::Type],
        bridge: &PythonCExtBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let name = Identifier::escape(Name::new(parameter.name()).function_text()?)?;
        let object = Identifier::parse(format!("{name}_object"))?;
        match parameter.payload() {
            OutgoingParam::Value(plan) => plan.render_with(&mut ClosureArgumentValue {
                name,
                object,
                c_types: c_types.to_vec(),
                bridge,
                context,
            }),
            OutgoingParam::Closure(_) => Err(Error::UnsupportedTarget {
                target: "python",
                shape: "unsupported closure argument",
            }),
        }
    }

    fn primitive(&self) -> Option<primitive::Runtime> {
        self.marshaling.primitive()
    }

    fn direct_vector_element(&self) -> Option<direct_vector::Element> {
        self.marshaling.direct_vector_element()
    }

    fn has_string(&self) -> bool {
        self.marshaling.has_string()
    }

    fn has_bytes(&self) -> bool {
        self.marshaling.has_bytes()
    }

    fn has_raw_wire(&self) -> bool {
        self.marshaling.has_raw_wire()
    }

    fn direct(
        name: Identifier,
        object: Identifier,
        ty: &DirectValueType,
        c_types: &[c::Type],
        bridge: &PythonCExtBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let [c_type] = c_types else {
            return Err(Error::UnsupportedTarget {
                target: "python",
                shape: "closure direct argument ABI",
            });
        };
        let direct = direct::NativeSlot::from_direct_value(ty, bridge, context)?;
        Ok(Self {
            declarations: vec![TypeFragment::declaration(c_type, name.as_str())?],
            object,
            expression: direct.box_expression(name),
            marshaling: Marshaling::direct(direct.primitive()),
        })
    }

    fn encoded(
        name: Identifier,
        object: Identifier,
        codec: &ReadPlan,
        c_types: &[c::Type],
    ) -> Result<Self> {
        let [span] = c_types else {
            return Err(Error::UnsupportedTarget {
                target: "python",
                shape: "closure encoded argument ABI",
            });
        };
        let span_name = Identifier::parse(format!("{name}_span"))?;
        let payload = BorrowedPayload::read(codec, span_name.clone())?;
        let marshaling = payload.marshaling();
        let expression = payload.expression();
        Ok(Self {
            declarations: vec![TypeFragment::declaration(span, span_name.as_str())?],
            object,
            expression,
            marshaling,
        })
    }

    fn direct_vector(
        name: Identifier,
        object: Identifier,
        element: &DirectVectorElementType,
        c_types: &[c::Type],
        bridge: &PythonCExtBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let [span] = c_types else {
            return Err(Error::UnsupportedTarget {
                target: "python",
                shape: "closure vector argument ABI",
            });
        };
        let span_name = Identifier::parse(format!("{name}_span"))?;
        let element = direct_vector::Element::from_element(element, bridge, context)?;
        Ok(Self {
            declarations: vec![TypeFragment::declaration(span, span_name.as_str())?],
            object,
            expression: element.box_span(span_name),
            marshaling: Marshaling::direct_vector(element),
        })
    }
}

struct ClosureArgumentArity;

impl<'plan> ParamPlanRender<'plan, Native, OutOfRust> for ClosureArgumentArity {
    type Output = Result<usize>;

    fn direct(&mut self, _: &DirectValueType, _: ()) -> Self::Output {
        Ok(1)
    }

    fn encoded(
        &mut self,
        _: &TypeRef,
        _: &ReadPlan,
        shape: native::BufferShape,
        _: (),
    ) -> Self::Output {
        match shape {
            native::BufferShape::Span => Ok(1),
            _ => Err(Error::UnsupportedTarget {
                target: "python",
                shape: "unsupported closure argument",
            }),
        }
    }

    fn handle(
        &mut self,
        _: &HandleTarget,
        _: native::HandleCarrier,
        _: HandlePresence,
        _: (),
    ) -> Self::Output {
        Err(Error::UnsupportedTarget {
            target: "python",
            shape: "unsupported closure argument",
        })
    }

    fn scalar_option(&mut self, _: Primitive) -> Self::Output {
        Err(Error::UnsupportedTarget {
            target: "python",
            shape: "unsupported closure argument",
        })
    }

    fn direct_vector(
        &mut self,
        _: &DirectVectorElementType,
        _: native::BufferShape,
        _: (),
    ) -> Self::Output {
        Ok(1)
    }

    fn custom(
        &mut self,
        _: CustomTypeId,
        representation: &'plan ParamPlan<Native, OutOfRust>,
    ) -> Self::Output {
        representation.render_with(self)
    }
}

struct ClosureArgumentValue<'render> {
    name: Identifier,
    object: Identifier,
    c_types: Vec<c::Type>,
    bridge: &'render PythonCExtBridgeContract,
    context: &'render RenderContext<'render, Native>,
}

impl<'plan, 'render> ParamPlanRender<'plan, Native, OutOfRust> for ClosureArgumentValue<'render> {
    type Output = Result<Argument>;

    fn direct(&mut self, ty: &DirectValueType, _: ()) -> Self::Output {
        Argument::direct(
            self.name.clone(),
            self.object.clone(),
            ty,
            &self.c_types,
            self.bridge,
            self.context,
        )
    }

    fn encoded(
        &mut self,
        _: &TypeRef,
        codec: &ReadPlan,
        shape: native::BufferShape,
        _: (),
    ) -> Self::Output {
        match shape {
            native::BufferShape::Span => {
                Argument::encoded(self.name.clone(), self.object.clone(), codec, &self.c_types)
            }
            _ => Err(Error::UnsupportedTarget {
                target: "python",
                shape: "unsupported closure argument",
            }),
        }
    }

    fn handle(
        &mut self,
        _: &HandleTarget,
        _: native::HandleCarrier,
        _: HandlePresence,
        _: (),
    ) -> Self::Output {
        Err(Error::UnsupportedTarget {
            target: "python",
            shape: "unsupported closure argument",
        })
    }

    fn scalar_option(&mut self, _: Primitive) -> Self::Output {
        Err(Error::UnsupportedTarget {
            target: "python",
            shape: "unsupported closure argument",
        })
    }

    fn direct_vector(
        &mut self,
        element: &DirectVectorElementType,
        _: native::BufferShape,
        _: (),
    ) -> Self::Output {
        Argument::direct_vector(
            self.name.clone(),
            self.object.clone(),
            element,
            &self.c_types,
            self.bridge,
            self.context,
        )
    }

    fn custom(
        &mut self,
        _: CustomTypeId,
        representation: &'plan ParamPlan<Native, OutOfRust>,
    ) -> Self::Output {
        representation.render_with(self)
    }
}
