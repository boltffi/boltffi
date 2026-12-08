//! C callback closure groups turned into JVM closure handles.
//!
//! Rust can pass an inline closure while invoking a callback implemented on the
//! JVM side. The C callback slot carries that closure as one `FfiClosure_*`
//! value, which Java should not receive as raw ABI pieces.
//!
//! This module connects the closure parameter to its registered closure
//! signature. The output is one callback argument that templates can expose as
//! a JVM handle token.

use crate::{
    bridge::{
        c::{self, Identifier},
        jni::{CallbackCParameter, ClosureRegistration},
    },
    core::{Error, Result},
};

use super::super::{CallbackArgument, CallbackArgumentKind};

use crate::bridge::jni::JNI_BRIDGE;

pub fn from_group(
    slot: &c::CallbackSlot,
    closure: &c::ClosureParameter,
    registrations: &[ClosureRegistration],
) -> Result<CallbackArgument> {
    let registration = registrations
        .iter()
        .find(|registration| registration.signature() == closure.call().signature())
        .ok_or(Error::BrokenBridgeContract {
            bridge: JNI_BRIDGE,
            invariant: "callback closure parameter has no JNI closure registration",
        })?;
    let handle = registration
        .callback_handle()
        .ok_or(Error::BrokenBridgeContract {
            bridge: JNI_BRIDGE,
            invariant: "callback closure parameter has no JNI closure handle",
        })?;

    Ok(CallbackArgument {
        kind: CallbackArgumentKind::Closure {
            handle: Identifier::parse(format!("__boltffi_{}_handle", closure.name()))?,
            closure: CallbackCParameter::from_parameter(slot.parameter(closure.index()))?,
            handle_new: handle.new_function().clone(),
            handle_release: handle.release_function().clone(),
        },
    })
}
