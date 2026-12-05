use core::marker::PhantomData;
#[cfg(any(not(target_arch = "wasm32"), target_os = "wasi"))]
use core::ptr::NonNull;

#[cfg(any(not(target_arch = "wasm32"), target_os = "wasi"))]
use super::present;
use super::{Crossing, CrossingMut, CrossingRef, LendingRef, Rejected, kind};

/// A number or `bool` that crosses as itself, in every position.
///
/// On wasm32 a mutable borrow crosses by value too: a JavaScript number has
/// no address to write back to, so the change stays in Rust.
pub struct Direct<Value>(PhantomData<Value>);

/// A number or `bool`: a value that crosses as itself.
pub trait Number: Copy + Default {
    const KIND: u8;
}

macro_rules! numbers {
    ($($number:ty => $kind:ident),* $(,)?) => {$(
        impl Number for $number {
            const KIND: u8 = kind::$kind;
        }
    )*};
}

numbers!(
    bool => BOOL,
    i8 => I8,
    u8 => U8,
    i16 => I16,
    u16 => U16,
    i32 => I32,
    u32 => U32,
    i64 => I64,
    u64 => U64,
    isize => ISIZE,
    usize => USIZE,
    f32 => F32,
    f64 => F64,
);

/// A way that carries a value as one number: a number as itself, or a
/// C-style enum as its discriminant.
///
/// Every number way crosses the same way in every position; only the mapping
/// between the value and its number differs.
pub trait NumberWay {
    type Value;
    type Number: Copy + Default;
    const KIND: u8;

    fn number(value: &Self::Value) -> Self::Number;

    fn value(number: Self::Number) -> Result<Self::Value, Rejected>;
}

impl<Value: Number> NumberWay for Direct<Value> {
    type Value = Value;
    type Number = Value;
    const KIND: u8 = Value::KIND;

    #[inline(always)]
    fn number(value: &Value) -> Value {
        *value
    }

    #[inline(always)]
    fn value(number: Value) -> Result<Value, Rejected> {
        Ok(number)
    }
}

unsafe impl<Way: NumberWay> Crossing for Way {
    type Value = Way::Value;
    const KIND: u8 = Way::KIND;
    type IntoRustParam = Way::Number;
    type OutOfRustReturn = Way::Number;
    type OutOfRustParam = Way::Number;
    type Lent = Way::Number;
    type IntoRustReturn = Way::Number;

    #[inline(always)]
    unsafe fn receive_param(param: Way::Number) -> Result<Way::Value, Rejected> {
        Way::value(param)
    }

    #[inline(always)]
    fn send_return(value: Way::Value) -> Way::Number {
        Way::number(&value)
    }

    fn rejected_return() -> Way::Number {
        Way::Number::default()
    }

    #[inline(always)]
    fn lend(value: Way::Value) -> Way::Number {
        Way::number(&value)
    }

    #[inline(always)]
    fn lent_param(lent: &Way::Number) -> Way::Number {
        *lent
    }

    #[inline(always)]
    unsafe fn receive_return(returned: Way::Number) -> Result<Way::Value, Rejected> {
        Way::value(returned)
    }
}

unsafe impl<Way: NumberWay> CrossingRef for Way {
    type Target = Way::Value;
    const KIND: u8 = Way::KIND;
    type Param = Way::Number;
    type Held = Way::Value;

    #[inline(always)]
    unsafe fn hold(param: Way::Number) -> Result<Way::Value, Rejected> {
        Way::value(param)
    }

    #[inline(always)]
    fn borrow(held: &Way::Value) -> &Way::Value {
        held
    }
}

unsafe impl<Way: NumberWay> LendingRef for Way {
    type Lent = Way::Number;
    type OutOfRustParam = Way::Number;

    #[inline(always)]
    fn lend(value: &Way::Value) -> Way::Number {
        Way::number(value)
    }

    #[inline(always)]
    fn lent_param(lent: &Way::Number) -> Way::Number {
        *lent
    }
}

#[cfg(any(not(target_arch = "wasm32"), target_os = "wasi"))]
unsafe impl<Way: NumberWay> CrossingMut for Way {
    type Target = Way::Value;
    const KIND: u8 = Way::KIND;
    type Param = *mut Way::Number;
    type Held = Way::Value;

    unsafe fn hold(param: *mut Way::Number) -> Result<Way::Value, Rejected> {
        present(NonNull::new(param), Rejected::NullPointer)
            .and_then(|number| Way::value(unsafe { number.read() }))
    }

    #[inline(always)]
    fn borrow_mut(held: &mut Way::Value) -> &mut Way::Value {
        held
    }

    unsafe fn write_back(held: Way::Value, param: *mut Way::Number) {
        unsafe { param.write(Way::number(&held)) };
    }
}

#[cfg(all(target_arch = "wasm32", not(target_os = "wasi")))]
unsafe impl<Way: NumberWay> CrossingMut for Way {
    type Target = Way::Value;
    const KIND: u8 = Way::KIND;
    type Param = Way::Number;
    type Held = Way::Value;

    #[inline(always)]
    unsafe fn hold(param: Way::Number) -> Result<Way::Value, Rejected> {
        Way::value(param)
    }

    #[inline(always)]
    fn borrow_mut(held: &mut Way::Value) -> &mut Way::Value {
        held
    }

    #[inline(always)]
    unsafe fn write_back(_: Way::Value, _: Way::Number) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_crosses_as_itself() {
        let received = unsafe { <Direct<f64> as Crossing>::receive_param(2.5) }.unwrap();

        assert_eq!(received, 2.5);
        assert_eq!(<Direct<f64> as Crossing>::send_return(4.0), 4.0);
        assert_eq!(<Direct<u32> as Crossing>::rejected_return(), 0);
    }

    #[test]
    fn a_mutable_number_is_written_back_to_the_caller() {
        let mut caller_value = 3_i32;
        let param = &mut caller_value as *mut i32;

        let mut held = unsafe { <Direct<i32> as CrossingMut>::hold(param) }.unwrap();
        *<Direct<i32> as CrossingMut>::borrow_mut(&mut held) += 4;
        unsafe { <Direct<i32> as CrossingMut>::write_back(held, param) };

        assert_eq!(caller_value, 7);
    }

    #[test]
    fn a_null_mutable_number_is_rejected() {
        let held = unsafe { <Direct<i32> as CrossingMut>::hold(core::ptr::null_mut()) };

        assert!(matches!(held, Err(Rejected::NullPointer)));
    }
}
