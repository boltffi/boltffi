//! C callback direct-vector spans turned into JVM primitive arrays.
//!
//! The C bridge passes a direct vector as one `FfiSpan` whose length counts
//! elements. For a JVM callback method, that is one primitive array argument with
//! a concrete JNI array type. The element type and array functions come from
//! the lower C shape, not from looking back at the Rust source type.
//!
//! This module records the Java argument that represents the span. Templates
//! later allocate and fill the array from this contract.

use crate::{
    bridge::{
        c::{self, Identifier},
        jni::{CallbackCParameter, VectorArray},
    },
    core::Result,
};

use super::super::{CallbackArgument, CallbackArgumentKind};

pub fn from_span(
    slot: &c::CallbackSlot,
    vector: &c::DirectVectorSpanParameter,
) -> Result<CallbackArgument> {
    Ok(CallbackArgument {
        kind: CallbackArgumentKind::DirectVector {
            name: Identifier::parse(format!("__boltffi_{}_array", vector.name()))?,
            span: CallbackCParameter::from_parameter(slot.parameter(vector.span()))?,
            array: VectorArray::of(vector.element())?,
        },
    })
}
