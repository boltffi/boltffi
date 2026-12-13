use std::marker::PhantomData;
use std::sync::{Mutex, MutexGuard, PoisonError};

pub type ContinuationCallback<Signal> = extern "C" fn(u64, Signal);

/// Maps scheduler events onto the signal type expected by one runtime consumer.
///
/// The scheduler itself only knows when a parked continuation is displaced,
/// woken, or cancelled. The policy defines which signal should be delivered
/// for each of those events.
pub trait ContinuationSignalPolicy {
    type Signal: Copy;

    fn displaced() -> Self::Signal;
    fn wake() -> Self::Signal;
    fn cancelled() -> Self::Signal;
}

#[derive(Clone, Copy)]
struct StoredContinuation<Signal: Copy> {
    callback: ContinuationCallback<Signal>,
    callback_data: u64,
}

impl<Signal: Copy> StoredContinuation<Signal> {
    fn invoke(self, signal: Signal) {
        (self.callback)(self.callback_data, signal);
    }
}

/// State machine for a single continuation slot.
///
/// `Empty` means no continuation is parked and no wake is buffered.
/// `Waked` means a wake arrived before a continuation was parked.
/// `Stored` means one continuation is currently parked.
/// `Cancelled` is terminal and rejects future stores.
enum ContinuationSlot<Signal: Copy> {
    Empty,
    Waked,
    Stored(StoredContinuation<Signal>),
    Cancelled,
}

/// Synchronized handoff between one parked continuation and one buffered wake.
///
/// The scheduler guards state transitions and callback storage together under a
/// short-lived mutex, releasing the lock before invoking any continuation callback.
/// Consumers supply a policy that maps scheduler events onto their own signal type.
///
/// The key guarantee is that a wake is not lost if it arrives before a continuation
/// is stored. In that case the state moves to `Waked`, and the next store receives
/// the wake signal immediately.
pub struct ContinuationScheduler<Policy: ContinuationSignalPolicy> {
    slot: Mutex<ContinuationSlot<Policy::Signal>>,
    policy: PhantomData<Policy>,
}

impl<Policy: ContinuationSignalPolicy> ContinuationScheduler<Policy> {
    pub fn new() -> Self {
        Self {
            slot: Mutex::new(ContinuationSlot::Empty),
            policy: PhantomData,
        }
    }

    /// Parks a continuation or delivers an immediate signal if a wake or cancellation
    /// was already observed.
    ///
    /// If another continuation is already parked, that older continuation is displaced
    /// with the policy's displaced signal and replaced by the new one.
    pub fn store_continuation(
        &self,
        callback: ContinuationCallback<Policy::Signal>,
        callback_data: u64,
    ) {
        let next = StoredContinuation {
            callback,
            callback_data,
        };

        let pending_invocation = {
            let mut slot = self.lock_slot();
            match *slot {
                ContinuationSlot::Empty => {
                    *slot = ContinuationSlot::Stored(next);
                    None
                }
                ContinuationSlot::Waked => {
                    *slot = ContinuationSlot::Empty;
                    Some((next, Policy::wake()))
                }
                ContinuationSlot::Stored(previous) => {
                    *slot = ContinuationSlot::Stored(next);
                    Some((previous, Policy::displaced()))
                }
                ContinuationSlot::Cancelled => Some((next, Policy::cancelled())),
            }
        };

        if let Some((continuation, signal)) = pending_invocation {
            continuation.invoke(signal);
        }
    }

    /// Delivers the wake signal to the parked continuation, or buffers one wake if no
    /// continuation is currently stored.
    pub fn wake(&self) {
        let pending_invocation = {
            let mut slot = self.lock_slot();
            match *slot {
                ContinuationSlot::Stored(stored) => {
                    *slot = ContinuationSlot::Empty;
                    Some((stored, Policy::wake()))
                }
                ContinuationSlot::Empty => {
                    *slot = ContinuationSlot::Waked;
                    None
                }
                ContinuationSlot::Waked | ContinuationSlot::Cancelled => None,
            }
        };

        if let Some((continuation, signal)) = pending_invocation {
            continuation.invoke(signal);
        }
    }

    /// Marks the scheduler as terminal.
    ///
    /// If a continuation is parked, it is invoked once with the policy's cancelled
    /// signal. Future stores observe cancellation immediately.
    pub fn cancel(&self) {
        let pending_invocation = {
            let mut slot = self.lock_slot();
            match *slot {
                ContinuationSlot::Stored(stored) => {
                    *slot = ContinuationSlot::Cancelled;
                    Some((stored, Policy::cancelled()))
                }
                ContinuationSlot::Empty | ContinuationSlot::Waked => {
                    *slot = ContinuationSlot::Cancelled;
                    None
                }
                ContinuationSlot::Cancelled => None,
            }
        };

        if let Some((continuation, signal)) = pending_invocation {
            continuation.invoke(signal);
        }
    }

    pub fn is_cancelled(&self) -> bool {
        matches!(*self.lock_slot(), ContinuationSlot::Cancelled)
    }

    fn lock_slot(&self) -> MutexGuard<'_, ContinuationSlot<Policy::Signal>> {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<Policy: ContinuationSignalPolicy> Default for ContinuationScheduler<Policy> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Mutex, MutexGuard, OnceLock};

    use super::{ContinuationScheduler, ContinuationSignalPolicy};

    #[repr(i8)]
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum TestSignal {
        Displaced,
        Ready,
        Cancelled,
    }

    struct TestSignalPolicy;

    impl ContinuationSignalPolicy for TestSignalPolicy {
        type Signal = TestSignal;

        fn displaced() -> Self::Signal {
            TestSignal::Displaced
        }

        fn wake() -> Self::Signal {
            TestSignal::Ready
        }

        fn cancelled() -> Self::Signal {
            TestSignal::Cancelled
        }
    }

    fn invocation_log() -> &'static Mutex<Vec<(u64, TestSignal)>> {
        static INVOCATION_LOG: OnceLock<Mutex<Vec<(u64, TestSignal)>>> = OnceLock::new();
        INVOCATION_LOG.get_or_init(|| Mutex::new(Vec::new()))
    }

    fn test_guard() -> &'static Mutex<()> {
        static TEST_GUARD: OnceLock<Mutex<()>> = OnceLock::new();
        TEST_GUARD.get_or_init(|| Mutex::new(()))
    }

    fn lock_unpoisoned<T>(mutex: &'static Mutex<T>) -> MutexGuard<'static, T> {
        match mutex.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    extern "C" fn test_callback(callback_data: u64, signal: TestSignal) {
        lock_unpoisoned(invocation_log()).push((callback_data, signal));
    }

    fn take_invocations() -> Vec<(u64, TestSignal)> {
        let mut invocation_log = lock_unpoisoned(invocation_log());
        std::mem::take(&mut *invocation_log)
    }

    #[test]
    fn wake_after_store_invokes_ready_signal() {
        let _guard = lock_unpoisoned(test_guard());
        let scheduler = ContinuationScheduler::<TestSignalPolicy>::new();
        take_invocations();

        scheduler.store_continuation(test_callback, 7);
        scheduler.wake();

        assert_eq!(take_invocations(), vec![(7, TestSignal::Ready)]);
    }

    #[test]
    fn wake_before_store_invokes_ready_signal_immediately() {
        let _guard = lock_unpoisoned(test_guard());
        let scheduler = ContinuationScheduler::<TestSignalPolicy>::new();
        take_invocations();

        scheduler.wake();
        scheduler.store_continuation(test_callback, 9);

        assert_eq!(take_invocations(), vec![(9, TestSignal::Ready)]);
    }

    #[test]
    fn replacing_stored_continuation_invokes_displaced_signal() {
        let _guard = lock_unpoisoned(test_guard());
        let scheduler = ContinuationScheduler::<TestSignalPolicy>::new();
        take_invocations();

        scheduler.store_continuation(test_callback, 3);
        scheduler.store_continuation(test_callback, 4);

        assert_eq!(take_invocations(), vec![(3, TestSignal::Displaced)]);
    }

    #[test]
    fn cancellation_invokes_cancelled_signal() {
        let _guard = lock_unpoisoned(test_guard());
        let scheduler = ContinuationScheduler::<TestSignalPolicy>::new();
        take_invocations();

        scheduler.store_continuation(test_callback, 11);
        scheduler.cancel();

        assert_eq!(take_invocations(), vec![(11, TestSignal::Cancelled)]);
    }

    #[test]
    fn concurrent_store_and_wake_invokes_each_continuation_once_without_tearing() {
        use std::sync::Barrier;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::thread;

        struct Entry {
            index: usize,
            invocations: AtomicUsize,
            torn_mismatch: AtomicUsize,
        }

        extern "C" fn even_callback(callback_data: u64, _signal: TestSignal) {
            let entry = unsafe { &*(callback_data as usize as *const Entry) };
            if entry.index % 2 != 0 {
                entry.torn_mismatch.fetch_add(1, Ordering::Relaxed);
            }
            entry.invocations.fetch_add(1, Ordering::Relaxed);
        }

        extern "C" fn odd_callback(callback_data: u64, _signal: TestSignal) {
            let entry = unsafe { &*(callback_data as usize as *const Entry) };
            if entry.index % 2 != 1 {
                entry.torn_mismatch.fetch_add(1, Ordering::Relaxed);
            }
            entry.invocations.fetch_add(1, Ordering::Relaxed);
        }

        let entries_per_storer = if cfg!(miri) { 32 } else { 20_000 };
        let total_entries = entries_per_storer * 2;
        let entries: Vec<Entry> = (0..total_entries)
            .map(|index| Entry {
                index,
                invocations: AtomicUsize::new(0),
                torn_mismatch: AtomicUsize::new(0),
            })
            .collect();
        let scheduler = ContinuationScheduler::<TestSignalPolicy>::new();
        let start = Barrier::new(3);

        thread::scope(|scope| {
            let storer_a = scope.spawn(|| {
                start.wait();
                for entry in &entries[..entries_per_storer] {
                    let callback = if entry.index % 2 == 0 {
                        even_callback
                    } else {
                        odd_callback
                    };
                    scheduler.store_continuation(callback, entry as *const Entry as usize as u64);
                }
            });
            let storer_b = scope.spawn(|| {
                start.wait();
                for entry in &entries[entries_per_storer..] {
                    let callback = if entry.index % 2 == 0 {
                        even_callback
                    } else {
                        odd_callback
                    };
                    scheduler.store_continuation(callback, entry as *const Entry as usize as u64);
                }
            });
            let waker = scope.spawn(|| {
                start.wait();
                for _ in 0..total_entries {
                    scheduler.wake();
                }
            });

            storer_a.join().expect("storer_a panicked");
            storer_b.join().expect("storer_b panicked");
            waker.join().expect("waker panicked");
        });

        scheduler.cancel();

        let torn = entries
            .iter()
            .filter(|entry| entry.torn_mismatch.load(Ordering::Relaxed) > 0)
            .count();
        let missed = entries
            .iter()
            .filter(|entry| entry.invocations.load(Ordering::Relaxed) == 0)
            .count();
        let duplicated = entries
            .iter()
            .filter(|entry| entry.invocations.load(Ordering::Relaxed) > 1)
            .count();

        assert_eq!(
            (torn, missed, duplicated),
            (0, 0, 0),
            "every continuation must be invoked exactly once with its paired callback"
        );
    }

    #[test]
    fn reentrant_callback_can_store_and_cancel_without_deadlock() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct ReentrantContext {
            scheduler: ContinuationScheduler<TestSignalPolicy>,
            signals: Mutex<Vec<TestSignal>>,
            second_invocations: AtomicUsize,
        }

        extern "C" fn second_callback(callback_data: u64, signal: TestSignal) {
            let context = unsafe { &*(callback_data as usize as *const ReentrantContext) };
            context.signals.lock().unwrap().push(signal);
            context.second_invocations.fetch_add(1, Ordering::Relaxed);
        }

        extern "C" fn first_callback(callback_data: u64, signal: TestSignal) {
            let context = unsafe { &*(callback_data as usize as *const ReentrantContext) };
            context.signals.lock().unwrap().push(signal);
            context
                .scheduler
                .store_continuation(second_callback, callback_data);
            context.scheduler.cancel();
        }

        let context = ReentrantContext {
            scheduler: ContinuationScheduler::new(),
            signals: Mutex::new(Vec::new()),
            second_invocations: AtomicUsize::new(0),
        };
        let callback_data = &context as *const ReentrantContext as usize as u64;

        context
            .scheduler
            .store_continuation(first_callback, callback_data);
        context.scheduler.wake();

        assert_eq!(
            *context.signals.lock().unwrap(),
            vec![TestSignal::Ready, TestSignal::Cancelled]
        );
        assert_eq!(context.second_invocations.load(Ordering::Relaxed), 1);
        assert!(context.scheduler.is_cancelled());
    }
}
