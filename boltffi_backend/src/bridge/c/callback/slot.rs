use boltffi_binding::{MethodDecl, Native, VTableSlot};

use crate::core::Result;

use super::super::{
    ClosureCall, Field, Identifier, Parameter, ParameterKind, Slot, Type, function::Signature,
    names::Names,
};

/// One function pointer field of a callback vtable: a foreign-implemented trait method.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CallbackSlot {
    name: Identifier,
    returns: Type,
    handle: Parameter,
    params: Vec<Parameter>,
    completion: Option<Parameter>,
    returned_closure: Option<ClosureCall>,
}

impl CallbackSlot {
    /// The name of the vtable field holding the function pointer.
    pub fn name(&self) -> &Identifier {
        &self.name
    }

    /// Returns whether the method is async and reports its result through a completion callback instead of returning it.
    pub const fn is_asynchronous(&self) -> bool {
        self.completion.is_some()
    }

    /// The C type the function pointer returns; `void` for async methods.
    pub fn returns(&self) -> &Type {
        &self.returns
    }

    /// The trait method's own parameters, without the leading object handle or the trailing completion.
    pub fn params(&self) -> &[Parameter] {
        &self.params
    }

    /// The completion parameter an async method takes last; `None` for synchronous methods.
    pub fn completion(&self) -> Option<&Parameter> {
        self.completion.as_ref()
    }

    /// The function pointer's C arguments: the object handle, the method's parameters, then the completion if async.
    pub fn slots(&self) -> Vec<Slot> {
        std::iter::once(&self.handle)
            .chain(&self.params)
            .chain(&self.completion)
            .flat_map(Parameter::slots)
            .collect()
    }

    /// The closure signature the method returns, if it returns a closure.
    pub fn returned_closure(&self) -> Option<&ClosureCall> {
        self.returned_closure.as_ref()
    }

    pub(in crate::bridge::c::callback) fn from_method(
        method: &MethodDecl<Native, VTableSlot>,
        names: &Names,
    ) -> Result<Self> {
        let signature = Signature::new(names, Vec::new());
        let callable = method.callable();
        let name = Identifier::escape(method.target().as_str())?;
        let params = signature.params(callable)?;
        let handle = Parameter::new("handle", ParameterKind::Scalar(Type::Uint64))?;
        match callable.is_async() {
            true => Ok(Self {
                name,
                returns: Type::Void,
                handle,
                params,
                completion: Some(Parameter::new(
                    "complete",
                    ParameterKind::CallbackCompletion {
                        payload: signature.completion_payload(callable)?,
                    },
                )?),
                returned_closure: None,
            }),
            false => Ok(Self {
                name,
                returns: signature.return_type(callable)?,
                handle,
                params,
                completion: None,
                returned_closure: signature.returned_closure(callable)?,
            }),
        }
    }

    pub(in crate::bridge::c::callback) fn field(&self) -> Field {
        Field::from_parts(
            self.name.clone(),
            Type::FunctionPointer {
                returns: Box::new(self.returns.clone()),
                params: self.slots().iter().map(|slot| slot.ty().clone()).collect(),
            },
        )
    }
}
