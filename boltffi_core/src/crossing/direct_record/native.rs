use core::ptr::NonNull;

use super::super::{Crossing, CrossingMut, CrossingRef, Rejected, present};
use super::{DeclaredRecord, DirectRecord};

unsafe impl<Record: DeclaredRecord> Crossing for DirectRecord<Record> {
    type Value = Record;
    const KIND: u8 = Self::MEMORY_KIND;
    type IntoRustParam = Record;
    type OutOfRustReturn = Record;
    type OutOfRustParam = Record;
    type Lent = Record;
    type IntoRustReturn = Record;

    #[inline(always)]
    unsafe fn receive_param(param: Record) -> Result<Record, Rejected> {
        Ok(param)
    }

    #[inline(always)]
    fn send_return(value: Record) -> Record {
        value
    }

    fn rejected_return() -> Record {
        Self::zeroed()
    }

    #[inline(always)]
    fn lend(value: Record) -> Record {
        value
    }

    #[inline(always)]
    fn lent_param(lent: &Record) -> Record {
        unsafe { core::ptr::read(lent) }
    }

    #[inline(always)]
    unsafe fn receive_return(returned: Record) -> Result<Record, Rejected> {
        Ok(returned)
    }
}

unsafe impl<Record: DeclaredRecord> CrossingRef for DirectRecord<Record> {
    type Target = Record;
    const KIND: u8 = Self::MEMORY_KIND;
    type Param = *const Record;
    type Held = NonNull<Record>;

    #[inline(always)]
    unsafe fn hold(param: *const Record) -> Result<NonNull<Record>, Rejected> {
        present(NonNull::new(param.cast_mut()), Rejected::NullPointer)
    }

    #[inline(always)]
    fn borrow(held: &NonNull<Record>) -> &Record {
        unsafe { held.as_ref() }
    }
}

unsafe impl<Record: DeclaredRecord> CrossingMut for DirectRecord<Record> {
    type Target = Record;
    const KIND: u8 = Self::MEMORY_KIND;
    type Param = *mut Record;
    type Held = NonNull<Record>;

    #[inline(always)]
    unsafe fn hold(param: *mut Record) -> Result<NonNull<Record>, Rejected> {
        present(NonNull::new(param), Rejected::NullPointer)
    }

    #[inline(always)]
    fn borrow_mut(held: &mut NonNull<Record>) -> &mut Record {
        unsafe { held.as_mut() }
    }

    #[inline(always)]
    unsafe fn write_back(_: NonNull<Record>, _: *mut Record) {}
}
