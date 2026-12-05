//! Direct-vector arguments for closure calls crossing the JNI bridge.
//!
//! Closure signatures are shared in both directions. When Rust calls a
//! JVM-owned closure, the C trampoline receives one span of elements and
//! builds a Java primitive array. When Java calls a Rust-owned closure handle,
//! the native method receives a Java primitive array and forwards it to the C
//! closure call as one span.
//!
//! This module keeps both halves tied to one argument contract. The JNI element
//! type, C pointer cast, Java array type, and small-array stack-copy policy are
//! selected once from the C direct-vector span and then reused by both template
//! paths.

use crate::{
    bridge::{
        c::{self, Expression, Identifier, TypeFragment},
        jni::{ClosureCParameter, DirectVectorStackCopy, VectorArray},
    },
    core::Result,
};

/// A closure direct-vector argument with both Java-array and C pointer shapes.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct ClosureDirectVectorArgument {
    name: Identifier,
    span: ClosureCParameter,
    pointer_local: Identifier,
    length_local: Identifier,
    array: VectorArray,
    stack_copy: Option<DirectVectorStackCopy>,
}

impl ClosureDirectVectorArgument {
    pub(in crate::bridge::jni::contract::closure) fn from_span(
        span: &c::Parameter,
        vector: &c::DirectVectorSpanParameter,
    ) -> Result<Self> {
        let array = VectorArray::of(vector.element())?;
        Ok(Self {
            span: ClosureCParameter::from_parameter(span)?,
            pointer_local: Identifier::parse(format!("__boltffi_{}_ptr", vector.name()))?,
            length_local: Identifier::parse(format!("__boltffi_{}_len", vector.name()))?,
            stack_copy: array.stack_copy(),
            array,
            name: Identifier::parse(format!("__boltffi_{}_array", vector.name()))?,
        })
    }

    /// Returns the Java array argument name.
    pub fn name(&self) -> &Identifier {
        &self.name
    }

    /// Returns the pointer to the elements Rust lent.
    pub fn pointer(&self) -> Expression {
        Expression::member(Expression::identifier(self.span.name().clone()), "ptr")
    }

    /// Returns the length of the Java array holding the elements Rust lent.
    pub fn length(&self) -> Expression {
        self.array.length_of(Expression::member(
            Expression::identifier(self.span.name().clone()),
            "len",
        ))
    }

    /// Returns the local Java array element pointer.
    pub fn pointer_local(&self) -> &Identifier {
        &self.pointer_local
    }

    /// Returns the local Java array length.
    pub fn length_local(&self) -> &Identifier {
        &self.length_local
    }

    /// Returns the JNI array type.
    pub fn array_type(&self) -> TypeFragment {
        self.array.jni_type().as_array_type_fragment()
    }

    /// Returns the JNI array element type.
    pub fn element_type(&self) -> TypeFragment {
        self.array.jni_type().as_type_fragment()
    }

    /// Returns the `New*Array` JNI function table member.
    pub fn new_array(&self) -> &'static str {
        self.array.jni_type().new_array()
    }

    /// Returns the `Set*ArrayRegion` JNI function table member.
    pub fn set_region(&self) -> &'static str {
        self.array.jni_type().set_array_region()
    }

    /// Returns the `Get*ArrayElements` JNI function table member.
    pub fn getter(&self) -> &'static str {
        self.array.jni_type().array_elements_getter()
    }

    /// Returns the `Release*ArrayElements` JNI function table member.
    pub fn releaser(&self) -> &'static str {
        self.array.jni_type().array_elements_releaser()
    }

    /// Returns the stack-copy path for small primitive arrays.
    pub fn stack_copy(&self) -> Option<&DirectVectorStackCopy> {
        self.stack_copy.as_ref()
    }

    /// Returns the C parameters accepted by the closure call trampoline.
    pub fn c_parameters(&self) -> Vec<ClosureCParameter> {
        vec![self.span.clone()]
    }

    /// Returns the C parameters accepted by the Rust-owned closure handle entrypoint.
    pub fn handle_parameters(&self) -> Vec<ClosureCParameter> {
        vec![ClosureCParameter::new(self.name.clone(), self.array_type())]
    }

    /// Returns the expressions passed to the static JVM closure method.
    pub fn jvm_arguments(&self) -> Vec<Expression> {
        vec![Expression::identifier(self.name.clone())]
    }

    /// Returns the expressions passed into the Rust closure call function.
    pub fn rust_arguments(&self) -> Vec<Expression> {
        let length = Expression::cast(
            TypeFragment::new("uintptr_t"),
            Expression::identifier(self.length_local.clone()),
        );
        vec![Expression::span(
            Expression::cast(
                TypeFragment::new("const uint8_t *"),
                Expression::identifier(self.pointer_local.clone()),
            ),
            self.array.count_in(length),
        )]
    }

    /// Returns the JNI method descriptor segment for this argument.
    pub fn jni_signature(&self) -> &'static str {
        self.array.jni_type().array_signature()
    }
}
