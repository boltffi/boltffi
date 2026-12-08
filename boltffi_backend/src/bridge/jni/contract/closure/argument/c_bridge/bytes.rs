//! C closure byte spans turned into JVM byte-array arguments.
//!
//! A closure call carries encoded arguments through the C bridge as one
//! `FfiSpan` of borrowed bytes. The generated JVM closure method should receive
//! one byte array, not a native span.
//!
//! This module builds the `ClosureBytesArgument` used by both the C trampoline
//! signature and the Java call expression.

use crate::{
    bridge::{c, jni::ClosureBytesArgument},
    core::Result,
};

pub fn from_span(span: &c::Parameter) -> Result<ClosureBytesArgument> {
    ClosureBytesArgument::from_span(span)
}
