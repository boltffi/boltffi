use core::fmt;

use crate::status::set_last_error;
use crate::types::FfiOutcome;
use crate::wire::DecodeError;

/// Why a value foreign code passed could not become a Rust value.
#[derive(Debug)]
pub enum Rejected {
    /// A null pointer where the value's bytes were expected.
    NullPointer,
    /// A class handle foreign code already released, or that another call
    /// still uses while this one would move the class out.
    ReleasedHandle,
    /// A value the Rust type does not allow.
    Invalid(Box<Invalid>),
}

/// A value foreign code passed that the Rust type does not allow.
#[derive(Debug)]
pub enum Invalid {
    /// Bytes that do not decode as the expected value.
    Decode(DecodeError),
    /// A custom type's representation that its conversion refused.
    Conversion(String),
    /// A fallible result whose outcome is neither success nor failure.
    UnknownOutcome(FfiOutcome),
    /// An integer that stands for none of a C-style enum's variants.
    UnknownVariant(String),
    /// A byte length that does not hold a whole number of elements.
    PartialElement {
        byte_count: usize,
        element_size: usize,
    },
}

/// The value `found` holds, or `missing` when it holds none.
#[inline(always)]
pub fn present<Value>(found: Option<Value>, missing: Rejected) -> Result<Value, Rejected> {
    match found {
        Some(value) => Ok(value),
        None => absent(missing),
    }
}

#[cold]
fn absent<Value>(missing: Rejected) -> Result<Value, Rejected> {
    Err(missing)
}

impl Rejected {
    /// Rejects a representation that a custom type's conversion refused with `error`.
    #[cold]
    pub fn conversion(error: impl fmt::Debug) -> Self {
        Invalid::Conversion(format!("{error:?}")).into()
    }

    /// Records the rejection as the calling thread's last error.
    #[cold]
    #[inline(never)]
    pub fn record(self, parameter: &str) {
        set_last_error(format!("{parameter}: {self}"));
    }
}

impl fmt::Display for Rejected {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NullPointer => formatter.write_str("null pointer"),
            Self::ReleasedHandle => formatter.write_str("released class handle"),
            Self::Invalid(invalid) => invalid.fmt(formatter),
        }
    }
}

impl fmt::Display for Invalid {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Decode(error) => write!(formatter, "wire decode failed: {error}"),
            Self::Conversion(error) => write!(formatter, "custom conversion failed: {error}"),
            Self::UnknownOutcome(outcome) => {
                write!(formatter, "unknown fallible outcome {}", outcome.code())
            }
            Self::UnknownVariant(discriminant) => {
                write!(formatter, "no variant has discriminant {discriminant}")
            }
            Self::PartialElement {
                byte_count,
                element_size,
            } => write!(
                formatter,
                "byte length {byte_count} is not a whole number of {element_size}-byte elements"
            ),
        }
    }
}

impl From<Invalid> for Rejected {
    #[cold]
    fn from(invalid: Invalid) -> Self {
        Self::Invalid(Box::new(invalid))
    }
}

impl From<DecodeError> for Rejected {
    fn from(error: DecodeError) -> Self {
        Invalid::Decode(error).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::take_last_error;

    #[test]
    fn a_recorded_rejection_names_the_parameter_and_the_reason() {
        Rejected::NullPointer.record("route");

        assert_eq!(take_last_error().as_deref(), Some("route: null pointer"));
    }
}
