use core::mem::{ManuallyDrop, MaybeUninit};

use super::FfiBuf;

/// How a fallible call ended.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FfiOutcome(u8);

impl FfiOutcome {
    /// The call produced its success value.
    pub const SUCCEEDED: Self = Self(0);
    /// The call produced its error value.
    pub const FAILED: Self = Self(1);
    /// An argument was rejected before the call ran; the reason is the
    /// calling thread's last error.
    pub const REJECTED: Self = Self(2);

    pub const fn code(self) -> u8 {
        self.0
    }
}

/// The result of a fallible call, in one slot.
///
/// `success` holds a value only when `outcome` is
/// [`FfiOutcome::SUCCEEDED`], and `error` holds the encoded error only when
/// it is [`FfiOutcome::FAILED`].
#[repr(C)]
pub struct FfiFallible<Success> {
    outcome: FfiOutcome,
    success: MaybeUninit<Success>,
    error: FfiBuf,
}

impl<Success> FfiFallible<Success> {
    pub fn succeeded(success: Success) -> Self {
        Self {
            outcome: FfiOutcome::SUCCEEDED,
            success: MaybeUninit::new(success),
            error: FfiBuf::empty(),
        }
    }

    pub fn failed(error: FfiBuf) -> Self {
        Self {
            outcome: FfiOutcome::FAILED,
            success: MaybeUninit::uninit(),
            error,
        }
    }

    pub fn rejected() -> Self {
        Self {
            outcome: FfiOutcome::REJECTED,
            success: MaybeUninit::uninit(),
            error: FfiBuf::empty(),
        }
    }

    pub fn outcome(&self) -> FfiOutcome {
        self.outcome
    }

    /// Splits the slot into the success value or the encoded error, or
    /// returns any other outcome unchanged.
    pub fn settle(self) -> Result<Result<Success, FfiBuf>, FfiOutcome> {
        let mut fallible = ManuallyDrop::new(self);
        let error = core::mem::take(&mut fallible.error);
        match fallible.outcome {
            FfiOutcome::SUCCEEDED => Ok(Ok(unsafe { fallible.success.assume_init_read() })),
            FfiOutcome::FAILED => Ok(Err(error)),
            outcome => Err(outcome),
        }
    }
}

impl<Success> Drop for FfiFallible<Success> {
    fn drop(&mut self) {
        if self.outcome == FfiOutcome::SUCCEEDED {
            unsafe { self.success.assume_init_drop() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_succeeded_call_settles_to_its_value() {
        let fallible = FfiFallible::succeeded(String::from("route"));

        assert_eq!(fallible.outcome(), FfiOutcome::SUCCEEDED);
        assert!(matches!(fallible.settle(), Ok(Ok(route)) if route == "route"));
    }

    #[test]
    fn a_failed_call_settles_to_its_encoded_error() {
        let fallible = FfiFallible::<u32>::failed(FfiBuf::from_vec(vec![7u8, 9]));

        let Ok(Err(error)) = fallible.settle() else {
            panic!("a failed call settles to its error");
        };
        assert_eq!(unsafe { error.as_byte_slice() }, &[7, 9]);
    }

    #[test]
    fn a_rejected_call_settles_to_its_outcome() {
        let fallible = FfiFallible::<u32>::rejected();

        assert!(matches!(fallible.settle(), Err(FfiOutcome::REJECTED)));
    }
}
