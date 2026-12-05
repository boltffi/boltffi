use super::super::{Crossing, CrossingMut, CrossingRef, LendingRef, Rejected};
use super::{DeclaredRecord, DirectRecord};

unsafe impl<Record: DeclaredRecord + Copy> Crossing for DirectRecord<Record> {
    type Value = Record;
    const KIND: u8 = Self::MEMORY_KIND;
    type IntoRustParam = *const u8;
    type OutOfRustReturn = Record;
    type OutOfRustParam = *const u8;
    type Lent = Record;
    type IntoRustReturn = Record;

    #[inline(always)]
    unsafe fn receive_param(param: *const u8) -> Result<Record, Rejected> {
        match param.is_null() {
            true => Err(Rejected::NullPointer),
            false => Ok(unsafe { param.cast::<Record>().read_unaligned() }),
        }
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
    fn lent_param(lent: &Record) -> *const u8 {
        (lent as *const Record).cast()
    }

    #[inline(always)]
    unsafe fn receive_return(returned: Record) -> Result<Record, Rejected> {
        Ok(returned)
    }
}

unsafe impl<Record: DeclaredRecord + Copy> CrossingRef for DirectRecord<Record> {
    type Target = Record;
    const KIND: u8 = Self::MEMORY_KIND;
    type Param = *const u8;
    type Held = Record;

    #[inline(always)]
    unsafe fn hold(param: *const u8) -> Result<Record, Rejected> {
        unsafe { <Self as Crossing>::receive_param(param) }
    }

    #[inline(always)]
    fn borrow(held: &Record) -> &Record {
        held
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
    type Param = *mut u8;
    type Held = Record;

    #[inline(always)]
    unsafe fn hold(param: *mut u8) -> Result<Record, Rejected> {
        unsafe { <Self as Crossing>::receive_param(param.cast_const()) }
    }

    #[inline(always)]
    fn borrow_mut(held: &mut Record) -> &mut Record {
        held
    }

    unsafe fn write_back(held: Record, param: *mut u8) {
        unsafe { param.cast::<Record>().write_unaligned(held) };
    }
}
