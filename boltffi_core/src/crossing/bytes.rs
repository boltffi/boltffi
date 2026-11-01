use super::{Crossing, CrossingMut, CrossingRef, Encoded, LendingRef, Rejected, kind};
use crate::types::{FfiBuf, FfiSpan, FfiSpanMut};
use crate::wire;

/// A `Vec<u8>`, and `&[u8]` borrowed in place, that cross as bytes behind
/// a length prefix, and a `&mut [u8]` the callee writes in place.
///
/// On wasm32 a `Vec<u8>` a Rust function returns crosses as its bare bytes,
/// since its slot carries their length.
pub enum Bytes {}

unsafe impl Crossing for Bytes {
    type Value = Vec<u8>;
    const KIND: u8 = kind::BUFFER;
    type IntoRustParam = FfiSpan;
    type OutOfRustReturn = FfiBuf;
    type OutOfRustParam = FfiSpan;
    type Lent = Vec<u8>;
    type IntoRustReturn = FfiBuf;

    #[inline]
    unsafe fn receive_param(param: FfiSpan) -> Result<Vec<u8>, Rejected> {
        unsafe { <Encoded<Vec<u8>> as Crossing>::receive_param(param) }
    }

    #[cfg(any(not(target_arch = "wasm32"), target_os = "wasi"))]
    #[inline]
    fn send_return(value: Vec<u8>) -> FfiBuf {
        FfiBuf::wire_encode_owned_bytes(value)
    }

    #[cfg(all(target_arch = "wasm32", not(target_os = "wasi")))]
    #[inline]
    fn send_return(value: Vec<u8>) -> FfiBuf {
        FfiBuf::from_vec(value)
    }

    #[inline]
    fn rejected_return() -> FfiBuf {
        FfiBuf::empty()
    }

    #[inline]
    fn lend(value: Vec<u8>) -> Vec<u8> {
        <Encoded<Vec<u8>> as Crossing>::lend(value)
    }

    #[inline]
    fn lent_param(lent: &Vec<u8>) -> FfiSpan {
        <Encoded<Vec<u8>> as Crossing>::lent_param(lent)
    }

    #[inline]
    unsafe fn receive_return(returned: FfiBuf) -> Result<Vec<u8>, Rejected> {
        unsafe { <Encoded<Vec<u8>> as Crossing>::receive_return(returned) }
    }
}

unsafe impl CrossingRef for Bytes {
    type Target = [u8];
    const KIND: u8 = kind::BUFFER;
    type Param = FfiSpan;
    type Held = FfiSpan;

    #[inline]
    unsafe fn hold(param: FfiSpan) -> Result<FfiSpan, Rejected> {
        Ok(FfiSpan::of(wire::decode_bytes(unsafe { param.lent() }?)?))
    }

    #[inline]
    fn borrow(held: &FfiSpan) -> &[u8] {
        unsafe { held.as_slice() }
    }
}

unsafe impl LendingRef for Bytes {
    type Lent = Vec<u8>;
    type OutOfRustParam = FfiSpan;

    #[inline]
    fn lend(value: &[u8]) -> Vec<u8> {
        wire::encode(value)
    }

    #[inline]
    fn lent_param(lent: &Vec<u8>) -> FfiSpan {
        FfiSpan::of(lent)
    }
}

unsafe impl CrossingMut for Bytes {
    type Target = [u8];
    const KIND: u8 = kind::SPAN_MUT;
    type Param = FfiSpanMut;
    type Held = FfiSpanMut;

    #[inline]
    unsafe fn hold(param: FfiSpanMut) -> Result<FfiSpanMut, Rejected> {
        param.checked()
    }

    #[inline]
    fn borrow_mut(held: &mut FfiSpanMut) -> &mut [u8] {
        unsafe { held.as_mut_slice() }
    }

    #[inline]
    unsafe fn write_back(_: FfiSpanMut, _: FfiSpanMut) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn returned_bytes_are_received_back() {
        let returned = <Bytes as Crossing>::send_return(vec![4, 2]);

        let received = unsafe { <Bytes as Crossing>::receive_return(returned) }.unwrap();
        assert_eq!(received, [4, 2]);
    }

    #[test]
    fn borrowed_bytes_point_into_the_callers_buffer() {
        let encoded = wire::encode(&vec![9_u8, 8, 7]);
        let param = FfiSpan {
            ptr: encoded.as_ptr(),
            len: encoded.len(),
        };

        let held = unsafe { <Bytes as CrossingRef>::hold(param) }.unwrap();
        let borrowed = <Bytes as CrossingRef>::borrow(&held);

        assert_eq!(borrowed, [9, 8, 7]);
        assert!(encoded.as_ptr_range().contains(&borrowed.as_ptr()));
    }
}
