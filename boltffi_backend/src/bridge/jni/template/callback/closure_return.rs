//! Source fields for closures returned by JVM callback methods.
//!
//! When a callback method returns an inline closure, Rust expects one
//! `FfiClosure` value holding the closure call pointer, context, and release
//! pointer. The JVM side returns a handle token, so generated C builds that
//! value from the handle and the registered trampolines.
//!
//! This module prepares that view. The callback contract owns the closure
//! return shape; the template only receives the identifiers it must print.

use crate::bridge::{c::Identifier, jni::CallbackClosureReturn};

pub struct CallbackClosureReturnView {
    pub invoke: Identifier,
    pub release: Identifier,
}

impl CallbackClosureReturnView {
    pub fn from_return(returned: &CallbackClosureReturn) -> Self {
        Self {
            invoke: returned.invoke().clone(),
            release: returned.release().clone(),
        }
    }
}
