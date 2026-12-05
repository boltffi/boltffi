//! C closure parameter groups as JVM closure arguments.
//!
//! Closure signatures are described by the C bridge as grouped parameters:
//! scalars, borrowed bytes, direct vectors and nested closures. The JVM method
//! should receive the Java shape of each group.
//!
//! This module translates those groups into typed closure arguments.

mod bytes;
mod direct_vector;
mod nested_closure;
mod scalar;

use crate::{
    bridge::{c, jni::JvmClassPath},
    core::{Error, Result},
};

use super::{ClosureArgument, ClosureArgumentKind};

use crate::bridge::jni::JNI_BRIDGE;

impl ClosureArgument {
    /// Builds a closure-call argument from one group of a closure call.
    pub fn from_call_group(
        class: &JvmClassPath,
        call: &c::ClosureCall,
        group: &c::ParameterGroup,
    ) -> Result<Self> {
        match group {
            c::ParameterGroup::Value(index) => {
                let parameter = call.parameter(*index);
                let kind = match parameter.ty() {
                    c::Type::DirectRecord(_) => ClosureArgumentKind::Record(
                        super::ClosureRecordArgument::from_parameter(parameter)?,
                    ),
                    c::Type::Option(_) => ClosureArgumentKind::Option(
                        super::ClosureOptionArgument::from_parameter(parameter)?,
                    ),
                    c::Type::Span => ClosureArgumentKind::Bytes(bytes::from_span(parameter)?),
                    _ => ClosureArgumentKind::Scalar(scalar::from_index(call, *index)?),
                };
                Ok(Self { kind })
            }
            c::ParameterGroup::DirectVectorSpan(vector) => Ok(Self {
                kind: ClosureArgumentKind::DirectVector(direct_vector::from_span(call, vector)?),
            }),
            c::ParameterGroup::CompletionStatusOut(_) => Err(Error::BrokenBridgeContract {
                bridge: JNI_BRIDGE,
                invariant: "closure call argument cannot be a status out-pointer",
            }),
            c::ParameterGroup::CallbackCompletion(_) => Err(Error::BrokenBridgeContract {
                bridge: JNI_BRIDGE,
                invariant: "closure call argument cannot be an async callback completion",
            }),
            c::ParameterGroup::Continuation(_) => Err(Error::BrokenBridgeContract {
                bridge: JNI_BRIDGE,
                invariant: "closure call argument cannot be a poll continuation",
            }),
            c::ParameterGroup::Closure(nested) => Ok(Self {
                kind: ClosureArgumentKind::Closure(nested_closure::from_group(
                    class, call, nested,
                )?),
            }),
        }
    }
}
