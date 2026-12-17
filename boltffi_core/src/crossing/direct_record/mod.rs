use core::marker::PhantomData;

use super::{Crossing, LendingRef};

#[cfg(any(not(target_arch = "wasm32"), target_os = "wasi"))]
mod native;
#[cfg(all(target_arch = "wasm32", not(target_os = "wasi")))]
mod wasm32;

mod layout;

pub use layout::{FieldLayout, MemoryLayout, Offsets, Repr};

/// A record whose fields are all numbers, crossing as its own `#[repr(C)]`
/// memory.
///
/// Native code passes it by value and lends it by pointer. Wasm32 reaches
/// its bytes through a pointer into linear memory, which carries no
/// alignment promise, so the bytes are read and written unaligned.
pub struct DirectRecord<Record>(PhantomData<Record>);

unsafe impl<Record: DeclaredRecord> LendingRef for DirectRecord<Record> {
    type Lent = <Self as Crossing>::Lent;
    type OutOfRustParam = <Self as Crossing>::OutOfRustParam;

    #[inline(always)]
    fn lend(value: &Record) -> Self::Lent {
        <Self as Crossing>::lend(unsafe { core::ptr::read(value) })
    }

    #[inline(always)]
    fn lent_param(lent: &Self::Lent) -> Self::OutOfRustParam {
        <Self as Crossing>::lent_param(lent)
    }
}

/// A record `#[data]` declares, and whether it crosses as its own memory.
///
/// The record names its `repr` and the bytes each of its fields takes, and
/// [`MemoryLayout::of`] decides from them.
///
/// # Safety
///
/// The record must be `#[repr(C)]`, `REPR` must be the `repr` its source
/// writes, and `FIELDS` must hold, in declaration order, the
/// [`TypeDesc::FIELD`](crate::capture::TypeDesc::FIELD) of each field's
/// type. A record
/// that then crosses as its memory holds only fixed-width numbers and
/// `bool`, laid out the same under every supported native ABI, so no
/// padding is mistaken for a value and all-zero bytes are one of its values.
/// It must also be `Copy`, which `#[data]` checks, because its ways of
/// crossing copy it bit for bit.
pub unsafe trait DeclaredRecord: Sized {
    const REPR: &'static [Repr];

    const FIELDS: &'static [Option<FieldLayout>];

    const MEMORY: Option<MemoryLayout<'static>> = MemoryLayout::of(Self::REPR, Self::FIELDS);

    const CROSSES_AS_MEMORY: bool = Self::MEMORY.is_some();

    fn encode_memory(&self, buffer: &mut [u8]) -> usize {
        assert!(
            Self::CROSSES_AS_MEMORY,
            "a record crosses as its memory only when its fields allow it"
        );
        let size = core::mem::size_of::<Self>();
        let target = &mut buffer[..size];
        unsafe {
            core::ptr::copy_nonoverlapping(
                (self as *const Self).cast::<u8>(),
                target.as_mut_ptr(),
                size,
            );
        }
        size
    }

    fn decode_memory(buffer: &[u8]) -> Option<Self> {
        assert!(
            Self::CROSSES_AS_MEMORY,
            "a record crosses as its memory only when its fields allow it"
        );
        let bytes = buffer.get(..core::mem::size_of::<Self>())?;
        Some(unsafe { core::ptr::read_unaligned(bytes.as_ptr().cast::<Self>()) })
    }
}

/// A record's decision on crossing as its own memory, as a type.
pub struct Decided<const CROSSES_AS_MEMORY: bool>;

/// The way a record takes in one position, picked by its [`Decided`]
/// decision between the way it takes as memory and as an encoding.
///
/// # Example
///
/// A record `Leg` in a `Vec` crosses as
/// `<Decided<{ <Leg as DeclaredRecord>::CROSSES_AS_MEMORY }> as Choose<DirectVec<Leg>, Encoded<Vec<Leg>>>>::Way`.
pub trait Choose<InMemory, Encoded> {
    type Way;
}

impl<InMemory, Encoded> Choose<InMemory, Encoded> for Decided<true> {
    type Way = InMemory;
}

impl<InMemory, Encoded> Choose<InMemory, Encoded> for Decided<false> {
    type Way = Encoded;
}

/// Holds when `Record` may take the way its [`Decided`] decision picked: a
/// record that crosses as its own memory is copied, so it must be `Copy`.
pub trait Copied<Record> {}

impl<Record: Copy> Copied<Record> for Decided<true> {}

impl<Record> Copied<Record> for Decided<false> {}

impl<Record: DeclaredRecord> DirectRecord<Record> {
    const MEMORY_KIND: u8 = {
        assert!(
            Record::CROSSES_AS_MEMORY,
            "a record crosses as its memory only when its fields lay out the same on every target"
        );
        super::kind::RECORD
    };

    fn zeroed() -> Record {
        unsafe { core::mem::MaybeUninit::zeroed().assume_init() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crossing::{Crossing, CrossingMut, CrossingRef, Rejected};

    #[repr(C)]
    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Point {
        x: f64,
        y: f64,
    }

    unsafe impl DeclaredRecord for Point {
        const REPR: &'static [Repr] = &[];
        const FIELDS: &'static [Option<FieldLayout>] =
            &[Some(FieldLayout::scalar(8)), Some(FieldLayout::scalar(8))];
    }

    #[test]
    fn a_record_crossing_as_memory_writes_and_reads_its_own_bytes() {
        let mut buffer = [0_u8; 16];

        let written = Point { x: 1.5, y: -2.0 }.encode_memory(&mut buffer);

        assert_eq!(written, 16);
        assert_eq!(
            Point::decode_memory(&buffer),
            Some(Point { x: 1.5, y: -2.0 })
        );
    }

    #[test]
    fn a_buffer_shorter_than_the_record_reads_nothing() {
        assert_eq!(Point::decode_memory(&[0_u8; 15]), None);
    }

    #[test]
    fn a_record_is_returned_as_its_own_memory() {
        let returned = <DirectRecord<Point> as Crossing>::send_return(Point { x: 1.0, y: 2.0 });

        assert_eq!(returned, Point { x: 1.0, y: 2.0 });
    }

    #[test]
    fn a_borrowed_record_points_at_the_callers_record() {
        let caller_record = Point { x: 3.0, y: 4.0 };

        let held = unsafe { <DirectRecord<Point> as CrossingRef>::hold(&caller_record) }.unwrap();

        assert!(core::ptr::eq(
            <DirectRecord<Point> as CrossingRef>::borrow(&held),
            &caller_record
        ));
    }

    #[test]
    fn a_mutable_record_is_changed_in_place() {
        let mut caller_record = Point { x: 3.0, y: 4.0 };
        let param = &mut caller_record as *mut Point;

        let mut held = unsafe { <DirectRecord<Point> as CrossingMut>::hold(param) }.unwrap();
        <DirectRecord<Point> as CrossingMut>::borrow_mut(&mut held).x = 9.0;
        unsafe { <DirectRecord<Point> as CrossingMut>::write_back(held, param) };

        assert_eq!(caller_record, Point { x: 9.0, y: 4.0 });
    }

    #[test]
    fn a_null_borrowed_record_is_rejected() {
        let held = unsafe { <DirectRecord<Point> as CrossingRef>::hold(core::ptr::null()) };

        assert!(matches!(held, Err(Rejected::NullPointer)));
    }
}
