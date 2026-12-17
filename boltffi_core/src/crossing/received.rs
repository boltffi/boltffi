use core::marker::PhantomData;

use super::{Crossing, CrossingRef, LendingRef, Rejected};
use crate::types::FfiSpan;
use crate::wire::{self, WireEncode};

/// A `&Value` lent to a call from a value received the way `Way` receives
/// one by value.
///
/// Rust lends one to a foreign call as its encoding, with the codec homed at
/// `Home`.
pub struct Received<Way, Home = ()>(PhantomData<(Way, Home)>);

unsafe impl<Way: Crossing, Home> CrossingRef for Received<Way, Home> {
    type Target = Way::Value;
    const KIND: u8 = Way::KIND;
    type Param = Way::IntoRustParam;
    type Held = Way::Value;

    unsafe fn hold(param: Way::IntoRustParam) -> Result<Way::Value, Rejected> {
        unsafe { Way::receive_param(param) }
    }

    fn borrow(held: &Way::Value) -> &Way::Value {
        held
    }
}

unsafe impl<Way, Home> LendingRef for Received<Way, Home>
where
    Way: Crossing,
    Way::Value: WireEncode<Home>,
{
    type Lent = Vec<u8>;
    type OutOfRustParam = FfiSpan;

    fn lend(value: &Way::Value) -> Vec<u8> {
        wire::encode(value)
    }

    fn lent_param(lent: &Vec<u8>) -> FfiSpan {
        FfiSpan::of(lent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crossing::{Encoded, Text};

    #[test]
    fn a_borrowed_value_is_the_one_its_way_receives() {
        let bytes = wire::encode(&vec![3_u32, 1, 4]);
        let param = FfiSpan {
            ptr: bytes.as_ptr(),
            len: bytes.len(),
        };

        let held = unsafe { <Received<Encoded<Vec<u32>>> as CrossingRef>::hold(param) }.unwrap();

        assert_eq!(
            <Received<Encoded<Vec<u32>>> as CrossingRef>::borrow(&held),
            &vec![3, 1, 4]
        );
    }

    #[test]
    fn a_borrowed_string_is_received_as_a_string_parameter() {
        let bytes = wire::encode(&"gate 4".to_owned());
        let param = FfiSpan {
            ptr: bytes.as_ptr(),
            len: bytes.len(),
        };

        let held = unsafe { <Received<Text> as CrossingRef>::hold(param) }.unwrap();

        assert_eq!(<Received<Text> as CrossingRef>::borrow(&held), "gate 4");
    }

    #[test]
    fn a_borrowed_value_is_lent_as_its_encoding() {
        let stops = vec!["Olaya".to_owned(), "King Fahd".to_owned()];

        let lent = <Received<Encoded<Vec<String>>> as LendingRef>::lend(&stops);
        let param = <Received<Encoded<Vec<String>>> as LendingRef>::lent_param(&lent);

        let received: Vec<String> = wire::decode(unsafe { param.as_slice() }).unwrap();
        assert_eq!(received, stops);
    }

    #[test]
    fn a_rejected_value_is_not_lent() {
        let param = FfiSpan {
            ptr: core::ptr::null(),
            len: 4,
        };

        let held = unsafe { <Received<Encoded<String>> as CrossingRef>::hold(param) };

        assert!(matches!(held, Err(Rejected::NullPointer)));
    }
}
