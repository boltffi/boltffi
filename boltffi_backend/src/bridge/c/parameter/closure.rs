use boltffi_binding::ClosureSignature;

use crate::core::Result;

use super::super::{Identifier, Type};
use super::{Parameter, Slot, slots};

/// The C shape of one closure signature: the `FfiClosure` carrier and the invoke function inside it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClosureCall {
    signature: ClosureSignature,
    carrier: Type,
    call_type: Type,
    parameters: Vec<Parameter>,
    returns: Type,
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
                .chain(slots(&parameters).iter().map(|slot| slot.ty().clone()))
                .collect(),
        };
        Ok(Self {
            signature: signature.clone(),
            carrier: Type::Closure {
                name: Identifier::escape(signature.as_str())?,
                call: Box::new(call_type.clone()),
            },
            call_type,
            parameters,
            returns,
        })
    }

    /// The name shared by every closure with the same parameter and return types.
    pub fn signature(&self) -> &ClosureSignature {
        &self.signature
    }

    /// The `FfiClosure_<signature>` type the closure travels as.
    pub fn carrier(&self) -> &Type {
        &self.carrier
    }

    /// The invoke function's pointer type, context first.
    pub fn call_type(&self) -> &Type {
        &self.call_type
    }

    /// The C type the invoke function returns.
    pub fn returns(&self) -> &Type {
        &self.returns
    }

    /// The invoke function's logical parameters, without the leading context pointer.
    pub fn parameters(&self) -> &[Parameter] {
        &self.parameters
    }

    /// The invoke function's C arguments, without the leading context pointer.
    pub fn slots(&self) -> Vec<Slot> {
        slots(&self.parameters)
    }
}
