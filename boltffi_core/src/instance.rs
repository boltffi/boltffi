use std::cell::UnsafeCell;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering, fence};

/// One exported class instance that foreign code holds through a handle.
///
/// Foreign code owns one reference and gives it back when it releases the
/// handle. An asynchronous call takes another reference for as long as its
/// future runs, so releasing the handle never frees an instance a running
/// future still uses.
///
/// Thread safety is the class's own contract: its export asserts
/// `Send + Sync` unless the class is declared single-threaded.
pub struct Instance<Class> {
    value: UnsafeCell<Class>,
    references: AtomicUsize,
    released: AtomicBool,
}

/// A reference to an [`Instance`] that keeps it alive until dropped.
pub struct Retained<Class> {
    instance: NonNull<Instance<Class>>,
}

unsafe impl<Class> Send for Instance<Class> {}
unsafe impl<Class> Sync for Instance<Class> {}
unsafe impl<Class> Send for Retained<Class> {}

impl<Class> Instance<Class> {
    /// Moves `value` behind a new handle that holds its only reference.
    pub fn new(value: Class) -> *mut Self {
        Box::into_raw(Box::new(Self {
            value: UnsafeCell::new(value),
            references: AtomicUsize::new(1),
            released: AtomicBool::new(false),
        }))
    }

    /// Gives back the reference foreign code holds.
    ///
    /// # Safety
    ///
    /// `handle` must be null or a live handle whose foreign reference was
    /// not given back yet.
    pub unsafe fn release(handle: *mut Self) {
        let Some(instance) = (unsafe { handle.as_ref() }) else {
            return;
        };
        instance.released.store(true, Ordering::Release);
        unsafe { Self::release_reference(handle) };
    }

    /// Takes another reference, unless foreign code already released the handle.
    ///
    /// # Safety
    ///
    /// `handle` must be null or point at a live instance.
    pub unsafe fn retain(handle: *mut Self) -> Option<Retained<Class>> {
        let instance = unsafe { handle.as_ref()? };
        let mut references = instance.references.load(Ordering::Acquire);
        loop {
            if references == 0 || instance.released.load(Ordering::Acquire) {
                return None;
            }
            match instance.references.compare_exchange_weak(
                references,
                references + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    return Some(Retained {
                        instance: unsafe { NonNull::new_unchecked(handle) },
                    });
                }
                Err(current) => references = current,
            }
        }
    }

    /// Moves the class out, releasing the handle, when no other reference remains.
    ///
    /// # Safety
    ///
    /// `handle` must be null or a live handle whose foreign reference was
    /// not given back yet. The handle is released either way.
    pub unsafe fn take(handle: *mut Self) -> Option<Class> {
        let instance = unsafe { handle.as_ref()? };
        instance.released.store(true, Ordering::Release);
        if instance
            .references
            .compare_exchange(1, 0, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            unsafe { Self::release_reference(handle) };
            return None;
        }
        let instance = unsafe { *Box::from_raw(handle) };
        Some(instance.value.into_inner())
    }

    /// Borrows the class behind a live handle.
    ///
    /// # Safety
    ///
    /// `handle` must point at a live instance that outlives `'class`, and no
    /// mutable borrow of it may overlap.
    #[inline(always)]
    pub unsafe fn shared<'class>(handle: *mut Self) -> &'class Class {
        unsafe { &*(*handle).value.get() }
    }

    /// Borrows the class behind a live handle mutably.
    ///
    /// # Safety
    ///
    /// `handle` must point at a live instance that outlives `'class`, and no
    /// other borrow of it may overlap.
    #[inline(always)]
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn mutable<'class>(handle: *mut Self) -> &'class mut Class {
        unsafe { &mut *(*handle).value.get() }
    }

    /// Gives back one reference, freeing the instance with the last one.
    ///
    /// # Safety
    ///
    /// `handle` must point at a live instance and the caller must own the
    /// reference it gives back.
    pub unsafe fn release_reference(handle: *mut Self) {
        let instance = unsafe { handle.as_ref().expect("BoltFFI class handle is null") };
        if instance.references.fetch_sub(1, Ordering::AcqRel) == 1 {
            fence(Ordering::Acquire);
            drop(unsafe { Box::from_raw(handle) });
        }
    }
}

impl<Class> Retained<Class> {
    /// Borrows the retained class.
    pub fn shared(&self) -> &Class {
        unsafe { Instance::shared(self.instance.as_ptr()) }
    }

    /// Borrows the retained class mutably.
    pub fn mutable(&mut self) -> &mut Class {
        unsafe { Instance::mutable(self.instance.as_ptr()) }
    }
}

impl<Class> Drop for Retained<Class> {
    fn drop(&mut self) {
        unsafe { Instance::release_reference(self.instance.as_ptr()) };
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn a_taken_instance_moves_its_class_out() {
        let handle = Instance::new(String::from("engine"));

        let taken = unsafe { Instance::take(handle) };

        assert_eq!(taken.as_deref(), Some("engine"));
    }

    #[test]
    fn a_retained_instance_outlives_its_release() {
        let tracked = Arc::new(());
        let handle = Instance::new(Arc::clone(&tracked));

        let retained = unsafe { Instance::retain(handle) }.unwrap();
        unsafe { Instance::release(handle) };
        assert_eq!(Arc::strong_count(retained.shared()), 2);

        drop(retained);
        assert_eq!(Arc::strong_count(&tracked), 1);
    }

    #[test]
    fn a_released_instance_cannot_be_retained_or_taken() {
        let handle = Instance::new(7_u32);
        let retained = unsafe { Instance::retain(handle) }.unwrap();
        unsafe { Instance::release(handle) };

        assert!(unsafe { Instance::retain(handle) }.is_none());
        drop(retained);
    }

    #[test]
    fn an_instance_another_call_still_uses_is_not_taken() {
        let handle = Instance::new(7_u32);
        let retained = unsafe { Instance::retain(handle) }.unwrap();

        assert!(unsafe { Instance::take(handle) }.is_none());
        assert_eq!(*retained.shared(), 7);
    }
}
