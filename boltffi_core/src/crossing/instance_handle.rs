use core::marker::PhantomData;
use core::ptr::NonNull;

use super::{
    Crossing, CrossingMut, CrossingRef, Rejected, RetainingMut, RetainingRef, kind, present,
};
use crate::instance::{Instance, Retained};

#[cfg(any(not(target_arch = "wasm32"), target_os = "wasi"))]
type Carrier = u64;
#[cfg(all(target_arch = "wasm32", not(target_os = "wasi")))]
type Carrier = u32;

/// An exported class that crosses as a handle to its [`Instance`].
///
/// A handle crossing by value moves the class: into Rust, the handle is
/// released and the class taken out; out of Rust, the class moves behind a
/// new handle that foreign code owns. A borrowed handle reaches the class in
/// place.
pub struct InstanceHandle<Class>(PhantomData<Class>);

/// An `Option` of an exported class that crosses as a handle, null for `None`.
pub struct OptionalInstanceHandle<Class>(PhantomData<Class>);

impl<Class> InstanceHandle<Class> {
    #[inline(always)]
    fn instance(handle: Carrier) -> Result<NonNull<Instance<Class>>, Rejected> {
        present(
            NonNull::new(handle as usize as *mut Instance<Class>),
            Rejected::NullPointer,
        )
    }

    unsafe fn take(handle: Carrier) -> Result<Class, Rejected> {
        let instance = Self::instance(handle)?;
        present(
            unsafe { Instance::take(instance.as_ptr()) },
            Rejected::ReleasedHandle,
        )
    }

    fn handle(value: Class) -> Carrier {
        Instance::new(value) as usize as Carrier
    }
}

unsafe impl<Class> Crossing for InstanceHandle<Class> {
    type Value = Class;
    const KIND: u8 = kind::HANDLE;
    type IntoRustParam = Carrier;
    type OutOfRustReturn = Carrier;
    type OutOfRustParam = Carrier;
    type Lent = Carrier;
    type IntoRustReturn = Carrier;

    unsafe fn receive_param(param: Carrier) -> Result<Class, Rejected> {
        unsafe { Self::take(param) }
    }

    fn send_return(value: Class) -> Carrier {
        Self::handle(value)
    }

    fn rejected_return() -> Carrier {
        0
    }

    fn lend(value: Class) -> Carrier {
        Self::handle(value)
    }

    #[inline(always)]
    fn lent_param(lent: &Carrier) -> Carrier {
        *lent
    }

    unsafe fn receive_return(returned: Carrier) -> Result<Class, Rejected> {
        unsafe { Self::take(returned) }
    }
}

unsafe impl<Class> CrossingRef for InstanceHandle<Class> {
    type Target = Class;
    const KIND: u8 = kind::HANDLE;
    type Param = Carrier;
    type Held = NonNull<Instance<Class>>;

    #[inline(always)]
    unsafe fn hold(param: Carrier) -> Result<NonNull<Instance<Class>>, Rejected> {
        Self::instance(param)
    }

    #[inline(always)]
    fn borrow(held: &NonNull<Instance<Class>>) -> &Class {
        unsafe { Instance::shared(held.as_ptr()) }
    }
}

unsafe impl<Class: 'static> RetainingRef for InstanceHandle<Class> {
    type Retained = Retained<Class>;

    unsafe fn retain(param: Carrier) -> Result<Retained<Class>, Rejected> {
        let instance = Self::instance(param)?;
        present(
            unsafe { Instance::retain(instance.as_ptr()) },
            Rejected::ReleasedHandle,
        )
    }

    fn borrow_retained(retained: &Retained<Class>) -> &Class {
        retained.shared()
    }
}

unsafe impl<Class> CrossingMut for InstanceHandle<Class> {
    type Target = Class;
    const KIND: u8 = kind::HANDLE;
    type Param = Carrier;
    type Held = NonNull<Instance<Class>>;

    #[inline(always)]
    unsafe fn hold(param: Carrier) -> Result<NonNull<Instance<Class>>, Rejected> {
        Self::instance(param)
    }

    #[inline(always)]
    fn borrow_mut(held: &mut NonNull<Instance<Class>>) -> &mut Class {
        unsafe { Instance::mutable(held.as_ptr()) }
    }

    #[inline(always)]
    unsafe fn write_back(_: NonNull<Instance<Class>>, _: Carrier) {}
}

unsafe impl<Class: 'static> RetainingMut for InstanceHandle<Class> {
    type Retained = Retained<Class>;

    unsafe fn retain(param: Carrier) -> Result<Retained<Class>, Rejected> {
        unsafe { <Self as RetainingRef>::retain(param) }
    }

    fn borrow_retained(retained: &mut Retained<Class>) -> &mut Class {
        retained.mutable()
    }
}

unsafe impl<Class> Crossing for OptionalInstanceHandle<Class> {
    type Value = Option<Class>;
    const KIND: u8 = kind::HANDLE;
    type IntoRustParam = Carrier;
    type OutOfRustReturn = Carrier;
    type OutOfRustParam = Carrier;
    type Lent = Carrier;
    type IntoRustReturn = Carrier;

    unsafe fn receive_param(param: Carrier) -> Result<Option<Class>, Rejected> {
        match param {
            0 => Ok(None),
            handle => unsafe { InstanceHandle::take(handle) }.map(Some),
        }
    }

    fn send_return(value: Option<Class>) -> Carrier {
        value.map_or(0, InstanceHandle::handle)
    }

    fn rejected_return() -> Carrier {
        0
    }

    fn lend(value: Option<Class>) -> Carrier {
        value.map_or(0, InstanceHandle::handle)
    }

    #[inline(always)]
    fn lent_param(lent: &Carrier) -> Carrier {
        *lent
    }

    unsafe fn receive_return(returned: Carrier) -> Result<Option<Class>, Rejected> {
        unsafe { <Self as Crossing>::receive_param(returned) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Engine {
        revolutions: u32,
    }

    #[test]
    fn a_returned_class_is_received_back_through_its_handle() {
        let handle = <InstanceHandle<Engine> as Crossing>::send_return(Engine { revolutions: 900 });

        let received = unsafe { <InstanceHandle<Engine> as Crossing>::receive_param(handle) };

        assert_eq!(received.unwrap().revolutions, 900);
    }

    #[test]
    fn a_borrowed_handle_changes_the_class_in_place() {
        let handle = <InstanceHandle<Engine> as Crossing>::send_return(Engine { revolutions: 900 });

        let mut held = unsafe { <InstanceHandle<Engine> as CrossingMut>::hold(handle) }.unwrap();
        <InstanceHandle<Engine> as CrossingMut>::borrow_mut(&mut held).revolutions = 1200;
        let held = unsafe { <InstanceHandle<Engine> as CrossingRef>::hold(handle) }.unwrap();

        assert_eq!(
            <InstanceHandle<Engine> as CrossingRef>::borrow(&held).revolutions,
            1200
        );
        unsafe { Instance::release(handle as usize as *mut Instance<Engine>) };
    }

    #[test]
    fn a_null_handle_is_rejected_unless_the_class_is_optional() {
        let required = unsafe { <InstanceHandle<Engine> as Crossing>::receive_param(0) };
        let optional = unsafe { <OptionalInstanceHandle<Engine> as Crossing>::receive_param(0) };

        assert!(matches!(required, Err(Rejected::NullPointer)));
        assert!(matches!(optional, Ok(None)));
    }

    #[test]
    fn a_handle_another_call_still_uses_is_rejected_when_moved() {
        let handle = <InstanceHandle<Engine> as Crossing>::send_return(Engine { revolutions: 900 });
        let retained =
            unsafe { Instance::retain(handle as usize as *mut Instance<Engine>) }.unwrap();

        let received = unsafe { <InstanceHandle<Engine> as Crossing>::receive_param(handle) };

        assert!(matches!(received, Err(Rejected::ReleasedHandle)));
        drop(retained);
    }
}
