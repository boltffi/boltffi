use askama::Template as AskamaTemplate;
use boltffi_binding::{Closure, HandlePresence, Native};

use crate::{
    bridge::{
        c::{self, Identifier, TypeFragment},
        python_cext::PythonCExtBridgeContract,
    },
    core::{Error, RenderContext, Result},
    target::python::cpython::render::{direct_vector, primitive},
};

use super::{
    foreign_param::{ForeignParam, Position},
    foreign_return::ForeignReturn,
};

#[derive(AskamaTemplate)]
#[template(path = "target/python/closure.c", escape = "none")]
struct Template {
    invoke: Identifier,
    release: Identifier,
    parser: Identifier,
    carrier: TypeFragment,
    copy_buffer_storage: Identifier,
    params: Vec<ForeignParam>,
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
        parameter: &Closure<Native>,
        c_parameters: &[c::Parameter],
        bridge: &PythonCExtBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let carrier = c_parameters
            .first()
            .and_then(|parameter| parameter.slots().into_iter().next())
            .ok_or(Error::UnsupportedTarget {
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
    params: Vec<ForeignParam>,
    c_return: TypeFragment,
    returned: ForeignReturn,
}

impl Signature {
    fn new(
        parameter: &Closure<Native>,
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
            .map(|parameter| ForeignParam::arity(parameter, Position::Closure))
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
            .map(|(parameter, c_types)| {
                ForeignParam::new(parameter, Position::Closure, c_types, bridge, context)
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            params,
            c_return: TypeFragment::anonymous(returns)?,
            returned: ForeignReturn::new(
                invoke.returns(),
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
            .filter_map(|param| param.marshaling.primitive())
            .chain(self.returned.marshaling().primitive())
            .collect()
    }

    fn direct_vectors(&self) -> Vec<direct_vector::Element> {
        self.params
            .iter()
            .filter_map(|param| param.marshaling.direct_vector_element())
            .chain(self.returned.marshaling().direct_vector_element())
            .collect()
    }

    fn has_string_argument(&self) -> bool {
        self.params
            .iter()
            .any(|param| param.marshaling.has_string())
            || self.returned.marshaling().has_string()
    }

    fn has_bytes_argument(&self) -> bool {
        self.params.iter().any(|param| param.marshaling.has_bytes())
            || self.returned.marshaling().has_bytes()
    }

    fn has_raw_wire_argument(&self) -> bool {
        self.params
            .iter()
            .any(|param| param.marshaling.has_raw_wire())
            || self.returned.marshaling().has_raw_wire()
    }
}
