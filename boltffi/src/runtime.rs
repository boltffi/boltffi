//! Optional lifetime hints for host runtimes.

use std::{cell::Cell, marker::PhantomData, rc::Rc};

/// A lexical lifetime for foreign runtime resources on one native worker.
///
/// For desktop Java, set `worker_scopes = true` under `[targets.java.jvm]`
/// in `boltffi.toml` to attach lazily as a daemon and reuse that
/// attachment across callbacks and async wakes. Nested scopes share it.
/// A thread already owned by Java is never detached. Other targets and
/// bridges without this option keep their existing behavior.
///
/// Keep a guard on the owning thread and drop it before returning from that
/// thread. Do not defer cleanup to a platform TLS destructor, forget the
/// guard, or keep it across suspension of an async task. Stop and join all
/// workers before unloading the library or shutting down the VM.
///
/// ```
/// let jobs = vec![1, 2, 3];
/// std::thread::spawn(move || {
///     let _scope = boltffi::runtime::WorkerScope::enter();
///     for job in jobs {
///         // Service callbacks on this thread.
///         std::hint::black_box(job);
///     }
/// }).join().unwrap();
/// ```
///
/// ```compile_fail
/// let guard = boltffi::runtime::WorkerScope::enter();
/// std::thread::spawn(move || drop(guard));
/// ```
#[must_use = "keep the worker guard alive until the worker stops"]
pub struct WorkerScope(PhantomData<Rc<()>>);

type Cleanup = extern "C" fn();

// No platform TLS destructor calls back into a VM. Each linked bridge has
// one JNI VM. Its existing global Native class reference pins its loader.
#[derive(Clone, Copy, Default)]
struct State {
    guards: usize,
    hooks: usize,
    calls: usize,
    detach: Option<Cleanup>,
}

thread_local! {
    static STATE: Cell<State> = const { Cell::new(State {
        guards: 0,
        hooks: 0,
        calls: 0,
        detach: None,
    }) };
}

impl State {
    fn inactive(self) -> bool {
        self.guards == 0 && self.hooks == 0 && self.calls == 0
    }
}

impl WorkerScope {
    /// Begin a scope. Entry itself does not contact or load any foreign runtime.
    pub fn enter() -> Self {
        STATE.with(|state| {
            let mut next = state.get();
            next.guards = next
                .guards
                .checked_add(1)
                .expect("too many nested worker scopes");
            state.set(next);
        });
        Self(PhantomData)
    }

    /// Begin a scope from a native thread pool's worker initialization hook.
    ///
    /// Register [`Self::on_thread_stop`] as the matching finalization hook on
    /// the same thread, including when a worker is replaced or unwinds. Use
    /// [`Self::enter`] instead if the worker loop can own a guard directly.
    /// Hooks may nest with each other and with guards. No resources are
    /// acquired until the worker first calls into a participating runtime.
    ///
    /// ```
    /// use boltffi::runtime::WorkerScope;
    /// let start: fn() = WorkerScope::on_thread_start;
    /// let stop: fn() = WorkerScope::on_thread_stop;
    /// std::thread::spawn(move || {
    ///     start();
    ///     // Run the worker's event loop here.
    ///     stop();
    /// }).join().unwrap();
    /// ```
    pub fn on_thread_start() {
        STATE.with(|state| {
            let mut next = state.get();
            next.hooks = next.hooks.checked_add(1).expect("too many worker hooks");
            state.set(next);
        });
    }

    /// End one hook scope on the current worker before the thread exits.
    ///
    /// With no active hook on this thread this does nothing. It never consumes
    /// a lexical guard. Cleanup waits for nested callbacks to return.
    pub fn on_thread_stop() {
        release(Lifetime::Hook);
    }
}

impl Drop for WorkerScope {
    fn drop(&mut self) {
        release(Lifetime::Guard);
    }
}

enum Lifetime {
    Guard,
    Hook,
    Callback,
}

fn release(lifetime: Lifetime) {
    let cleanup = STATE.try_with(|state| {
        let mut next = state.get();
        let count = match lifetime {
            Lifetime::Guard => &mut next.guards,
            Lifetime::Hook => &mut next.hooks,
            Lifetime::Callback => &mut next.calls,
        };
        *count = count.checked_sub(1)?;
        // A callback can reenter Rust and drop the last guard. Wait for
        // its outermost JNI local frame to have been popped before detaching.
        let cleanup = if next.inactive() {
            next.detach.take()
        } else {
            None
        };
        state.set(next);
        cleanup
    });
    if let Ok(Some(detach)) = cleanup {
        detach();
    }
}

// Private C ABI for the colocated generated bridge. Use versioned names to
// avoid colliding with application exports. Never unwind across JNI.
#[unsafe(no_mangle)]
extern "C" fn boltffi_jni_worker_acquire_v1() -> bool {
    STATE
        .try_with(|state| {
            let mut next = state.get();
            if next.inactive() {
                return false;
            }
            let Some(calls) = next.calls.checked_add(1) else {
                return false;
            };
            next.calls = calls;
            state.set(next);
            true
        })
        .unwrap_or(false)
}

#[unsafe(no_mangle)]
extern "C" fn boltffi_jni_worker_register_v1(detach: Cleanup) -> bool {
    STATE
        .try_with(|state| {
            let mut next = state.get();
            if next.calls == 0 || next.detach.is_some() {
                return false;
            }
            next.detach = Some(detach);
            state.set(next);
            true
        })
        .unwrap_or(false)
}

#[unsafe(no_mangle)]
extern "C" fn boltffi_jni_worker_release_v1() {
    release(Lifetime::Callback);
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        static DETACHES: Cell<usize> = const { Cell::new(0) };
    }

    extern "C" fn detach() {
        DETACHES.set(DETACHES.get() + 1);
    }

    #[test]
    fn nested_callbacks_hold_the_last_scope_and_detach_exactly_once() {
        DETACHES.set(0);
        assert!(!boltffi_jni_worker_acquire_v1());
        assert!(!boltffi_jni_worker_register_v1(detach));
        let a = WorkerScope::enter();
        let b = WorkerScope::enter();
        assert!(boltffi_jni_worker_acquire_v1());
        assert!(boltffi_jni_worker_register_v1(detach));
        assert!(!boltffi_jni_worker_register_v1(detach));
        assert!(boltffi_jni_worker_acquire_v1());
        drop(a);
        drop(b);
        boltffi_jni_worker_release_v1();
        assert_eq!(DETACHES.get(), 0);
        boltffi_jni_worker_release_v1();
        assert_eq!(DETACHES.get(), 1);
        assert!(!boltffi_jni_worker_acquire_v1());
    }

    #[test]
    fn hooks_and_guards_do_not_consume_each_other() {
        DETACHES.set(0);
        for expected in 1..=3 {
            WorkerScope::on_thread_start();
            WorkerScope::on_thread_start();
            assert!(boltffi_jni_worker_acquire_v1());
            assert!(boltffi_jni_worker_register_v1(detach));
            WorkerScope::on_thread_stop();
            boltffi_jni_worker_release_v1();
            assert_eq!(DETACHES.get(), expected - 1);
            let guard = WorkerScope::enter();
            WorkerScope::on_thread_stop();
            WorkerScope::on_thread_stop();
            assert_eq!(DETACHES.get(), expected - 1);
            drop(guard);
            assert_eq!(DETACHES.get(), expected);
            assert!(!boltffi_jni_worker_acquire_v1());
        }
    }

    #[test]
    fn hook_stop_waits_for_reentrant_callbacks() {
        DETACHES.set(0);
        WorkerScope::on_thread_start();
        assert!(boltffi_jni_worker_acquire_v1());
        assert!(boltffi_jni_worker_register_v1(detach));
        WorkerScope::on_thread_stop();
        assert!(boltffi_jni_worker_acquire_v1());
        boltffi_jni_worker_release_v1();
        assert_eq!(DETACHES.get(), 0);
        boltffi_jni_worker_release_v1();
        assert_eq!(DETACHES.get(), 1);
    }

    #[test]
    fn thread_local_and_unwind_safe() {
        DETACHES.set(0);
        let result = std::panic::catch_unwind(|| {
            let _scope = WorkerScope::enter();
            std::thread::spawn(|| assert!(!boltffi_jni_worker_acquire_v1()))
                .join()
                .unwrap();
            assert!(boltffi_jni_worker_acquire_v1());
            assert!(boltffi_jni_worker_register_v1(detach));
            boltffi_jni_worker_release_v1();
            panic!("job failed");
        });
        assert!(result.is_err());
        assert_eq!(DETACHES.get(), 1);
    }
}
