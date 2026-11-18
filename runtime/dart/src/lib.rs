//! Dart callback dispatch.
//!
//! Dart runs a callback only on the thread of the isolate that registered
//! it. A call from that thread goes straight through the `fromFunction`
//! pointer. A call from any other thread posts a `NativeCallable.listener`
//! to the isolate and parks until Dart signals the call's gate.
//!
//! The isolate thread never parks on a gate.

use std::ffi::c_void;
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread::{self, Thread};

thread_local! {
    static SYNC_CALLS: Arc<AtomicUsize> = Arc::new(AtomicUsize::new(0));
}

const PENDING: u8 = 0;
const ANSWERED: u8 = 1;
const UNANSWERED: u8 = 2;

/// Marks a synchronous BoltFFI export running on the current thread, so a
/// call waiting on this thread's isolate panics instead of deadlocking.
pub struct SyncFfiScope;

impl SyncFfiScope {
    #[inline]
    pub fn enter() -> Self {
        let _ = SYNC_CALLS.try_with(|calls| calls.fetch_add(1, Ordering::Relaxed));
        Self
    }
}

impl Drop for SyncFfiScope {
    #[inline]
    fn drop(&mut self) {
        let _ = SYNC_CALLS.try_with(|calls| calls.fetch_sub(1, Ordering::Relaxed));
    }
}

/// A registered callback object: the generated struct holding one trait's
/// Dart function pointers behind a [`HooksHeader`].
pub trait Hooks {
    fn header(&self) -> &HooksHeader;
}

/// The isolate that owns a callback object, and the calls still waiting
/// on it.
pub struct HooksHeader {
    owner: Arc<AtomicUsize>,
    gates: Mutex<Gates>,
}

struct Gates {
    open: bool,
    waiting: Vec<Weak<Gate>>,
}

impl Default for HooksHeader {
    fn default() -> Self {
        Self::new()
    }
}

impl HooksHeader {
    /// Makes the current thread the owner.
    pub fn new() -> Self {
        Self {
            owner: SYNC_CALLS.with(Arc::clone),
            gates: Mutex::new(Gates {
                open: true,
                waiting: Vec::new(),
            }),
        }
    }

    #[inline]
    pub fn is_owner(&self) -> bool {
        SYNC_CALLS
            .try_with(|calls| Arc::ptr_eq(calls, &self.owner))
            .unwrap_or(false)
    }

    /// Releases every waiting call unanswered and refuses new ones. Dart
    /// may still signal a released gate; its answer slot stays alive until
    /// it does.
    pub fn shutdown(&self) {
        let mut gates = self.gates();
        gates.open = false;
        gates
            .waiting
            .iter()
            .filter_map(Weak::upgrade)
            .for_each(|gate| gate.settle(UNANSWERED));
    }

    /// How many posted calls Dart has not signalled yet.
    pub fn outstanding(&self) -> usize {
        let mut gates = self.gates();
        gates.waiting.retain(|waiting| waiting.strong_count() > 0);
        gates.waiting.len()
    }

    fn open_gate<R>(&self) -> Option<Arc<Gate>> {
        let mut gates = self.gates();
        gates.open.then(|| {
            let gate = Arc::new(Gate::new::<R>());
            gates.waiting.retain(|waiting| waiting.strong_count() > 0);
            gates.waiting.push(Arc::downgrade(&gate));
            gate
        })
    }

    fn owner_is_blocked(&self) -> bool {
        self.owner.load(Ordering::Relaxed) > 0
    }

    fn gates(&self) -> MutexGuard<'_, Gates> {
        self.gates.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct Gate {
    state: AtomicU8,
    waiter: Thread,
    answer: *mut c_void,
    release_answer: unsafe fn(*mut c_void),
}

unsafe impl Send for Gate {}
unsafe impl Sync for Gate {}

impl Gate {
    fn new<R>() -> Self {
        unsafe fn release<R>(answer: *mut c_void) {
            drop(unsafe { Box::from_raw(answer.cast::<MaybeUninit<R>>()) });
        }
        Self {
            state: AtomicU8::new(PENDING),
            waiter: thread::current(),
            answer: Box::into_raw(Box::new(MaybeUninit::<R>::uninit())).cast(),
            release_answer: release::<R>,
        }
    }

    fn settle(&self, outcome: u8) {
        if self
            .state
            .compare_exchange(PENDING, outcome, Ordering::Release, Ordering::Relaxed)
            .is_ok()
        {
            self.waiter.unpark();
        }
    }

    /// # Safety
    /// `R` is the type the gate was opened with.
    unsafe fn wait<R>(&self) -> Option<R> {
        loop {
            match self.state.load(Ordering::Acquire) {
                PENDING => thread::park(),
                ANSWERED => return Some(unsafe { self.answer.cast::<R>().read() }),
                _ => return None,
            }
        }
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        unsafe { (self.release_answer)(self.answer) }
    }
}

/// Runs one callback call. On the owning isolate's thread `fast` calls the
/// Dart function directly. On any other thread `post` hands Dart the gate
/// and the slot to write the answer into, and the thread parks until Dart
/// signals the gate. A call nobody can answer returns `unanswered()`.
///
/// # Safety
/// `handle` is 0 or a pointer to a live `H`.
///
/// # Panics
/// When the owning isolate is itself blocked in a synchronous BoltFFI
/// export, so the call could never be answered.
pub unsafe fn call<H: Hooks, A, R>(
    handle: u64,
    arguments: A,
    fast: impl FnOnce(&H, A) -> R,
    post: impl FnOnce(&H, A, *mut c_void, *mut R),
    unanswered: impl FnOnce() -> R,
) -> R {
    let Some(hooks) = (unsafe { (handle as usize as *const H).as_ref() }) else {
        return unanswered();
    };
    let header = hooks.header();
    if header.is_owner() {
        return fast(hooks, arguments);
    }
    let Some(gate) = header.open_gate::<R>() else {
        return unanswered();
    };
    if header.owner_is_blocked() {
        panic!(
            "Dart isolate is blocked inside a synchronous BoltFFI call; \
             a worker-thread callback cannot complete until that call returns. \
             Avoid join/blocking on foreign-thread callbacks from sync exports \
             (use an async export, or do the wait after returning to Dart)."
        );
    }
    post(
        hooks,
        arguments,
        Arc::into_raw(Arc::clone(&gate)).cast_mut().cast(),
        gate.answer.cast(),
    );
    unsafe { gate.wait::<R>() }.unwrap_or_else(unanswered)
}

/// Frees a callback object made by the generated register function.
///
/// # Safety
/// `handle` is 0 or a pointer from `Box::<H>::into_raw`, freed once.
pub unsafe fn release<H: Hooks>(handle: u64) {
    let hooks = handle as usize as *mut H;
    if !hooks.is_null() {
        unsafe { Box::from_raw(hooks) }.header().shutdown();
    }
}

/// # Safety
/// `gate` is a gate pointer handed to Dart by [`call`], signalled once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn signal_gate_ok(gate: *mut c_void) {
    unsafe { Arc::from_raw(gate.cast_const().cast::<Gate>()) }.settle(ANSWERED);
}

/// # Safety
/// Same as [`signal_gate_ok`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn signal_gate_error(gate: *mut c_void) {
    unsafe { Arc::from_raw(gate.cast_const().cast::<Gate>()) }.settle(UNANSWERED);
}

/// First-poll continuation. Safe on any thread so a foreign wake before
/// Dart installs the isolate listener cannot abort.
#[unsafe(no_mangle)]
pub extern "C" fn poll_continuation_noop(_data: u64, _status: i8) {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    struct Probe {
        header: HooksHeader,
    }

    impl Hooks for Probe {
        fn header(&self) -> &HooksHeader {
            &self.header
        }
    }

    fn probe() -> Arc<Probe> {
        Arc::new(Probe {
            header: HooksHeader::new(),
        })
    }

    fn handle(probe: &Arc<Probe>) -> u64 {
        Arc::as_ptr(probe) as usize as u64
    }

    fn posted_call(probe: &Arc<Probe>) -> (thread::JoinHandle<i64>, usize, usize) {
        let (posted, received) = mpsc::channel();
        let handle = handle(probe);
        let worker = thread::spawn(move || unsafe {
            call::<Probe, i64, i64>(
                handle,
                21,
                |_, _| panic!("a worker thread never takes the fast path"),
                |_, _, gate, answer| posted.send((gate as usize, answer as usize)).unwrap(),
                || -1,
            )
        });
        let (gate, answer) = received.recv().unwrap();
        (worker, gate, answer)
    }

    #[test]
    fn the_owner_thread_calls_straight_through() {
        let probe = probe();
        let answer = unsafe {
            call::<Probe, i64, i64>(
                handle(&probe),
                21,
                |_, value| value * 2,
                |_, _, _, _| panic!("the owner thread never posts"),
                || -1,
            )
        };
        assert_eq!(answer, 42);
    }

    #[test]
    fn another_thread_parks_until_dart_answers() {
        let probe = probe();
        let (worker, gate, answer) = posted_call(&probe);
        unsafe {
            (answer as *mut i64).write(42);
            signal_gate_ok(gate as *mut c_void);
        }
        assert_eq!(worker.join().unwrap(), 42);
        assert_eq!(probe.header.outstanding(), 0);
    }

    #[test]
    fn a_failed_answer_is_unanswered() {
        let probe = probe();
        let (worker, gate, _) = posted_call(&probe);
        unsafe { signal_gate_error(gate as *mut c_void) };
        assert_eq!(worker.join().unwrap(), -1);
    }

    #[test]
    fn shutdown_releases_waiting_threads_and_keeps_the_answer_slot() {
        let probe = probe();
        let (worker, gate, answer) = posted_call(&probe);
        probe.header.shutdown();
        assert_eq!(worker.join().unwrap(), -1);
        assert_eq!(probe.header.outstanding(), 1);
        unsafe {
            (answer as *mut i64).write(42);
            signal_gate_ok(gate as *mut c_void);
        }
        assert_eq!(probe.header.outstanding(), 0);
    }

    #[test]
    fn a_shut_down_object_posts_nothing() {
        let probe = probe();
        probe.header.shutdown();
        let handle = handle(&probe);
        let answer = thread::spawn(move || unsafe {
            call::<Probe, i64, i64>(
                handle,
                21,
                |_, _| panic!("a worker thread never takes the fast path"),
                |_, _, _, _| panic!("a shut down object never posts"),
                || -1,
            )
        })
        .join()
        .unwrap();
        assert_eq!(answer, -1);
    }

    #[test]
    fn a_null_handle_is_unanswered() {
        let answer = unsafe {
            call::<Probe, (), i64>(
                0,
                (),
                |_, _| panic!("no object to call"),
                |_, _, _, _| panic!("no object to post to"),
                || -1,
            )
        };
        assert_eq!(answer, -1);
    }

    #[test]
    fn waiting_on_an_isolate_blocked_in_a_sync_export_panics() {
        let _scope = SyncFfiScope::enter();
        let probe = probe();
        let handle = handle(&probe);
        let failure = thread::spawn(move || unsafe {
            call::<Probe, (), i64>(
                handle,
                (),
                |_, _| panic!("a worker thread never takes the fast path"),
                |_, _, _, _| panic!("a deadlocked call is never posted"),
                || -1,
            )
        })
        .join()
        .expect_err("the worker panics instead of deadlocking");
        let message = failure
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| failure.downcast_ref::<String>().map(String::as_str))
            .unwrap_or_default();
        assert!(
            message.contains("blocked inside a synchronous BoltFFI call"),
            "unexpected panic payload: {message}"
        );
    }

    #[test]
    fn a_sync_export_on_another_thread_does_not_block_the_call() {
        let (entered, wait_entered) = mpsc::channel();
        let (leave, wait_leave) = mpsc::channel::<()>();
        let unrelated = thread::spawn(move || {
            let _scope = SyncFfiScope::enter();
            entered.send(()).unwrap();
            wait_leave.recv().unwrap();
        });
        wait_entered.recv().unwrap();

        let probe = probe();
        let (worker, gate, answer) = posted_call(&probe);
        unsafe {
            (answer as *mut i64).write(7);
            signal_gate_ok(gate as *mut c_void);
        }
        assert_eq!(worker.join().unwrap(), 7);

        leave.send(()).unwrap();
        unrelated.join().unwrap();
    }

    #[test]
    fn release_frees_the_object() {
        let handle = Box::into_raw(Box::new(Probe {
            header: HooksHeader::new(),
        })) as usize as u64;
        unsafe {
            release::<Probe>(handle);
            release::<Probe>(0);
        }
    }

    #[test]
    fn poll_continuation_noop_is_callable_off_owner_thread() {
        thread::spawn(|| poll_continuation_noop(0, 1))
            .join()
            .unwrap();
    }
}
