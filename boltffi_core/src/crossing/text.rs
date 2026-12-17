use super::{Crossing, CrossingMut, CrossingRef, Encoded, LendingRef, Rejected, kind};
use crate::types::{FfiBuf, FfiSpan, FfiWriteback};
use crate::wire;

/// A `String`, `&str` borrowed in place and `&mut str` written back, that
/// cross as UTF-8 bytes behind a length prefix.
///
/// On wasm32 a `String` a Rust function receives or returns crosses as its
/// bare UTF-8 bytes, since its slot carries their length, and one it receives
/// hands Rust the allocation the caller made for it.
pub enum Text {}

unsafe impl Crossing for Text {
    type Value = String;
    const KIND: u8 = kind::BUFFER;
    type IntoRustParam = FfiSpan;
    type OutOfRustReturn = FfiBuf;
    type OutOfRustParam = FfiSpan;
    type Lent = Vec<u8>;
    type IntoRustReturn = FfiBuf;

    #[cfg(any(not(target_arch = "wasm32"), target_os = "wasi"))]
    #[inline]
    unsafe fn receive_param(param: FfiSpan) -> Result<String, Rejected> {
        unsafe { <Encoded<String> as Crossing>::receive_param(param) }
    }

    #[cfg(all(target_arch = "wasm32", not(target_os = "wasi")))]
    #[inline]
    unsafe fn receive_param(param: FfiSpan) -> Result<String, Rejected> {
        match (param.ptr.is_null(), param.len) {
            (true, 0) => Ok(String::new()),
            (true, _) => Err(Rejected::NullPointer),
            (false, length) => {
                Ok(unsafe { String::from_raw_parts(param.ptr.cast_mut(), length, length) })
            }
        }
    }

    #[cfg(any(not(target_arch = "wasm32"), target_os = "wasi"))]
    #[inline]
    fn send_return(value: String) -> FfiBuf {
        FfiBuf::wire_encode_owned_string(value)
    }

    #[cfg(all(target_arch = "wasm32", not(target_os = "wasi")))]
    #[inline]
    fn send_return(value: String) -> FfiBuf {
        FfiBuf::from_vec(value.into_bytes())
    }

    #[inline]
    fn rejected_return() -> FfiBuf {
        FfiBuf::empty()
    }

    #[inline]
    fn lend(value: String) -> Vec<u8> {
        <Encoded<String> as Crossing>::lend(value)
    }

    #[inline]
    fn lent_param(lent: &Vec<u8>) -> FfiSpan {
        <Encoded<String> as Crossing>::lent_param(lent)
    }

    #[inline]
    unsafe fn receive_return(returned: FfiBuf) -> Result<String, Rejected> {
        unsafe { <Encoded<String> as Crossing>::receive_return(returned) }
    }
}

unsafe impl CrossingRef for Text {
    type Target = str;
    const KIND: u8 = kind::BUFFER;
    type Param = FfiSpan;
    type Held = FfiSpan;

    #[inline]
    unsafe fn hold(param: FfiSpan) -> Result<FfiSpan, Rejected> {
        Ok(FfiSpan::of(wire::decode_bytes(unsafe { param.lent() }?)?))
    }

    #[inline]
    fn borrow(held: &FfiSpan) -> &str {
        unsafe { core::str::from_utf8_unchecked(held.as_slice()) }
    }
}

unsafe impl LendingRef for Text {
    type Lent = Vec<u8>;
    type OutOfRustParam = FfiSpan;

    #[inline]
    fn lend(value: &str) -> Vec<u8> {
        wire::encode(value)
    }

    #[inline]
    fn lent_param(lent: &Vec<u8>) -> FfiSpan {
        FfiSpan::of(lent)
    }
}

unsafe impl CrossingMut for Text {
    type Target = str;
    const KIND: u8 = kind::WRITEBACK;
    type Param = *mut FfiWriteback;
    type Held = String;

    #[inline]
    unsafe fn hold(param: *mut FfiWriteback) -> Result<String, Rejected> {
        unsafe { <Encoded<String> as CrossingMut>::hold(param) }
    }

    #[inline]
    fn borrow_mut(held: &mut String) -> &mut str {
        held.as_mut_str()
    }

    #[inline]
    unsafe fn write_back(held: String, param: *mut FfiWriteback) {
        unsafe { (*param).output = FfiBuf::wire_encode_owned_string(held) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crossing::Invalid;

    #[test]
    fn a_returned_string_is_received_back() {
        let returned = <Text as Crossing>::send_return("turn left".to_owned());

        let received = unsafe { <Text as Crossing>::receive_return(returned) }.unwrap();
        assert_eq!(received, "turn left");
    }

    #[test]
    fn a_borrowed_str_is_lent_as_its_encoding() {
        let lent = <Text as LendingRef>::lend("exit 12");
        let param = <Text as LendingRef>::lent_param(&lent);

        let received: String = wire::decode(unsafe { param.as_slice() }).unwrap();
        assert_eq!(received, "exit 12");
    }

    #[test]
    fn a_borrowed_str_points_into_the_callers_bytes() {
        let bytes = wire::encode(&"keep right".to_owned());
        let param = FfiSpan {
            ptr: bytes.as_ptr(),
            len: bytes.len(),
        };

        let held = unsafe { <Text as CrossingRef>::hold(param) }.unwrap();
        let text = <Text as CrossingRef>::borrow(&held);

        assert_eq!(text, "keep right");
        assert!(bytes.as_ptr_range().contains(&text.as_ptr()));
    }

    #[test]
    fn a_borrowed_str_shorter_than_its_prefix_is_rejected() {
        let bytes = [9u8, 0, 0, 0, b'a'];
        let param = FfiSpan {
            ptr: bytes.as_ptr(),
            len: bytes.len(),
        };

        let held = unsafe { <Text as CrossingRef>::hold(param) };
        assert!(
            matches!(held, Err(Rejected::Invalid(invalid)) if matches!(*invalid, Invalid::Decode(_)))
        );
    }

    #[test]
    fn a_mutable_str_is_written_back() {
        let bytes = wire::encode(&"north".to_owned());
        let mut writeback = FfiWriteback {
            input: FfiSpan {
                ptr: bytes.as_ptr(),
                len: bytes.len(),
            },
            output: FfiBuf::empty(),
        };
        let param = &mut writeback as *mut FfiWriteback;

        let mut held = unsafe { <Text as CrossingMut>::hold(param) }.unwrap();
        <Text as CrossingMut>::borrow_mut(&mut held).make_ascii_uppercase();
        unsafe { <Text as CrossingMut>::write_back(held, param) };

        let written = wire::decode::<String, _>(unsafe { writeback.output.as_byte_slice() });
        assert_eq!(written.unwrap(), "NORTH");
    }
}
