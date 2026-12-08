use boltffi_binding::{ClosureSignature, HandlePresence};

use crate::core::Result;

use super::super::{Identifier, Type};
use super::{Parameter, ParameterGroup, ParameterIndex};

/// The C shape of one closure's call: what it takes after its context
/// pointer and what it returns.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct ClosureCall {
    signature: ClosureSignature,
    carrier: Type,
    call_type: Type,
    parameters: Vec<Parameter>,
    returns: Type,
    parameter_groups: Vec<ParameterGroup>,
}

/// C ABI parameter that carries one closure argument.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct ClosureParameter {
    name: Identifier,
    presence: HandlePresence,
    index: ParameterIndex,
    call: ClosureCall,
}

impl ClosureCall {
    pub(crate) fn new(
        signature: &ClosureSignature,
        parameters: Vec<Parameter>,
        returns: Type,
    ) -> Result<Self> {
        let call_type = Type::FunctionPointer {
            returns: Box::new(returns.clone()),
            params: std::iter::once(Type::MutPointer(Box::new(Type::Void)))
                .chain(parameters.iter().map(|parameter| parameter.ty().clone()))
                .collect(),
        };
        Ok(Self {
            signature: signature.clone(),
            carrier: Type::Closure {
                name: Identifier::escape(signature.as_str())?,
                call: Box::new(call_type.clone()),
            },
            call_type,
            parameter_groups: ParameterGroup::from_params(&parameters)?,
            parameters,
            returns,
        })
    }

    /// Returns the closure invocation signature.
    pub fn signature(&self) -> &ClosureSignature {
        &self.signature
    }

    /// Returns the `FfiClosure_*` type that carries the closure.
    pub fn carrier(&self) -> &Type {
        &self.carrier
    }

    /// Returns the function pointer type that runs the closure.
    pub fn call_type(&self) -> &Type {
        &self.call_type
    }

    /// Returns the C return type of the closure call.
    pub fn returns(&self) -> &Type {
        &self.returns
    }

    /// Returns the C ABI parameter at the given closure-call position.
    pub fn parameter(&self, index: ParameterIndex) -> &Parameter {
        &self.parameters[index.position()]
    }

    /// Returns source-level closure-call parameter groups in declaration order.
    pub fn parameter_groups(&self) -> &[ParameterGroup] {
        &self.parameter_groups
    }
}

impl ClosureParameter {
    pub(in crate::bridge::c::parameter) fn new(
        name: &Identifier,
        presence: HandlePresence,
        index: usize,
        call: &ClosureCall,
    ) -> Self {
        Self {
            name: name.clone(),
            presence,
            index: ParameterIndex::new(index),
            call: call.clone(),
        }
    }

    pub(crate) fn presence(&self) -> HandlePresence {
        self.presence
    }

    /// Returns the source parameter name.
    pub fn name(&self) -> &str {
        self.name.as_str()
    }

    /// Returns the position of the closure parameter.
    pub const fn index(&self) -> ParameterIndex {
        self.index
    }

    /// Returns the call shape of the closure.
    pub fn call(&self) -> &ClosureCall {
        &self.call
    }
}
