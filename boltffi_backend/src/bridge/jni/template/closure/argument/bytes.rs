//! Source fields for encoded byte arguments in closure calls.
//!
//! Rust-to-JVM closure calls carry encoded payloads as one `FfiSpan` C
//! parameter. The JVM method receives one `jbyteArray`, so generated C needs a
//! local buffer name, the span's pointer, and its byte length.
//!
//! This module prepares that byte-array view from the closure contract. Encoding
//! has already been planned by the binding IR and C bridge.

use crate::bridge::{
    c::{Expression, Identifier},
    jni::ClosureBytesArgument,
};

pub struct ClosureBytesArgumentView {
    pub name: Identifier,
    pub pointer: Expression,
    pub length: Expression,
    pub buffer: Identifier,
}

impl ClosureBytesArgumentView {
    pub fn from_argument(argument: &ClosureBytesArgument) -> Self {
        Self {
            name: argument.name().clone(),
            pointer: argument.pointer(),
            length: argument.length(),
            buffer: argument.buffer().clone(),
        }
    }
}
