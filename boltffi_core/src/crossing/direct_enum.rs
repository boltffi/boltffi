use core::fmt::Display;
use core::marker::PhantomData;

use super::{Crossing, Encoded, Invalid, NumberWay, Rejected, ScalarOption, kind};
use crate::wire::{WireDecode, WireEncode};

/// An enum whose variants carry no data, each standing for one integer.
///
/// # Safety
///
/// [`Self::discriminant`] and [`Self::from_discriminant`] must agree: every
/// variant's discriminant must map back to that variant.
pub unsafe trait Discriminated: Sized {
    type Discriminant: Copy + Default + Display;

    fn discriminant(&self) -> Self::Discriminant;

    fn from_discriminant(discriminant: Self::Discriminant) -> Option<Self>;
}

/// A C-style enum that crosses as its discriminant.
///
/// On wasm32 a mutable borrow crosses by value too, as a number does there.
pub struct DirectEnum<Enum>(PhantomData<Enum>);

/// An `Option` of a C-style enum.
///
/// A Rust function returns it in the scalar slot of its discriminant, as it
/// returns an `Option` of a number. Every other position carries it encoded,
/// as foreign code builds it.
pub struct OptionalEnum<Enum>(PhantomData<Enum>);

impl<Enum: Discriminated> NumberWay for DirectEnum<Enum> {
    type Value = Enum;
    type Number = Enum::Discriminant;
    const KIND: u8 = kind::ENUM;

    #[inline(always)]
    fn number(value: &Enum) -> Enum::Discriminant {
        value.discriminant()
    }

    #[inline(always)]
    fn value(number: Enum::Discriminant) -> Result<Enum, Rejected> {
        Enum::from_discriminant(number)
            .ok_or_else(|| Invalid::UnknownVariant(number.to_string()).into())
    }
}

unsafe impl<Enum> Crossing for OptionalEnum<Enum>
where
    Enum: Discriminated + WireEncode + WireDecode,
    ScalarOption<Enum::Discriminant>: Crossing<Value = Option<Enum::Discriminant>>,
{
    type Value = Option<Enum>;
    const KIND: u8 = kind::OPTIONAL_ENUM;
    type IntoRustParam = <Encoded<Option<Enum>> as Crossing>::IntoRustParam;
    type OutOfRustReturn = <ScalarOption<Enum::Discriminant> as Crossing>::OutOfRustReturn;
    type OutOfRustParam = <Encoded<Option<Enum>> as Crossing>::OutOfRustParam;
    type Lent = <Encoded<Option<Enum>> as Crossing>::Lent;
    type IntoRustReturn = <Encoded<Option<Enum>> as Crossing>::IntoRustReturn;

    unsafe fn receive_param(param: Self::IntoRustParam) -> Result<Option<Enum>, Rejected> {
        unsafe { <Encoded<Option<Enum>> as Crossing>::receive_param(param) }
    }

    #[inline(always)]
    fn send_return(value: Option<Enum>) -> Self::OutOfRustReturn {
        <ScalarOption<Enum::Discriminant> as Crossing>::send_return(
            value.map(|present| present.discriminant()),
        )
    }

    fn rejected_return() -> Self::OutOfRustReturn {
        <ScalarOption<Enum::Discriminant> as Crossing>::rejected_return()
    }

    fn lend(value: Option<Enum>) -> Self::Lent {
        <Encoded<Option<Enum>> as Crossing>::lend(value)
    }

    fn lent_param(lent: &Self::Lent) -> Self::OutOfRustParam {
        <Encoded<Option<Enum>> as Crossing>::lent_param(lent)
    }

    unsafe fn receive_return(returned: Self::IntoRustReturn) -> Result<Option<Enum>, Rejected> {
        unsafe { <Encoded<Option<Enum>> as Crossing>::receive_return(returned) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crossing::CrossingMut;

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Heading {
        North = 0,
        East = 1,
    }

    unsafe impl Discriminated for Heading {
        type Discriminant = i32;

        fn discriminant(&self) -> i32 {
            *self as i32
        }

        fn from_discriminant(discriminant: i32) -> Option<Self> {
            match discriminant {
                0 => Some(Self::North),
                1 => Some(Self::East),
                _ => None,
            }
        }
    }

    impl WireEncode for Heading {
        fn wire_size(&self) -> usize {
            self.discriminant().wire_size()
        }

        fn encode_to(&self, buffer: &mut [u8]) -> usize {
            self.discriminant().encode_to(buffer)
        }
    }

    impl WireDecode for Heading {
        fn decode_from(buffer: &[u8]) -> crate::wire::DecodeResult<Self> {
            let (discriminant, used) = i32::decode_from(buffer)?;
            Self::from_discriminant(discriminant)
                .map(|heading| (heading, used))
                .ok_or(crate::wire::DecodeError::BufferTooSmall)
        }
    }

    #[test]
    fn a_returned_optional_variant_crosses_in_the_slot_of_its_discriminant() {
        let present = <OptionalEnum<Heading> as Crossing>::send_return(Some(Heading::East));
        let absent = <OptionalEnum<Heading> as Crossing>::send_return(None);

        let present = unsafe { <ScalarOption<i32> as Crossing>::receive_return(present) };
        let absent = unsafe { <ScalarOption<i32> as Crossing>::receive_return(absent) };
        assert_eq!(present.unwrap(), Some(1));
        assert_eq!(absent.unwrap(), None);
    }

    #[test]
    fn an_optional_variant_passed_in_crosses_encoded() {
        let lent = <OptionalEnum<Heading> as Crossing>::lend(Some(Heading::North));
        let param = <OptionalEnum<Heading> as Crossing>::lent_param(&lent);

        let received = unsafe { <OptionalEnum<Heading> as Crossing>::receive_param(param) };
        assert_eq!(received.unwrap(), Some(Heading::North));
    }

    #[test]
    fn a_variant_crosses_as_its_discriminant() {
        let received = unsafe { <DirectEnum<Heading> as Crossing>::receive_param(1) };

        assert_eq!(received.unwrap(), Heading::East);
        assert_eq!(
            <DirectEnum<Heading> as Crossing>::send_return(Heading::East),
            1
        );
    }

    #[test]
    fn an_unknown_discriminant_is_rejected() {
        let received = unsafe { <DirectEnum<Heading> as Crossing>::receive_param(7) };

        assert!(
            matches!(received, Err(Rejected::Invalid(invalid)) if matches!(&*invalid, Invalid::UnknownVariant(discriminant) if discriminant == "7"))
        );
    }

    #[test]
    fn a_mutable_variant_is_written_back_as_its_discriminant() {
        let mut caller_discriminant = 0_i32;
        let param = &mut caller_discriminant as *mut i32;

        let mut held = unsafe { <DirectEnum<Heading> as CrossingMut>::hold(param) }.unwrap();
        *<DirectEnum<Heading> as CrossingMut>::borrow_mut(&mut held) = Heading::East;
        unsafe { <DirectEnum<Heading> as CrossingMut>::write_back(held, param) };

        assert_eq!(caller_discriminant, 1);
    }
}
