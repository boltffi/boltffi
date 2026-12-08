//! Encoded arguments passed into JVM-owned closures.
//!
//! Rust calls a JVM-owned closure through a generated C trampoline. Encoded
//! arguments reach that trampoline as one `FfiSpan`, while the JVM closure
//! method expects one byte-array argument.
//!
//! This module keeps the byte-array argument and its backing C span
//! together. It does not interpret the encoded payload; the closure registration
//! already came from the binding and C bridge plans.

use crate::{
    bridge::c::{self, Expression, Identifier, TypeFragment},
    core::Result,
};

use super::ClosureCParameter;

/// Encoded inline-closure argument crossing the JNI bridge as a Java byte array.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct ClosureBytesArgument {
    name: Identifier,
    span: ClosureCParameter,
    buffer: Identifier,
}

impl ClosureBytesArgument {
    pub(in crate::bridge::jni::contract::closure) fn from_span(
        span: &c::Parameter,
    ) -> Result<Self> {
        Ok(Self {
            name: Identifier::parse(format!("__boltffi_{}_bytes", span.name()))?,
            buffer: Identifier::parse(format!("__boltffi_{}_buffer", span.name()))?,
            span: ClosureCParameter::from_parameter(span)?,
        })
    }

    /// Returns the Java byte-array local variable name.
    pub fn name(&self) -> &Identifier {
        &self.name
    }

    /// Returns the pointer to the bytes Rust lent.
    pub fn pointer(&self) -> Expression {
        Expression::member(Expression::identifier(self.span.name().clone()), "ptr")
    }

    /// Returns the byte length of the bytes Rust lent.
    pub fn length(&self) -> Expression {
        Expression::member(Expression::identifier(self.span.name().clone()), "len")
    }

    /// Returns the owned buffer local variable name.
    pub fn buffer(&self) -> &Identifier {
        &self.buffer
    }

    /// Returns the C parameters accepted by the closure call trampoline.
    pub fn c_parameters(&self) -> Vec<ClosureCParameter> {
        vec![self.span.clone()]
    }

    /// Returns the C parameters accepted by the Rust-owned closure handle entrypoint.
    pub fn handle_parameters(&self) -> Vec<ClosureCParameter> {
        vec![ClosureCParameter::new(
            self.name.clone(),
            TypeFragment::new("jbyteArray"),
        )]
    }

    /// Returns the expressions passed to the static JVM closure method.
    pub fn jvm_arguments(&self) -> Vec<Expression> {
        vec![Expression::identifier(self.name.clone())]
    }

    /// Returns the expressions passed into the Rust closure call function.
    pub fn rust_arguments(&self) -> Vec<Expression> {
        let buffer = Expression::identifier(self.buffer.clone());
        vec![Expression::span(
            Expression::member(buffer.clone(), "ptr"),
            Expression::member(buffer, "len"),
        )]
    }

    /// Returns the JNI method descriptor segment for this argument.
    pub const fn jni_signature(&self) -> &'static str {
        "[B"
    }
}
