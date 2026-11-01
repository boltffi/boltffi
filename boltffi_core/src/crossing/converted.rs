use core::fmt::Debug;
use core::marker::PhantomData;

use super::{Crossing, Rejected};
use crate::custom_ffi::CustomType;

/// A custom type that crosses as its representation, converted on each side.
///
/// `Home` is the anchor of the crate that registered the conversions, and
/// `ReprWay` the way the representation crosses, so the custom crosses in
/// its representation's slots.
pub struct Converted<Value, Home, ReprWay>(PhantomData<(Value, Home, ReprWay)>);

type Repr<Home, Value> = <Value as CustomType<Home>>::Repr;

fn convert<Home, Value>(repr: Repr<Home, Value>) -> Result<Value, Rejected>
where
    Value: CustomType<Home>,
    Value::Error: Debug,
{
    Value::try_from_ffi(repr).map_err(Rejected::conversion)
}

unsafe impl<Value, Home, ReprWay> Crossing for Converted<Value, Home, ReprWay>
where
    Value: CustomType<Home>,
    Value::Error: Debug,
    ReprWay: Crossing<Value = Repr<Home, Value>>,
{
    type Value = Value;
    const KIND: u8 = ReprWay::KIND;
    type IntoRustParam = ReprWay::IntoRustParam;
    type OutOfRustReturn = ReprWay::OutOfRustReturn;
    type OutOfRustParam = ReprWay::OutOfRustParam;
    type Lent = ReprWay::Lent;
    type IntoRustReturn = ReprWay::IntoRustReturn;

    unsafe fn receive_param(param: Self::IntoRustParam) -> Result<Value, Rejected> {
        unsafe { ReprWay::receive_param(param) }.and_then(convert::<Home, Value>)
    }

    fn send_return(value: Value) -> Self::OutOfRustReturn {
        ReprWay::send_return(Value::into_ffi(&value))
    }

    fn rejected_return() -> Self::OutOfRustReturn {
        ReprWay::rejected_return()
    }

    fn lend(value: Value) -> Self::Lent {
        ReprWay::lend(Value::into_ffi(&value))
    }

    fn lent_param(lent: &Self::Lent) -> Self::OutOfRustParam {
        ReprWay::lent_param(lent)
    }

    unsafe fn receive_return(returned: Self::IntoRustReturn) -> Result<Value, Rejected> {
        unsafe { ReprWay::receive_return(returned) }.and_then(convert::<Home, Value>)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crossing::{Direct, Invalid};

    enum Home {}

    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Millis(i64);

    type Timestamp = Converted<Millis, Home, Direct<i64>>;

    impl CustomType<Home> for Millis {
        type Repr = i64;
        type Error = String;

        fn into_ffi(value: &Self) -> i64 {
            value.0
        }

        fn try_from_ffi(repr: i64) -> Result<Self, String> {
            (repr >= 0)
                .then_some(Millis(repr))
                .ok_or_else(|| format!("{repr} is before the epoch"))
        }
    }

    #[test]
    fn a_custom_value_crosses_as_its_representation() {
        let returned = <Timestamp as Crossing>::send_return(Millis(41));

        assert_eq!(returned, 41);
        let received = unsafe { <Timestamp as Crossing>::receive_param(41) };
        assert_eq!(received.unwrap(), Millis(41));
    }

    #[test]
    fn a_representation_the_conversion_refuses_is_rejected() {
        let received = unsafe { <Timestamp as Crossing>::receive_param(-1) };

        assert!(
            matches!(received, Err(Rejected::Invalid(invalid)) if matches!(&*invalid, Invalid::Conversion(reason) if reason.contains("before the epoch")))
        );
    }
}
