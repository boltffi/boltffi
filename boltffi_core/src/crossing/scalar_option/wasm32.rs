use super::ScalarOption;
use crate::crossing::{Crossing, Number, Rejected, kind};
use crate::wasm::write_option_f64_presence;

/// A number whose `Option` crosses wasm32 in one slot JavaScript reads as a
/// number, with a value no number of its type takes standing for `None`.
///
/// An `f64` takes every `f64`, so its parameters cross as their bits beside
/// the bit pattern no NaN canonicalizes to, and a Rust function returns it
/// as itself, writing a presence flag beside a NaN.
pub trait NumberSlot: Copy {
    type Slot: Copy;

    fn into_slot(value: Option<Self>) -> Self::Slot;

    fn from_slot(slot: Self::Slot) -> Option<Self>;

    fn returned(value: Option<Self>) -> f64;
}

macro_rules! integer_slot {
    ($($integer:ty),* $(,)?) => {
        $(
            impl NumberSlot for $integer {
                type Slot = f64;

                #[inline(always)]
                fn into_slot(value: Option<Self>) -> f64 {
                    value.map_or(f64::NAN, |integer| integer as f64)
                }

                #[inline(always)]
                fn from_slot(slot: f64) -> Option<Self> {
                    (!slot.is_nan()).then_some(slot as Self)
                }

                #[inline(always)]
                fn returned(value: Option<Self>) -> f64 {
                    Self::into_slot(value)
                }
            }
        )*
    };
}

integer_slot!(i8, u8, i16, u16, i32, u32, isize, usize);

impl NumberSlot for bool {
    type Slot = f64;

    #[inline(always)]
    fn into_slot(value: Option<Self>) -> f64 {
        value.map_or(f64::NAN, |flag| if flag { 1.0 } else { 0.0 })
    }

    #[inline(always)]
    fn from_slot(slot: f64) -> Option<Self> {
        (!slot.is_nan()).then_some(slot != 0.0)
    }

    #[inline(always)]
    fn returned(value: Option<Self>) -> f64 {
        Self::into_slot(value)
    }
}

impl NumberSlot for f64 {
    type Slot = u64;

    #[inline(always)]
    fn into_slot(value: Option<Self>) -> u64 {
        match value {
            Some(number) if number.is_nan() => f64::NAN.to_bits(),
            Some(number) => number.to_bits(),
            None => u64::MAX,
        }
    }

    #[inline(always)]
    fn from_slot(slot: u64) -> Option<Self> {
        (slot != u64::MAX).then(|| f64::from_bits(slot))
    }

    #[inline(always)]
    fn returned(value: Option<Self>) -> f64 {
        match value {
            Some(number) => {
                if number.is_nan() {
                    write_option_f64_presence(true);
                }
                number
            }
            None => {
                write_option_f64_presence(false);
                f64::NAN
            }
        }
    }
}

unsafe impl<Value: NumberSlot + Number> Crossing for ScalarOption<Value> {
    type Value = Option<Value>;
    const KIND: u8 = kind::option(<Value as Number>::KIND);
    type IntoRustParam = Value::Slot;
    type OutOfRustReturn = f64;
    type OutOfRustParam = Value::Slot;
    type Lent = Option<Value>;
    type IntoRustReturn = Value::Slot;

    #[inline(always)]
    unsafe fn receive_param(param: Value::Slot) -> Result<Option<Value>, Rejected> {
        Ok(Value::from_slot(param))
    }

    #[inline(always)]
    fn send_return(value: Option<Value>) -> f64 {
        Value::returned(value)
    }

    fn rejected_return() -> f64 {
        Value::returned(None)
    }

    #[inline(always)]
    fn lend(value: Option<Value>) -> Option<Value> {
        value
    }

    #[inline(always)]
    fn lent_param(lent: &Option<Value>) -> Value::Slot {
        Value::into_slot(*lent)
    }

    #[inline(always)]
    unsafe fn receive_return(returned: Value::Slot) -> Result<Option<Value>, Rejected> {
        Ok(Value::from_slot(returned))
    }
}
