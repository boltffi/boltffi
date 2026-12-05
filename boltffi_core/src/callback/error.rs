use core::marker::PhantomData;

use crate::{UnexpectedFfiCallbackError, UnexpectedFfiCallbackPayload};

/// A callback error type foreign code may replace with an error it did not
/// declare.
///
/// `#[data]` and `#[error]` types and `String` are such types. A callback
/// returning one turns an undeclared foreign error into it through
/// `From<UnexpectedFfiCallbackError>`, which the type must implement.
pub trait ClassifiedCallbackError {}

impl ClassifiedCallbackError for String {}

/// The error type of a foreign callback, asked for the error a failed call
/// stands for.
#[doc(hidden)]
pub struct CallbackErrorOf<Error>(PhantomData<Error>);

impl<Error> CallbackErrorOf<Error> {
    pub const fn new() -> Self {
        Self(PhantomData)
    }
}

impl<Error> Default for CallbackErrorOf<Error> {
    fn default() -> Self {
        Self::new()
    }
}

/// Reads a failed callback's error, letting an undeclared foreign error
/// replace the declared one.
#[doc(hidden)]
pub trait ClassifyCallbackError<Error> {
    fn error(
        &self,
        raised: Result<&[u8], UnexpectedFfiCallbackError>,
        declared: impl FnOnce() -> Error,
    ) -> Error
    where
        Error: From<UnexpectedFfiCallbackError>;
}

/// Reads a failed callback's error as the error it declared.
#[doc(hidden)]
pub trait DeclaredCallbackError<Error> {
    fn error(
        &self,
        raised: Result<&[u8], UnexpectedFfiCallbackError>,
        declared: impl FnOnce() -> Error,
    ) -> Error;
}

impl<Error: ClassifiedCallbackError> ClassifyCallbackError<Error> for CallbackErrorOf<Error> {
    fn error(
        &self,
        raised: Result<&[u8], UnexpectedFfiCallbackError>,
        declared: impl FnOnce() -> Error,
    ) -> Error
    where
        Error: From<UnexpectedFfiCallbackError>,
    {
        let payload = match raised {
            Ok(payload) => payload,
            Err(unexpected) => return Error::from(unexpected),
        };
        match UnexpectedFfiCallbackError::classify_payload(payload) {
            UnexpectedFfiCallbackPayload::NotUnexpected => declared(),
            UnexpectedFfiCallbackPayload::Unexpected(unexpected)
            | UnexpectedFfiCallbackPayload::Malformed(unexpected) => Error::from(unexpected),
        }
    }
}

impl<Error> DeclaredCallbackError<Error> for &CallbackErrorOf<Error> {
    fn error(
        &self,
        _: Result<&[u8], UnexpectedFfiCallbackError>,
        declared: impl FnOnce() -> Error,
    ) -> Error {
        declared()
    }
}

#[doc(hidden)]
#[macro_export]
macro_rules! callback_error {
    ($error:ty, $raised:expr, $declared:expr) => {{
        use $crate::{ClassifyCallbackError as _, DeclaredCallbackError as _};
        (&$crate::CallbackErrorOf::<$error>::new()).error($raised, || $declared)
    }};
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq)]
    enum Lookup {
        Missing,
        Foreign(String),
    }

    impl ClassifiedCallbackError for Lookup {}

    impl From<UnexpectedFfiCallbackError> for Lookup {
        fn from(error: UnexpectedFfiCallbackError) -> Self {
            Self::Foreign(error.message().to_owned())
        }
    }

    #[test]
    fn a_classified_error_takes_the_undeclared_error_foreign_code_raised() {
        let raised = Err(UnexpectedFfiCallbackError::new("cancelled"));

        let classify = &CallbackErrorOf::<Lookup>::new();

        let error = classify.error(raised, || Lookup::Missing);

        assert_eq!(error, Lookup::Foreign("cancelled".to_owned()));
    }

    #[test]
    fn a_classified_error_keeps_a_declared_payload() {
        let classify = &CallbackErrorOf::<Lookup>::new();

        let error = classify.error(Ok(&[0, 1]), || Lookup::Missing);

        assert_eq!(error, Lookup::Missing);
    }

    #[test]
    fn an_unclassified_error_is_always_the_declared_one() {
        let raised = Err(UnexpectedFfiCallbackError::new("cancelled"));

        let classify = &CallbackErrorOf::<i32>::new();

        let error = classify.error(raised, || 7);

        assert_eq!(error, 7);
    }
}
