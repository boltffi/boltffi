use core::marker::PhantomData;

use super::{Crossing, Encoded, Invalid, Rejected, kind};
use crate::types::{FfiBuf, FfiFallible, FfiSpan};
use crate::wire::{self, WireDecode, WireEncode};

/// A `Result` that crosses as one slot holding the outcome, the success
/// value in the slot `SuccessWay` returns it in, and the encoded error.
///
/// `CodecHome` is the home of the codec that encodes the whole `Result`,
/// which a `Result` parameter crosses as.
pub struct Fallible<Success, Error, SuccessWay, CodecHome>(
    PhantomData<(Success, Error, SuccessWay, CodecHome)>,
);

unsafe impl<Success, Error, SuccessWay, SuccessHome, ErrorHome> Crossing
    for Fallible<Success, Error, SuccessWay, (SuccessHome, ErrorHome)>
where
    Success: WireEncode<SuccessHome> + WireDecode<SuccessHome>,
    Error: WireEncode<ErrorHome> + WireDecode<ErrorHome>,
    SuccessWay: Crossing<Value = Success>,
{
    type Value = Result<Success, Error>;
    const KIND: u8 = kind::fallible(SuccessWay::KIND);
    type IntoRustParam = FfiSpan;
    type OutOfRustReturn = FfiFallible<SuccessWay::OutOfRustReturn>;
    type OutOfRustParam = FfiSpan;
    type Lent = Vec<u8>;
    type IntoRustReturn = FfiFallible<SuccessWay::IntoRustReturn>;

    unsafe fn receive_param(param: FfiSpan) -> Result<Result<Success, Error>, Rejected> {
        unsafe {
            <Encoded<Result<Success, Error>, (SuccessHome, ErrorHome)> as Crossing>::receive_param(
                param,
            )
        }
    }

    fn send_return(value: Result<Success, Error>) -> Self::OutOfRustReturn {
        match value {
            Ok(success) => FfiFallible::succeeded(SuccessWay::send_return(success)),
            Err(error) => FfiFallible::failed(FfiBuf::from_vec(error.into_wire_bytes())),
        }
    }

    fn rejected_return() -> Self::OutOfRustReturn {
        FfiFallible::rejected()
    }

    fn lend(value: Result<Success, Error>) -> Vec<u8> {
        <Encoded<Result<Success, Error>, (SuccessHome, ErrorHome)> as Crossing>::lend(value)
    }

    fn lent_param(lent: &Vec<u8>) -> FfiSpan {
        <Encoded<Result<Success, Error>, (SuccessHome, ErrorHome)> as Crossing>::lent_param(lent)
    }

    unsafe fn receive_return(
        returned: Self::IntoRustReturn,
    ) -> Result<Result<Success, Error>, Rejected> {
        match returned.settle() {
            Ok(Ok(success)) => unsafe { SuccessWay::receive_return(success) }.map(Ok),
            Ok(Err(error)) => Ok(Err(wire::decode::<Error, ErrorHome>(unsafe {
                error.as_byte_slice()
            })?)),
            Err(outcome) => Err(Invalid::UnknownOutcome(outcome).into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crossing::{Direct, Void};
    use crate::types::FfiOutcome;

    type Located = Fallible<u32, String, Direct<u32>, ((), ())>;

    #[deny(improper_ctypes_definitions)]
    extern "C" fn locate_nothing()
    -> <Fallible<(), String, Void, ((), ())> as Crossing>::OutOfRustReturn {
        <Fallible<(), String, Void, ((), ())> as Crossing>::send_return(Ok(()))
    }

    #[test]
    fn a_success_crosses_as_its_own_slot() {
        let returned = <Located as Crossing>::send_return(Ok(12));

        assert_eq!(returned.outcome(), FfiOutcome::SUCCEEDED);
        let received = unsafe { <Located as Crossing>::receive_return(returned) };
        assert_eq!(received.unwrap(), Ok(12));
    }

    #[test]
    fn an_error_crosses_encoded() {
        let returned = <Located as Crossing>::send_return(Err("no route".to_owned()));

        assert_eq!(returned.outcome(), FfiOutcome::FAILED);
        let received = unsafe { <Located as Crossing>::receive_return(returned) };
        assert_eq!(received.unwrap(), Err("no route".to_owned()));
    }

    #[test]
    fn a_rejected_argument_is_its_own_outcome() {
        let returned = <Located as Crossing>::rejected_return();

        assert_eq!(returned.outcome(), FfiOutcome::REJECTED);
        let received = unsafe { <Located as Crossing>::receive_return(returned) };
        assert!(matches!(
            received,
            Err(Rejected::Invalid(invalid)) if matches!(*invalid, Invalid::UnknownOutcome(FfiOutcome::REJECTED))
        ));
    }

    #[test]
    fn a_unit_success_crosses() {
        assert_eq!(locate_nothing().outcome(), FfiOutcome::SUCCEEDED);
    }
}
