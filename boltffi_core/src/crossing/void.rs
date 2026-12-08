use super::{Crossing, Rejected, kind};

/// The unit value, which crosses as nothing.
pub enum Void {}

unsafe impl Crossing for Void {
    type Value = ();
    const KIND: u8 = kind::VOID;
    type IntoRustParam = ();
    type OutOfRustReturn = ();
    type OutOfRustParam = ();
    type Lent = ();
    type IntoRustReturn = ();

    #[inline(always)]
    unsafe fn receive_param(_: ()) -> Result<(), Rejected> {
        Ok(())
    }

    #[inline(always)]
    fn send_return(_: ()) {}

    fn rejected_return() {}

    #[inline(always)]
    fn lend(_: ()) {}

    #[inline(always)]
    fn lent_param(_: &()) {}

    #[inline(always)]
    unsafe fn receive_return(_: ()) -> Result<(), Rejected> {
        Ok(())
    }
}
