mod callback_completion;
mod closure;
mod continuation;
mod direct_vector;
mod group;

use crate::core::Result;

use boltffi_binding::HandlePresence;

use super::{Identifier, Type};

pub use callback_completion::CallbackCompletionParameter;
pub use closure::{ClosureCall, ClosureParameter};
pub use continuation::ContinuationParameter;
pub use direct_vector::DirectVectorSpanParameter;
pub use group::ParameterGroup;

/// A C function parameter.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct Parameter {
    name: Identifier,
    ty: Type,
    role: ParameterRole,
}

/// Position of a C ABI parameter in a function declaration.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[non_exhaustive]
pub struct ParameterIndex {
    index: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum ParameterRole {
    Value,
    OwnedClass(Identifier),
    DirectVectorSpan {
        name: Identifier,
        element: Type,
    },
    CompletionStatusOut,
    CallbackCompletionCallback(Identifier),
    CallbackCompletionContext(Identifier),
    ContinuationData(Identifier),
    ContinuationCallback(Identifier),
    Closure {
        name: Identifier,
        presence: HandlePresence,
        call: Box<ClosureCall>,
    },
}

impl Parameter {
    /// Creates a value C ABI parameter.
    pub fn new(name: impl Into<String>, ty: Type) -> Result<Self> {
        Self::with_role(name, ty, ParameterRole::Value)
    }

    pub(crate) fn owned_class(
        name: impl Into<String>,
        ty: Type,
        release: Identifier,
    ) -> Result<Self> {
        Self::with_role(name, ty, ParameterRole::OwnedClass(release))
    }

    pub(crate) fn class_release(&self) -> Option<&Identifier> {
        match &self.role {
            ParameterRole::OwnedClass(release) => Some(release),
            _ => None,
        }
    }

    /// Creates a direct vector lent as one span holding the elements and
    /// how many there are: `FfiSpan` when Rust reads the elements,
    /// `FfiSpanMut` when it writes into them.
    pub fn direct_vector_span(name: &str, span: Type, element: Type) -> Result<Self> {
        Self::with_role(
            name,
            span,
            ParameterRole::DirectVectorSpan {
                name: Identifier::escape(name)?,
                element,
            },
        )
    }

    /// Creates caller-owned status storage.
    pub fn completion_status_out(name: &str) -> Result<Self> {
        Self::with_role(
            name,
            Type::MutPointer(Box::new(Type::Status)),
            ParameterRole::CompletionStatusOut,
        )
    }

    /// Creates the callback function pointer in an async callback completion group.
    pub fn callback_completion(name: &str, ty: Type) -> Result<Self> {
        Self::with_role(
            name,
            ty,
            ParameterRole::CallbackCompletionCallback(Identifier::escape(name)?),
        )
    }

    /// Creates the context pointer in an async callback completion group.
    pub fn callback_completion_context(name: &str) -> Result<Self> {
        Self::with_role(
            format!("{name}_context"),
            Type::MutPointer(Box::new(Type::Void)),
            ParameterRole::CallbackCompletionContext(Identifier::escape(name)?),
        )
    }

    /// Creates the data half of a poll continuation C ABI parameter group.
    pub fn continuation_data(name: &str) -> Result<Self> {
        Self::with_role(
            format!("{name}_data"),
            Type::Uint64,
            ParameterRole::ContinuationData(Identifier::escape(name)?),
        )
    }

    /// Creates the function pointer half of a poll continuation C ABI parameter group.
    pub fn continuation_callback(name: &str, result: Type) -> Result<Self> {
        Self::with_role(
            name,
            Type::FunctionPointer {
                returns: Box::new(Type::Void),
                params: vec![Type::Uint64, result],
            },
            ParameterRole::ContinuationCallback(Identifier::escape(name)?),
        )
    }

    /// Creates the parameter that carries one closure.
    pub fn closure(name: &str, presence: HandlePresence, call: ClosureCall) -> Result<Self> {
        Self::with_role(
            name,
            call.carrier().clone(),
            ParameterRole::Closure {
                name: Identifier::escape(name)?,
                presence,
                call: Box::new(call),
            },
        )
    }

    /// Returns the parameter name.
    pub fn name(&self) -> &str {
        self.name.as_str()
    }

    /// Returns the parameter type.
    pub fn ty(&self) -> &Type {
        &self.ty
    }

    fn with_role(name: impl Into<String>, ty: Type, role: ParameterRole) -> Result<Self> {
        Ok(Self {
            name: Identifier::escape(name)?,
            ty,
            role,
        })
    }
}

impl ParameterIndex {
    /// Returns the zero-based C ABI parameter position.
    pub const fn position(self) -> usize {
        self.index
    }

    const fn new(index: usize) -> Self {
        Self { index }
    }
}

impl ParameterRole {
    fn is_callback_completion_context(&self, expected: &Identifier) -> bool {
        matches!(self, Self::CallbackCompletionContext(name) if name == expected)
    }

    fn is_continuation_callback(&self, expected: &Identifier) -> bool {
        matches!(self, Self::ContinuationCallback(name) if name == expected)
    }
}
