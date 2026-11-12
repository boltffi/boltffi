//! Borrowed bytes passed into JVM callback methods.
//!
//! Rust callback payloads that are encoded by the C bridge arrive as borrowed
//! bytes. The JVM callback method receives those bytes as a new `jbyteArray`,
//! because Java cannot safely observe the raw native pointer.
//!
//! This contract keeps the Java argument name beside the original C span
//! parameter. The template uses it to allocate the byte array and clean up
//! local references without re-reading the callback slot shape.

use crate::bridge::c::{Expression, Identifier};

/// Borrowed byte-array argument passed from Rust into a JVM callback method.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct CallbackBytesArgument<'argument> {
    name: &'argument Identifier,
    span: &'argument Identifier,
}

impl<'argument> CallbackBytesArgument<'argument> {
    pub(in crate::bridge::jni::contract::callback) fn new(
        name: &'argument Identifier,
        span: &'argument Identifier,
    ) -> Self {
        Self { name, span }
    }

    /// Returns the local JNI byte-array variable.
    pub fn name(&self) -> &Identifier {
        self.name
    }

    /// Returns the pointer to the borrowed bytes.
    pub fn pointer(&self) -> Expression {
        Expression::member(Expression::identifier(self.span.clone()), "ptr")
    }

    /// Returns the byte length of the borrowed bytes.
    pub fn length(&self) -> Expression {
        Expression::member(Expression::identifier(self.span.clone()), "len")
    }
}
