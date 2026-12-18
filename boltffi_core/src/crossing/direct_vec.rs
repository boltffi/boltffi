use core::marker::PhantomData;
use core::mem::size_of;

use super::{Crossing, CrossingMut, CrossingRef, Invalid, LendingRef, Rejected, kind};
use crate::types::{FfiBuf, FfiSpan, FfiSpanMut};

/// A `Vec` whose elements cross as their own memory, with no encoding.
pub struct DirectVec<Element>(PhantomData<Element>);

/// A `&[Element]` that borrows the caller's elements in place.
pub struct DirectSlice<Element>(PhantomData<Element>);

/// A `&mut [Element]` that writes into the caller's elements in place.
pub struct DirectSliceMut<Element>(PhantomData<Element>);

impl<Element: Copy> DirectVec<Element> {
    /// Copies the elements in `bytes`, which foreign code returned as their
    /// raw memory, rejecting a length that splits an element.
    ///
    /// # Safety
    ///
    /// As [`FfiSpan::lent`].
    pub unsafe fn receive_bytes(bytes: FfiSpan) -> Result<Vec<Element>, Rejected> {
        let bytes = unsafe { bytes.lent() }?;
        let element_size = size_of::<Element>();
        match bytes.len() % element_size {
            0 => Ok(bytes
                .chunks_exact(element_size)
                .map(|element| unsafe { element.as_ptr().cast::<Element>().read_unaligned() })
                .collect()),
            _ => Err(Invalid::PartialElement {
                byte_count: bytes.len(),
                element_size,
            }
            .into()),
        }
    }
}

unsafe impl<Element: Copy + Send + 'static> Crossing for DirectVec<Element> {
    type Value = Vec<Element>;
    const KIND: u8 = kind::SPAN;
    type IntoRustParam = FfiSpan<Element>;
    type OutOfRustReturn = FfiBuf;
    type OutOfRustParam = FfiSpan<Element>;
    type Lent = Vec<Element>;
    type IntoRustReturn = FfiBuf;

    unsafe fn receive_param(param: FfiSpan<Element>) -> Result<Vec<Element>, Rejected> {
        // Keeping the empty case outside the copy lets LLVM elide the allocation
        // when an exported function only reads the vector's length.
        if param.len == 0 {
            return Ok(Vec::new());
        }
        unsafe { param.lent() }.map(<[Element]>::to_vec)
    }

    fn send_return(value: Vec<Element>) -> FfiBuf {
        FfiBuf::from_vec(value)
    }

    fn rejected_return() -> FfiBuf {
        FfiBuf::empty()
    }

    fn lend(value: Vec<Element>) -> Vec<Element> {
        value
    }

    fn lent_param(lent: &Vec<Element>) -> FfiSpan<Element> {
        FfiSpan::of(lent)
    }

    unsafe fn receive_return(returned: FfiBuf) -> Result<Vec<Element>, Rejected> {
        if returned.holds_vec_of::<Element>() {
            return Ok(unsafe { returned.into_vec::<Element>() });
        }
        let bytes = unsafe { returned.as_byte_slice() };
        unsafe { Self::receive_bytes(FfiSpan::of(bytes)) }
    }
}

unsafe impl<Element: Copy> CrossingRef for DirectSlice<Element> {
    type Target = [Element];
    const KIND: u8 = kind::SPAN;
    type Param = FfiSpan<Element>;
    type Held = FfiSpan<Element>;

    #[inline(always)]
    unsafe fn hold(param: FfiSpan<Element>) -> Result<FfiSpan<Element>, Rejected> {
        param.checked()
    }

    #[inline(always)]
    fn borrow(held: &FfiSpan<Element>) -> &[Element] {
        unsafe { held.as_slice() }
    }
}

unsafe impl<Element: Copy> LendingRef for DirectSlice<Element> {
    type Lent = FfiSpan<Element>;
    type OutOfRustParam = FfiSpan<Element>;

    #[inline(always)]
    fn lend(value: &[Element]) -> FfiSpan<Element> {
        FfiSpan::of(value)
    }

    #[inline(always)]
    fn lent_param(lent: &FfiSpan<Element>) -> FfiSpan<Element> {
        *lent
    }
}

unsafe impl<Element: Copy> CrossingMut for DirectSliceMut<Element> {
    type Target = [Element];
    const KIND: u8 = kind::SPAN_MUT;
    type Param = FfiSpanMut<Element>;
    type Held = FfiSpanMut<Element>;

    #[inline(always)]
    unsafe fn hold(param: FfiSpanMut<Element>) -> Result<FfiSpanMut<Element>, Rejected> {
        param.checked()
    }

    #[inline(always)]
    fn borrow_mut(held: &mut FfiSpanMut<Element>) -> &mut [Element] {
        unsafe { held.as_mut_slice() }
    }

    #[inline(always)]
    unsafe fn write_back(_: FfiSpanMut<Element>, _: FfiSpanMut<Element>) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq)]
    #[repr(C)]
    struct Triple {
        first: u32,
        second: u32,
        third: u32,
    }

    fn host_buffer(bytes: &[u8], capacity: usize) -> FfiBuf {
        let layout = std::alloc::Layout::from_size_align(capacity, 8).expect("host layout");
        let pointer = unsafe { std::alloc::alloc(layout) };
        unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer, bytes.len()) };
        unsafe { FfiBuf::from_raw_parts(pointer, bytes.len(), capacity, 8) }
    }

    #[test]
    fn a_returned_vec_in_a_host_buffer_is_copied_out() {
        let triple = Triple {
            first: 1,
            second: 2,
            third: 3,
        };
        let bytes = [1u32, 2, 3].map(u32::to_ne_bytes).concat();

        let received =
            unsafe { <DirectVec<Triple> as Crossing>::receive_return(host_buffer(&bytes, 64)) }
                .expect("whole elements are received");

        assert_eq!(received, vec![triple]);
    }

    #[test]
    fn a_returned_vec_that_splits_an_element_is_rejected() {
        let received =
            unsafe { <DirectVec<u32> as Crossing>::receive_return(host_buffer(&[0; 10], 64)) };

        assert!(matches!(received, Err(Rejected::Invalid(_))));
    }

    #[test]
    fn a_returned_vec_with_its_own_layout_is_taken_over() {
        let values = vec![1u64, 2, 3];
        let pointer = values.as_ptr();

        let received =
            unsafe { <DirectVec<u64> as Crossing>::receive_return(FfiBuf::from_vec(values)) }
                .expect("own layout is received");

        assert_eq!(received.as_ptr(), pointer);
        assert_eq!(received, vec![1, 2, 3]);
    }

    #[test]
    fn a_borrowed_slice_is_lent_in_place() {
        let readings = [1.5_f64, 2.5, 4.0];

        let lent = <DirectSlice<f64> as LendingRef>::lend(&readings);
        let param = <DirectSlice<f64> as LendingRef>::lent_param(&lent);

        assert_eq!(param.ptr, readings.as_ptr());
        assert_eq!(param.len, readings.len());
    }

    #[test]
    fn a_lent_vector_is_received_as_a_parameter() {
        let readings = vec![1.5_f64, 2.5, 4.0];

        let lent = <DirectVec<f64> as Crossing>::lend(readings.clone());
        let param = <DirectVec<f64> as Crossing>::lent_param(&lent);
        let received = unsafe { <DirectVec<f64> as Crossing>::receive_param(param) };

        assert_eq!(received.unwrap(), readings);
    }

    #[test]
    fn an_owned_vector_checks_null_against_the_element_count() {
        let empty = FfiSpan::<u32>::empty();
        let received = unsafe { DirectVec::receive_param(empty) }.unwrap();
        assert!(received.is_empty());

        let missing = FfiSpan { len: 1, ..empty };
        assert!(matches!(
            unsafe { DirectVec::receive_param(missing) },
            Err(Rejected::NullPointer)
        ));
    }

    #[test]
    fn a_returned_vector_is_received_back_without_copying() {
        let readings = vec![3_u32, 5, 8];
        let address = readings.as_ptr();

        let returned = <DirectVec<u32> as Crossing>::send_return(readings);
        let received = unsafe { <DirectVec<u32> as Crossing>::receive_return(returned) }.unwrap();

        assert_eq!(received, [3, 5, 8]);
        assert_eq!(received.as_ptr(), address);
    }

    #[test]
    fn a_borrowed_slice_points_at_the_callers_elements() {
        let readings = [7_i16, -2];

        let held =
            unsafe { <DirectSlice<i16> as CrossingRef>::hold(FfiSpan::of(&readings)) }.unwrap();
        let borrowed = <DirectSlice<i16> as CrossingRef>::borrow(&held);

        assert_eq!(borrowed, [7, -2]);
        assert_eq!(borrowed.as_ptr(), readings.as_ptr());
    }

    #[test]
    fn a_mutable_slice_writes_into_the_callers_elements() {
        let mut readings = [1_u64, 2, 3];
        let param = FfiSpanMut::of(&mut readings);

        let mut held = unsafe { <DirectSliceMut<u64> as CrossingMut>::hold(param) }.unwrap();
        <DirectSliceMut<u64> as CrossingMut>::borrow_mut(&mut held)
            .iter_mut()
            .for_each(|reading| *reading *= 10);
        unsafe { <DirectSliceMut<u64> as CrossingMut>::write_back(held, param) };

        assert_eq!(readings, [10, 20, 30]);
    }

    #[test]
    fn returned_bytes_that_split_an_element_are_rejected() {
        let bytes = [1_u8, 0, 0, 0, 2, 0, 0];

        let received = unsafe { DirectVec::<u32>::receive_bytes(FfiSpan::of(&bytes)) };

        assert!(matches!(
            received,
            Err(Rejected::Invalid(invalid)) if matches!(*invalid, Invalid::PartialElement {
                byte_count: 7,
                element_size: 4
            })
        ));
    }

    #[test]
    fn returned_bytes_are_copied_into_whole_elements() {
        let bytes = [1_u8, 0, 0, 0, 2, 0, 0, 0];

        let received = unsafe { DirectVec::<u32>::receive_bytes(FfiSpan::of(&bytes)) };

        assert_eq!(received.unwrap(), [1, 2]);
    }

    #[test]
    fn an_empty_null_slice_is_an_empty_borrow() {
        let held = unsafe { <DirectSlice<f32> as CrossingRef>::hold(FfiSpan::empty()) }.unwrap();

        assert!(<DirectSlice<f32> as CrossingRef>::borrow(&held).is_empty());
    }

    #[test]
    fn a_null_slice_that_claims_elements_is_rejected() {
        let param = FfiSpan::<f32> {
            ptr: core::ptr::null(),
            len: 3,
        };

        let held = unsafe { <DirectSlice<f32> as CrossingRef>::hold(param) };

        assert!(matches!(held, Err(Rejected::NullPointer)));
    }
}
