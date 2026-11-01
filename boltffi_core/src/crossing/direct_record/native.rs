use core::ptr::NonNull;

use super::super::{Crossing, CrossingMut, CrossingRef, LendingRef, Rejected, present};
use super::{DeclaredRecord, DirectRecord};

unsafe impl<Record: DeclaredRecord + Copy> Crossing for DirectRecord<Record> {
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
        *lent
    }

    #[inline(always)]
    unsafe fn receive_return(returned: Record) -> Result<Record, Rejected> {
        Ok(returned)
    }
}

unsafe impl<Record: DeclaredRecord + Copy> CrossingRef for DirectRecord<Record> {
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

unsafe impl<Record: DeclaredRecord + Copy> LendingRef for DirectRecord<Record> {
    type Lent = <Self as Crossing>::Lent;
    type OutOfRustParam = <Self as Crossing>::OutOfRustParam;

    #[inline(always)]
    fn lend(value: &Record) -> Self::Lent {
        <Self as Crossing>::lend(*value)
    }

    #[inline(always)]
    fn lent_param(lent: &Self::Lent) -> Self::OutOfRustParam {
        <Self as Crossing>::lent_param(lent)
    }
}

unsafe impl<Record: DeclaredRecord + Copy> CrossingMut for DirectRecord<Record> {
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
