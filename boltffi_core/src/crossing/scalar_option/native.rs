use super::ScalarOption;
use crate::crossing::{Crossing, Number, Rejected, kind};
use crate::types::FfiOption;

unsafe impl<Value: Number> Crossing for ScalarOption<Value> {
    type Value = Option<Value>;
    const KIND: u8 = kind::option(<Value as Number>::KIND);
    type IntoRustParam = FfiOption<Value>;
    type OutOfRustReturn = FfiOption<Value>;
    type OutOfRustParam = FfiOption<Value>;
    type Lent = Option<Value>;
    type IntoRustReturn = FfiOption<Value>;

    #[inline(always)]
    unsafe fn receive_param(param: FfiOption<Value>) -> Result<Option<Value>, Rejected> {
        Ok(param.into_option())
    }

    #[inline(always)]
    fn send_return(value: Option<Value>) -> FfiOption<Value> {
        value.into()
    }

    fn rejected_return() -> FfiOption<Value> {
        FfiOption::none()
    }

    #[inline(always)]
    fn lend(value: Option<Value>) -> Option<Value> {
        value
    }

    #[inline(always)]
    fn lent_param(lent: &Option<Value>) -> FfiOption<Value> {
        (*lent).into()
    }

    #[inline(always)]
    unsafe fn receive_return(returned: FfiOption<Value>) -> Result<Option<Value>, Rejected> {
        Ok(returned.into_option())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_present_number_crosses_with_its_flag() {
        let returned = <ScalarOption<f64> as Crossing>::send_return(Some(1.25));

        let received = unsafe { <ScalarOption<f64> as Crossing>::receive_return(returned) };
        assert_eq!(received.unwrap(), Some(1.25));
    }

    #[test]
    fn an_absent_number_crosses_as_absent() {
        let lent = <ScalarOption<u16> as Crossing>::lend(None);
        let param = <ScalarOption<u16> as Crossing>::lent_param(&lent);

        let received = unsafe { <ScalarOption<u16> as Crossing>::receive_param(param) };
        assert_eq!(received.unwrap(), None);
    }
}
