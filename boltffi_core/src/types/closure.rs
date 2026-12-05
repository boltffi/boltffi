use core::ffi::c_void;
use core::ptr;

use crate::NativeCallbackOwner;

/// Frees the state a closure closes over.
pub type FfiRelease = unsafe extern "C" fn(*mut c_void);

/// A closure crossing the boundary as one value.
///
/// `call` runs the closure with `context` as its first argument, and
/// `release` frees `context` once the receiving side drops the closure.
/// A nullable closure is `FfiClosure<Option<Call>, Option<FfiRelease>>`,
/// which holds null in both functions when no closure was passed.
#[repr(C)]
pub struct FfiClosure<Call, Release = FfiRelease> {
    call: Call,
    context: *mut c_void,
    release: Release,
}

impl<Call> FfiClosure<Call> {
    pub fn new(call: Call, context: *mut c_void, release: FfiRelease) -> Self {
        Self {
            call,
            context,
            release,
        }
    }

    /// Takes ownership of the closure state, which the returned owner
    /// releases when dropped.
    pub fn into_owned(self) -> (Call, NativeCallbackOwner) {
        (
            self.call,
            NativeCallbackOwner::new(self.context, self.release),
        )
    }
}

impl<Call> FfiClosure<Option<Call>, Option<FfiRelease>> {
    pub fn absent() -> Self {
        Self {
            call: None,
            context: ptr::null_mut(),
            release: None,
        }
    }

    pub fn present(closure: FfiClosure<Call>) -> Self {
        Self {
            call: Some(closure.call),
            context: closure.context,
            release: Some(closure.release),
        }
    }

    /// Returns the closure, or `None` when foreign code passed none.
    pub fn into_present(self) -> Option<FfiClosure<Call>> {
        match (self.call, self.release) {
            (Some(call), Some(release)) => Some(FfiClosure::new(call, self.context, release)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use core::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    static RELEASED: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "C" fn count_release(_: *mut c_void) {
        RELEASED.fetch_add(1, Ordering::SeqCst);
    }

    unsafe extern "C" fn double(_: *mut c_void, value: i32) -> i32 {
        value * 2
    }

    type Double = unsafe extern "C" fn(*mut c_void, i32) -> i32;

    #[test]
    fn an_owned_closure_releases_its_context_once_dropped() {
        let released = RELEASED.load(Ordering::SeqCst);
        let (call, owner) =
            FfiClosure::<Double>::new(double, ptr::null_mut(), count_release).into_owned();

        assert_eq!(unsafe { call(owner.context(), 21) }, 42);
        drop(owner);
        assert_eq!(RELEASED.load(Ordering::SeqCst), released + 1);
    }

    #[test]
    fn an_absent_nullable_closure_has_no_present_value() {
        assert!(
            FfiClosure::<Option<Double>, Option<FfiRelease>>::absent()
                .into_present()
                .is_none()
        );
    }

    #[test]
    fn a_present_nullable_closure_keeps_its_functions() {
        let closure = FfiClosure::present(FfiClosure::<Double>::new(
            double,
            ptr::null_mut(),
            count_release,
        ));
        let (call, owner) = closure
            .into_present()
            .expect("a present closure stays present")
            .into_owned();

        assert_eq!(unsafe { call(owner.context(), 4) }, 8);
    }
}
