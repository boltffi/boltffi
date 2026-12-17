use core::marker::PhantomData;
use core::ptr::NonNull;

use super::{Crossing, CrossingMut, CrossingRef, LendingRef, Rejected, kind, present};
use crate::types::{FfiBuf, FfiSpan, FfiWriteback};
use crate::wire::{self, WireDecode, WireEncode};

/// A value that crosses as its wire encoding.
///
/// `Home` is where the value's codec was declared: `()` unless the value
/// holds a custom type, whose codec its declaring crate registered.
pub struct Encoded<Value, Home = ()>(PhantomData<(Value, Home)>);

/// A slice that crosses as the wire encoding of its elements.
pub struct EncodedSlice<Element, Home = ()>(PhantomData<(Element, Home)>);

impl<Value: WireDecode<Home>, Home> Encoded<Value, Home> {
    unsafe fn decode(span: FfiSpan) -> Result<Value, Rejected> {
        Ok(wire::decode::<Value, Home>(unsafe { span.lent() }?)?)
    }

    unsafe fn hold_writeback(param: *mut FfiWriteback) -> Result<Value, Rejected> {
        present(NonNull::new(param), Rejected::NullPointer)
            .and_then(|writeback| unsafe { Self::decode(writeback.as_ref().input) })
    }
}

unsafe impl<Value: WireEncode<Home> + WireDecode<Home>, Home> Crossing for Encoded<Value, Home> {
    type Value = Value;
    const KIND: u8 = kind::BUFFER;
    type IntoRustParam = FfiSpan;
    type OutOfRustReturn = FfiBuf;
    type OutOfRustParam = FfiSpan;
    type Lent = Vec<u8>;
    type IntoRustReturn = FfiBuf;

    unsafe fn receive_param(param: FfiSpan) -> Result<Value, Rejected> {
        unsafe { Self::decode(param) }
    }

    fn send_return(value: Value) -> FfiBuf {
        FfiBuf::from_vec(value.into_wire_bytes())
    }

    fn rejected_return() -> FfiBuf {
        FfiBuf::empty()
    }

    fn lend(value: Value) -> Vec<u8> {
        value.into_wire_bytes()
    }

    fn lent_param(lent: &Vec<u8>) -> FfiSpan {
        FfiSpan::of(lent)
    }

    unsafe fn receive_return(returned: FfiBuf) -> Result<Value, Rejected> {
        Ok(wire::decode::<Value, Home>(unsafe {
            returned.as_byte_slice()
        })?)
    }
}

unsafe impl<Value: WireEncode<Home> + WireDecode<Home>, Home> CrossingMut for Encoded<Value, Home> {
    type Target = Value;
    const KIND: u8 = kind::WRITEBACK;
    type Param = *mut FfiWriteback;
    type Held = Value;

    unsafe fn hold(param: *mut FfiWriteback) -> Result<Value, Rejected> {
        unsafe { Self::hold_writeback(param) }
    }

    fn borrow_mut(held: &mut Value) -> &mut Value {
        held
    }

    unsafe fn write_back(held: Value, param: *mut FfiWriteback) {
        unsafe { (*param).output = FfiBuf::from_vec(held.into_wire_bytes()) };
    }
}

unsafe impl<Element: WireEncode<Home> + WireDecode<Home>, Home> CrossingRef
    for EncodedSlice<Element, Home>
{
    type Target = [Element];
    const KIND: u8 = kind::BUFFER;
    type Param = FfiSpan;
    type Held = Vec<Element>;

    unsafe fn hold(param: FfiSpan) -> Result<Vec<Element>, Rejected> {
        unsafe { Encoded::<Vec<Element>, Home>::decode(param) }
    }

    fn borrow(held: &Vec<Element>) -> &[Element] {
        held
    }
}

unsafe impl<Element: WireEncode<Home> + WireDecode<Home>, Home> LendingRef
    for EncodedSlice<Element, Home>
{
    type Lent = Vec<u8>;
    type OutOfRustParam = FfiSpan;

    fn lend(value: &[Element]) -> Vec<u8> {
        wire::encode(value)
    }

    fn lent_param(lent: &Vec<u8>) -> FfiSpan {
        FfiSpan::of(lent)
    }
}

unsafe impl<Element: WireEncode<Home> + WireDecode<Home>, Home> CrossingMut
    for EncodedSlice<Element, Home>
{
    type Target = [Element];
    const KIND: u8 = kind::WRITEBACK;
    type Param = *mut FfiWriteback;
    type Held = Vec<Element>;

    unsafe fn hold(param: *mut FfiWriteback) -> Result<Vec<Element>, Rejected> {
        unsafe { Encoded::<Vec<Element>, Home>::hold_writeback(param) }
    }

    fn borrow_mut(held: &mut Vec<Element>) -> &mut [Element] {
        held
    }

    unsafe fn write_back(held: Vec<Element>, param: *mut FfiWriteback) {
        unsafe { (*param).output = FfiBuf::from_vec(held.into_wire_bytes()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Route = Encoded<Vec<String>>;

    fn route() -> Vec<String> {
        vec!["north".to_owned(), "east".to_owned()]
    }

    #[test]
    fn a_returned_value_is_received_back_by_its_encoding() {
        let returned = <Route as Crossing>::send_return(route());

        let received = unsafe { <Route as Crossing>::receive_return(returned) }.unwrap();
        assert_eq!(received, route());
    }

    #[test]
    fn a_lent_value_is_received_as_a_parameter() {
        let lent = <Route as Crossing>::lend(route());
        let param = <Route as Crossing>::lent_param(&lent);

        let received = unsafe { <Route as Crossing>::receive_param(param) }.unwrap();
        assert_eq!(received, route());
    }

    #[test]
    fn bytes_behind_a_null_pointer_are_rejected() {
        let param = FfiSpan {
            ptr: core::ptr::null(),
            len: 4,
        };

        let received = unsafe { <Route as Crossing>::receive_param(param) };
        assert!(matches!(received, Err(Rejected::NullPointer)));
    }

    #[test]
    fn a_mutable_value_is_written_back_encoded() {
        let bytes = wire::encode(&route());
        let mut writeback = FfiWriteback {
            input: FfiSpan {
                ptr: bytes.as_ptr(),
                len: bytes.len(),
            },
            output: FfiBuf::empty(),
        };
        let param = &mut writeback as *mut FfiWriteback;

        let mut held = unsafe { <Route as CrossingMut>::hold(param) }.unwrap();
        <Route as CrossingMut>::borrow_mut(&mut held).push("south".to_owned());
        unsafe { <Route as CrossingMut>::write_back(held, param) };

        let written = wire::decode::<Vec<String>, _>(unsafe { writeback.output.as_byte_slice() });
        assert_eq!(written.unwrap(), ["north", "east", "south"]);
    }

    #[test]
    fn a_slice_borrows_its_decoded_elements() {
        let bytes = wire::encode(&route());
        let param = FfiSpan {
            ptr: bytes.as_ptr(),
            len: bytes.len(),
        };

        let held = unsafe { <EncodedSlice<String> as CrossingRef>::hold(param) }.unwrap();
        assert_eq!(
            <EncodedSlice<String> as CrossingRef>::borrow(&held),
            route()
        );
    }
}
