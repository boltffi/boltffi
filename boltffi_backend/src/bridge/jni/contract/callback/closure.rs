//! Rust-owned closures passed into JVM callback methods.
//!
//! Callback trait methods can receive inline closure parameters. Native code
//! owns the `FfiClosure_*` value, but the JVM method should receive one handle
//! token that can be called or released through generated native methods.
//!
//! This contract ties that JVM handle to the native closure pieces and the
//! registered closure signature. It lets callback templates expose closures to
//! Java without creating a callback-specific closure model.

use crate::bridge::c::Identifier;

/// Rust-owned closure argument passed from Rust into a JVM callback method.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct CallbackClosureArgument<'argument> {
    handle: &'argument Identifier,
    closure: &'argument Identifier,
    handle_new: &'argument Identifier,
    handle_release: &'argument Identifier,
}

impl<'argument> CallbackClosureArgument<'argument> {
    pub(in crate::bridge::jni::contract::callback) fn new(
        handle: &'argument Identifier,
        closure: &'argument Identifier,
        handle_new: &'argument Identifier,
        handle_release: &'argument Identifier,
    ) -> Self {
        Self {
            handle,
            closure,
            handle_new,
            handle_release,
        }
    }

    /// Returns the local JVM closure-handle token.
    pub fn handle(&self) -> &Identifier {
        self.handle
    }

    /// Returns the `FfiClosure_*` parameter.
    pub fn closure(&self) -> &Identifier {
        self.closure
    }

    /// Returns the helper that stores this closure behind a JNI handle.
    pub fn handle_new(&self) -> &Identifier {
        self.handle_new
    }

    /// Returns the helper that releases this closure handle.
    pub fn handle_release(&self) -> &Identifier {
        self.handle_release
    }
}
