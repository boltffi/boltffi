//! C closure direct-vector spans turned into JVM primitive arrays.
//!
//! Direct-vector closure arguments cross the C ABI as one span whose length
//! counts elements. The JVM closure method receives a primitive array with a
//! matching JNI element type.
//!
//! This module records the direct-vector argument contract shared by
//! Rust-to-Java closure calls and Java-to-Rust closure-handle calls.

use crate::{
    bridge::{c, jni::ClosureDirectVectorArgument},
    core::Result,
};

pub fn from_span(
    call: &c::ClosureCall,
    vector: &c::DirectVectorSpanParameter,
) -> Result<ClosureDirectVectorArgument> {
    ClosureDirectVectorArgument::from_span(call.parameter(vector.span()), vector)
}
