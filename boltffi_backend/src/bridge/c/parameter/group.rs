use crate::core::{Error, Result};

use super::super::C_BRIDGE_CONTRACT;
use super::{
    CallbackCompletionParameter, ClosureParameter, ContinuationParameter,
    DirectVectorSpanParameter, Parameter, ParameterIndex, ParameterRole,
};

/// Source-level parameter group represented by one or more C ABI parameters.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum ParameterGroup {
    /// One source parameter maps to one C ABI parameter.
    Value(ParameterIndex),
    /// One source parameter maps to one `FfiSpan` or `FfiSpanMut` over
    /// direct-vector elements.
    DirectVectorSpan(DirectVectorSpanParameter),
    /// One status output value maps to bridge-owned status storage.
    CompletionStatusOut(ParameterIndex),
    /// One async callback completion maps to callback and context parameters.
    CallbackCompletion(CallbackCompletionParameter),
    /// One poll continuation maps to callback data and a function pointer.
    Continuation(ContinuationParameter),
    /// One closure parameter maps to one `FfiClosure` C ABI parameter.
    Closure(ClosureParameter),
}

impl ParameterGroup {
    /// Builds source-level parameter groups from flat C ABI parameters.
    pub fn from_params(params: &[Parameter]) -> Result<Vec<Self>> {
        let mut index = 0;
        std::iter::from_fn(|| {
            (index < params.len()).then(|| {
                let group = Self::from_param(params, index);
                index += group.as_ref().map_or(1, Self::width);
                group
            })
        })
        .collect()
    }

    fn from_param(params: &[Parameter], index: usize) -> Result<Self> {
        match &params[index].role {
            ParameterRole::Value | ParameterRole::OwnedClass(_) => {
                Ok(Self::Value(ParameterIndex::new(index)))
            }
            ParameterRole::DirectVectorSpan { name, element } => {
                DirectVectorSpanParameter::new(index, name, element).map(Self::DirectVectorSpan)
            }
            ParameterRole::CompletionStatusOut => {
                Ok(Self::CompletionStatusOut(ParameterIndex::new(index)))
            }
            ParameterRole::CallbackCompletionCallback(name) => {
                CallbackCompletionParameter::from_params(params, index, name)
                    .map(Self::CallbackCompletion)
            }
            ParameterRole::CallbackCompletionContext(_) => Err(Error::BrokenBridgeContract {
                bridge: C_BRIDGE_CONTRACT,
                invariant: "callback completion parameter group does not start with callback parameter",
            }),
            ParameterRole::ContinuationData(name) => {
                ContinuationParameter::from_params(params, index, name).map(Self::Continuation)
            }
            ParameterRole::ContinuationCallback(_) => Err(Error::BrokenBridgeContract {
                bridge: C_BRIDGE_CONTRACT,
                invariant: "continuation parameter group does not start with data parameter",
            }),
            ParameterRole::Closure {
                name,
                presence,
                call,
            } => Ok(Self::Closure(ClosureParameter::new(
                name, *presence, index, call,
            ))),
        }
    }

    fn width(&self) -> usize {
        match self {
            Self::Value(_) => 1,
            Self::DirectVectorSpan(_) => 1,
            Self::CompletionStatusOut(_) => 1,
            Self::CallbackCompletion(_) => 2,
            Self::Continuation(_) => 2,
            Self::Closure(_) => 1,
        }
    }
}
