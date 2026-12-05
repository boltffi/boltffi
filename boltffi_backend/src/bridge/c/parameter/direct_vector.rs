use crate::core::Result;

use super::super::{Identifier, Type};
use super::ParameterIndex;

/// One borrowed direct-vector argument carried as one span whose length
/// counts elements.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct DirectVectorSpanParameter {
    name: Identifier,
    span: ParameterIndex,
    element: Type,
}

impl DirectVectorSpanParameter {
    /// Returns the source parameter name.
    pub fn name(&self) -> &str {
        self.name.as_str()
    }

    /// Returns the span parameter position.
    pub const fn span(&self) -> ParameterIndex {
        self.span
    }

    /// Returns the C type of one element.
    pub fn element(&self) -> &Type {
        &self.element
    }

    pub(in crate::bridge::c::parameter) fn new(
        span: usize,
        name: &Identifier,
        element: &Type,
    ) -> Result<Self> {
        Ok(Self {
            name: name.clone(),
            span: ParameterIndex::new(span),
            element: element.clone(),
        })
    }
}
