//! C callback byte spans turned into JVM byte-array arguments.
//!
//! Rust calls a callback vtable with the ABI selected by the C bridge. Encoded
//! callback payloads arrive there as one `FfiSpan` of borrowed bytes, but the
//! generated JVM callback method should see one byte-array argument.
//!
//! This module owns that one translation. It returns the single callback
//! argument used by the JVM method contract. The payload format itself is not
//! decoded here; codec planning already happened before the C bridge contract
//! was built.

use crate::{
    bridge::{
        c::{self, Identifier},
        jni::CallbackCParameter,
    },
    core::Result,
};

use super::super::{CallbackArgument, CallbackArgumentKind};

pub fn from_span(span: &c::Parameter) -> Result<CallbackArgument> {
    Ok(CallbackArgument {
        kind: CallbackArgumentKind::Bytes {
            name: Identifier::parse(format!("__boltffi_{}_bytes", span.name()))?,
            span: CallbackCParameter::from_parameter(span)?,
        },
    })
}
