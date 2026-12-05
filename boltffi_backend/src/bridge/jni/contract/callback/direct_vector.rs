//! Direct vectors passed into JVM callback methods.
//!
//! Rust supplies a direct vector to a callback as one span whose length counts
//! elements. Java receives that data as a primitive array with a fixed JNI element
//! type. The generated C code must allocate the array, copy the native elements,
//! and pass the Java object to the callback method.
//!
//! This contract stores the names and element type for that operation. It is
//! built from the C callback slot group, so templates do not need to rediscover
//! how the span counts its elements.

use crate::bridge::{
    c::{Expression, Identifier, TypeFragment},
    jni::VectorArray,
};

/// Direct-vector array argument passed from Rust into a JVM callback method.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct CallbackDirectVectorArgument<'argument> {
    array: &'argument Identifier,
    span: &'argument Identifier,
    vector: &'argument VectorArray,
}

impl<'argument> CallbackDirectVectorArgument<'argument> {
    pub(in crate::bridge::jni::contract::callback) fn new(
        array: &'argument Identifier,
        span: &'argument Identifier,
        vector: &'argument VectorArray,
    ) -> Self {
        Self {
            array,
            span,
            vector,
        }
    }

    /// Returns the local JNI array variable.
    pub fn array(&self) -> &Identifier {
        self.array
    }

    /// Returns the pointer to the borrowed elements.
    pub fn pointer(&self) -> Expression {
        Expression::member(Expression::identifier(self.span.clone()), "ptr")
    }

    /// Returns the length of the Java array holding the borrowed elements.
    pub fn length(&self) -> Expression {
        self.vector.length_of(Expression::member(
            Expression::identifier(self.span.clone()),
            "len",
        ))
    }

    /// Returns the JNI array type.
    pub fn array_type(&self) -> TypeFragment {
        self.vector.jni_type().as_array_type_fragment()
    }

    /// Returns the JNI array element type.
    pub fn element_type(&self) -> TypeFragment {
        self.vector.jni_type().as_type_fragment()
    }

    /// Returns the `New*Array` JNI function table member.
    pub fn new_array(&self) -> &'static str {
        self.vector.jni_type().new_array()
    }

    /// Returns the `Set*ArrayRegion` JNI function table member.
    pub fn set_region(&self) -> &'static str {
        self.vector.jni_type().set_array_region()
    }
}
