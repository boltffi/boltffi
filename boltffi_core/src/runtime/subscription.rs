use core::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, RwLock, Weak};
use std::time::Duration;
use std::{marker::PhantomData, mem::MaybeUninit};

use super::continuation::{ContinuationScheduler, ContinuationSignalPolicy};
use crate::ringbuffer::SpscRingBuffer;

#[repr(i8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamPollResult {
    Ready = 0,
    Closed = 1,
}

pub type StreamContinuationCallback = extern "C" fn(callback_data: u64, StreamPollResult);

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "env")]
unsafe extern "C" {
    fn __boltffi_stream_wake(subscription_handle: u32, result: StreamPollResult);
}

#[cfg(target_arch = "wasm32")]
extern "C" fn wasm_stream_wake(callback_data: u64, result: StreamPollResult) {
    unsafe { __boltffi_stream_wake(callback_data as u32, result) };
}

struct StreamContinuationPolicy;

impl ContinuationSignalPolicy for StreamContinuationPolicy {
    type Signal = StreamPollResult;

    fn displaced() -> Self::Signal {
        StreamPollResult::Ready
    }

    fn wake() -> Self::Signal {
        StreamPollResult::Ready
    }

    fn cancelled() -> Self::Signal {
        StreamPollResult::Closed
    }
}

pub struct EventSubscription<T: Send + 'static> {
    ring_buffer: SpscRingBuffer<T>,
    is_active: AtomicBool,
    blocked_waiters: Mutex<usize>,
    notification_condvar: Condvar,
    continuation_scheduler: ContinuationScheduler<StreamContinuationPolicy>,
}

#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitResult {
    EventsAvailable = 1,
    Timeout = 0,
    Unsubscribed = -1,
}

impl<T: Send + 'static> EventSubscription<T> {
    pub fn new(capacity: usize) -> Self {
        Self {
            ring_buffer: SpscRingBuffer::new(capacity),
            is_active: AtomicBool::new(true),
            blocked_waiters: Mutex::new(0),
            notification_condvar: Condvar::new(),
            continuation_scheduler: ContinuationScheduler::new(),
        }
    }

    pub fn is_active(&self) -> bool {
        self.is_active.load(Ordering::Acquire)
    }

    pub fn push_event(&self, event: T) -> bool {
        if !self.is_active() {
            return false;
        }

        let push_succeeded = self.ring_buffer.push(event).is_ok();

        if push_succeeded {
            if self.has_blocked_waiter() {
                self.notification_condvar.notify_one();
            }
            self.continuation_scheduler.wake();
        }

        push_succeeded
    }

    fn lock_blocked_waiters(&self) -> MutexGuard<'_, usize> {
        self.blocked_waiters
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// A waiter counts itself and holds the lock from its last look at the ring
    /// until it parks. After a push or a close, this either finds that waiter
    /// parked, or runs first and the waiter sees the change before it parks.
    ///
    /// Notifying only when this is true matters because `Condvar::notify_one`
    /// makes a system call on Linux and Android even when nobody waits.
    fn has_blocked_waiter(&self) -> bool {
        *self.lock_blocked_waiters() > 0
    }

    pub fn pop_event(&self) -> Option<T> {
        self.ring_buffer.pop()
    }

    pub fn pop_batch_into(&self, output_buffer: &mut [std::mem::MaybeUninit<T>]) -> usize {
        self.ring_buffer.pop_batch_into(output_buffer)
    }

    fn buffered_items_or_close(&self) -> Option<WaitResult> {
        let is_active = self.is_active();
        if self.ring_buffer.available_count() > 0 {
            return Some(WaitResult::EventsAvailable);
        }
        (!is_active).then_some(WaitResult::Unsubscribed)
    }

    /// Reports items already in the ring before it reports the close.
    pub fn wait_for_events(&self, timeout_milliseconds: u32) -> WaitResult {
        if let Some(result) = self.buffered_items_or_close() {
            return result;
        }

        let mut blocked_waiters = self.lock_blocked_waiters();
        *blocked_waiters += 1;
        let timeout_duration = Duration::from_millis(timeout_milliseconds as u64);

        let (mut blocked_waiters, _) = self
            .notification_condvar
            .wait_timeout_while(blocked_waiters, timeout_duration, |_| {
                self.buffered_items_or_close().is_none()
            })
            .unwrap_or_else(PoisonError::into_inner);
        *blocked_waiters -= 1;
        drop(blocked_waiters);

        self.buffered_items_or_close()
            .unwrap_or(WaitResult::Timeout)
    }

    pub fn poll(&self, callback_data: u64, callback: StreamContinuationCallback) {
        match self.buffered_items_or_close() {
            Some(WaitResult::Unsubscribed) => callback(callback_data, StreamPollResult::Closed),
            Some(_) => callback(callback_data, StreamPollResult::Ready),
            None => self
                .continuation_scheduler
                .store_continuation(callback, callback_data),
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub fn poll_wasm(&self, subscription_handle: u32) {
        self.poll(u64::from(subscription_handle), wasm_stream_wake);
    }

    pub fn unsubscribe(&self) {
        self.is_active.store(false, Ordering::Release);
        if self.has_blocked_waiter() {
            self.notification_condvar.notify_all();
        }
        self.continuation_scheduler.cancel();
    }

    pub fn available_count(&self) -> usize {
        self.ring_buffer.available_count()
    }
}

impl<T: Send + 'static> Drop for EventSubscription<T> {
    fn drop(&mut self) {
        self.unsubscribe();
    }
}

pub type SubscriptionHandle = *mut c_void;

pub struct SubscriptionHandleAccess<T: Send + 'static> {
    subscription_handle: SubscriptionHandle,
    subscription_type: PhantomData<T>,
}

impl<T: Send + 'static> SubscriptionHandleAccess<T> {
    #[inline]
    pub fn allocate(capacity: usize) -> Self {
        let subscription = Box::new(EventSubscription::<T>::new(capacity));
        Self {
            subscription_handle: Box::into_raw(subscription).cast::<c_void>(),
            subscription_type: PhantomData,
        }
    }

    #[inline]
    pub fn from_raw(subscription_handle: SubscriptionHandle) -> Self {
        Self {
            subscription_handle,
            subscription_type: PhantomData,
        }
    }

    #[inline]
    pub fn raw_handle(&self) -> SubscriptionHandle {
        self.subscription_handle
    }

    #[inline]
    pub fn is_null(&self) -> bool {
        self.subscription_handle.is_null()
    }

    #[inline]
    pub fn push(&self, event: T) -> bool {
        self.with_subscription(|subscription| subscription.push_event(event))
            .unwrap_or(false)
    }

    #[inline]
    pub fn wait(&self, timeout_milliseconds: u32) -> WaitResult {
        self.with_subscription(|subscription| subscription.wait_for_events(timeout_milliseconds))
            .unwrap_or(WaitResult::Unsubscribed)
    }

    #[inline]
    pub fn poll(&self, callback_data: u64, callback: StreamContinuationCallback) {
        self.with_subscription(|subscription| subscription.poll(callback_data, callback))
            .unwrap_or_else(|| callback(callback_data, StreamPollResult::Closed));
    }

    #[inline]
    pub fn unsubscribe(&self) {
        self.with_subscription(EventSubscription::unsubscribe);
    }

    #[inline]
    pub fn free(self) {
        drop(self.into_owned_subscription());
    }

    #[inline]
    pub fn pop_batch_into(&self, output_buffer: &mut [MaybeUninit<T>]) -> usize
    where
        T: Copy,
    {
        self.with_subscription(|subscription| subscription.pop_batch_into(output_buffer))
            .unwrap_or(0)
    }

    #[inline]
    fn with_subscription<Result>(
        &self,
        subscription_access: impl FnOnce(&EventSubscription<T>) -> Result,
    ) -> Option<Result> {
        (!self.subscription_handle.is_null()).then(|| {
            let subscription = unsafe { &*self.subscription_handle.cast::<EventSubscription<T>>() };
            subscription_access(subscription)
        })
    }

    #[inline]
    fn into_owned_subscription(self) -> Option<Box<EventSubscription<T>>> {
        (!self.subscription_handle.is_null()).then(|| unsafe {
            Box::from_raw(self.subscription_handle.cast::<EventSubscription<T>>())
        })
    }
}

pub struct StreamProducer<T: Send + Clone + 'static, const MAX_SUBSCRIBERS: usize = 32> {
    subscribers: RwLock<Vec<Weak<EventSubscription<T>>>>,
    default_capacity: usize,
}

impl<T: Send + Clone + 'static, const MAX_SUBSCRIBERS: usize> StreamProducer<T, MAX_SUBSCRIBERS> {
    pub fn new(default_capacity: usize) -> Self {
        Self {
            subscribers: RwLock::new(Vec::new()),
            default_capacity,
        }
    }

    pub fn subscribe(&self) -> Arc<EventSubscription<T>> {
        self.subscribe_with_capacity(self.default_capacity)
    }

    pub fn subscribe_with_capacity(&self, capacity: usize) -> Arc<EventSubscription<T>> {
        let subscription = Arc::new(EventSubscription::new(capacity));

        let slot_claimed = {
            let mut subscribers = self
                .subscribers
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            subscribers.retain(|subscriber| subscriber.strong_count() > 0);
            let has_room = subscribers.len() < MAX_SUBSCRIBERS;
            if has_room {
                subscribers.push(Arc::downgrade(&subscription));
            }
            has_room
        };

        if !slot_claimed {
            eprintln!(
                "StreamProducer: all {} subscriber slots full",
                MAX_SUBSCRIBERS
            );
        }

        subscription
    }

    /// Releases the lock before any subscriber code runs, including a last-`Arc` drop.
    fn active_subscribers(&self) -> [Option<Arc<EventSubscription<T>>>; MAX_SUBSCRIBERS] {
        let mut snapshot = [const { None }; MAX_SUBSCRIBERS];
        self.subscribers
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter_map(Weak::upgrade)
            .zip(snapshot.iter_mut())
            .for_each(|(subscription, entry)| *entry = Some(subscription));
        snapshot
    }

    pub fn push(&self, event: T) {
        self.active_subscribers()
            .iter()
            .map_while(Option::as_ref)
            .filter(|subscription| subscription.is_active())
            .for_each(|subscription| {
                subscription.push_event(event.clone());
            });
    }

    pub fn subscriber_count(&self) -> usize {
        self.active_subscribers()
            .iter()
            .map_while(Option::as_ref)
            .filter(|subscription| subscription.is_active())
            .count()
    }
}

impl<T: Send + Clone + 'static, const MAX_SUBSCRIBERS: usize> Default
    for StreamProducer<T, MAX_SUBSCRIBERS>
{
    fn default() -> Self {
        Self::new(256)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn test_subscription_push_pop() {
        let subscription = EventSubscription::<i32>::new(16);
        assert!(subscription.push_event(42));
        assert!(subscription.push_event(100));
        assert_eq!(subscription.pop_event(), Some(42));
        assert_eq!(subscription.pop_event(), Some(100));
        assert_eq!(subscription.pop_event(), None);
    }

    #[test]
    fn test_subscription_unsubscribe_stops_push() {
        let subscription = EventSubscription::<i32>::new(16);
        assert!(subscription.push_event(1));
        subscription.unsubscribe();
        assert!(!subscription.push_event(2));
        assert!(!subscription.is_active());
    }

    #[test]
    fn test_subscription_wait_immediate_return() {
        let subscription = EventSubscription::<i32>::new(16);
        subscription.push_event(42);
        assert_eq!(
            subscription.wait_for_events(1000),
            WaitResult::EventsAvailable
        );
    }

    #[test]
    fn test_subscription_wait_timeout() {
        let subscription = EventSubscription::<i32>::new(16);
        assert_eq!(subscription.wait_for_events(10), WaitResult::Timeout);
    }

    extern "C" fn record_poll_result(callback_data: u64, result: StreamPollResult) {
        let recorded = unsafe { &*(callback_data as usize as *const Mutex<Vec<StreamPollResult>>) };
        recorded.lock().unwrap().push(result);
    }

    #[test]
    fn test_wait_reports_buffered_items_before_the_close() {
        let subscription = EventSubscription::<i32>::new(16);
        subscription.push_event(1);
        subscription.unsubscribe();

        assert_eq!(
            subscription.wait_for_events(10),
            WaitResult::EventsAvailable
        );
        assert_eq!(subscription.pop_event(), Some(1));
        assert_eq!(subscription.wait_for_events(10), WaitResult::Unsubscribed);
    }

    #[test]
    fn test_blocked_wait_reports_buffered_items_before_the_close() {
        let subscription = EventSubscription::<i32>::new(16);

        let wait_result = thread::scope(|scope| {
            let waiter = scope.spawn(|| subscription.wait_for_events(10_000));
            thread::sleep(Duration::from_millis(50));
            subscription.push_event(1);
            subscription.unsubscribe();
            waiter.join().expect("waiter thread panicked")
        });

        assert_eq!(wait_result, WaitResult::EventsAvailable);
        assert_eq!(subscription.pop_event(), Some(1));
        assert_eq!(subscription.wait_for_events(10), WaitResult::Unsubscribed);
    }

    #[test]
    fn test_poll_reports_buffered_items_before_the_close() {
        let subscription = EventSubscription::<i32>::new(16);
        let recorded = Mutex::new(Vec::new());
        let callback_data = &recorded as *const Mutex<Vec<StreamPollResult>> as usize as u64;
        subscription.push_event(1);
        subscription.unsubscribe();

        subscription.poll(callback_data, record_poll_result);
        assert_eq!(subscription.pop_event(), Some(1));
        subscription.poll(callback_data, record_poll_result);

        assert_eq!(
            *recorded.lock().unwrap(),
            [StreamPollResult::Ready, StreamPollResult::Closed]
        );
    }

    #[test]
    fn test_wait_wakes_for_an_item_pushed_as_it_starts_waiting() {
        use std::time::Instant;

        let handoff_count = if cfg!(miri) { 50 } else { 2_000 };
        let timeout = Duration::from_secs(10);
        let subscription = EventSubscription::<i32>::new(16);

        let slept_through_a_push = thread::scope(|scope| {
            let consumer = scope.spawn(|| {
                (0..handoff_count).any(|_| {
                    let wait_started = Instant::now();
                    while subscription.wait_for_events(timeout.as_millis() as u32)
                        != WaitResult::EventsAvailable
                    {}
                    subscription.pop_event();
                    wait_started.elapsed() > timeout / 2
                })
            });

            while !consumer.is_finished() {
                if subscription.available_count() == 0 {
                    subscription.push_event(0);
                } else {
                    thread::yield_now();
                }
            }
            consumer.join().expect("consumer thread panicked")
        });

        assert!(
            !slept_through_a_push,
            "a wait slept until its timeout with an item in the ring"
        );
    }

    #[test]
    fn test_wait_wakes_for_a_close_sent_as_it_starts_waiting() {
        use std::sync::Barrier;
        use std::time::Instant;

        let close_count = if cfg!(miri) { 50 } else { 2_000 };
        let timeout = Duration::from_secs(10);

        (0..close_count).for_each(|_| {
            let subscription = EventSubscription::<i32>::new(16);
            let start = Barrier::new(2);

            let (wait_result, waited) = thread::scope(|scope| {
                let waiter = scope.spawn(|| {
                    start.wait();
                    let wait_started = Instant::now();
                    let wait_result = subscription.wait_for_events(timeout.as_millis() as u32);
                    (wait_result, wait_started.elapsed())
                });
                start.wait();
                subscription.unsubscribe();
                waiter.join().expect("waiter thread panicked")
            });

            assert_eq!(wait_result, WaitResult::Unsubscribed);
            assert!(
                waited < timeout / 2,
                "a wait slept until its timeout after the close"
            );
        });
    }

    #[test]
    fn test_each_blocked_waiter_wakes_for_its_own_item() {
        let waiter_count = 4;
        let subscription = EventSubscription::<usize>::new(16);

        let mut received = thread::scope(|scope| {
            let waiters = (0..waiter_count)
                .map(|_| {
                    scope.spawn(|| {
                        loop {
                            match subscription.wait_for_events(10_000) {
                                WaitResult::EventsAvailable => {
                                    if let Some(item) = subscription.pop_event() {
                                        break item;
                                    }
                                }
                                other => panic!("expected an item, got {other:?}"),
                            }
                        }
                    })
                })
                .collect::<Vec<_>>();

            while *subscription.lock_blocked_waiters() < waiter_count {
                thread::yield_now();
            }
            (0..waiter_count).for_each(|item| assert!(subscription.push_event(item)));

            waiters
                .into_iter()
                .map(|waiter| waiter.join().expect("waiter thread panicked"))
                .collect::<Vec<_>>()
        });

        received.sort_unstable();
        assert!(received.into_iter().eq(0..waiter_count));
        assert!(!subscription.has_blocked_waiter());
    }

    #[test]
    fn test_timed_out_wait_is_no_longer_counted() {
        let subscription = EventSubscription::<i32>::new(16);
        assert_eq!(subscription.wait_for_events(1), WaitResult::Timeout);
        assert!(!subscription.has_blocked_waiter());
    }

    #[test]
    fn test_subscription_cross_thread() {
        use std::sync::Arc;

        let subscription = Arc::new(EventSubscription::<i32>::new(1024));
        let producer_subscription = Arc::clone(&subscription);

        let producer_thread = thread::spawn(move || {
            (0..100).for_each(|index| {
                producer_subscription.push_event(index);
                thread::sleep(Duration::from_micros(100));
            });
        });

        let mut received_events = Vec::new();
        while received_events.len() < 100 {
            let wait_result = subscription.wait_for_events(100);
            if wait_result == WaitResult::Unsubscribed {
                break;
            }

            while let Some(event) = subscription.pop_event() {
                received_events.push(event);
            }
        }

        producer_thread.join().unwrap();
        assert_eq!(received_events.len(), 100);
        assert!(
            received_events
                .iter()
                .enumerate()
                .all(|(index, &value)| value == index as i32)
        );
    }

    #[test]
    fn test_stream_producer_broadcasts_clone_items() {
        let producer = StreamProducer::<String>::new(16);
        let first = producer.subscribe();
        let second = producer.subscribe();

        producer.push("hello".to_string());

        assert_eq!(first.pop_event(), Some("hello".to_string()));
        assert_eq!(second.pop_event(), Some("hello".to_string()));
    }

    #[test]
    fn test_stream_producer_concurrent_push_keeps_each_item() {
        use std::sync::Barrier;

        let items_per_thread = if cfg!(miri) { 32 } else { 32_768 };
        let item_count = items_per_thread * 2;
        let producer = StreamProducer::<usize>::new(item_count);
        let subscription = producer.subscribe();
        let start = Barrier::new(2);

        thread::scope(|scope| {
            (0..2).for_each(|thread_index| {
                let (producer, start) = (&producer, &start);
                scope.spawn(move || {
                    start.wait();
                    (0..items_per_thread)
                        .for_each(|item| producer.push(thread_index * items_per_thread + item));
                });
            });
        });

        let mut received = std::iter::from_fn(|| subscription.pop_event()).collect::<Vec<_>>();
        received.sort_unstable();
        assert!(
            received.into_iter().eq(0..item_count),
            "pushes from two threads must all reach the subscriber"
        );
    }

    #[test]
    fn test_stream_producer_subscribe_and_drop_racing_push() {
        use std::sync::Barrier;

        let iterations = if cfg!(miri) { 64 } else { 20_000 };
        let producer = StreamProducer::<usize, 4>::new(16);
        let start = Barrier::new(3);

        thread::scope(|scope| {
            (0..2).for_each(|_| {
                let (producer, start) = (&producer, &start);
                scope.spawn(move || {
                    start.wait();
                    (0..iterations).for_each(|_| drop(producer.subscribe()));
                });
            });
            scope.spawn(|| {
                start.wait();
                (0..iterations).for_each(|item| producer.push(item));
            });
        });

        assert_eq!(producer.subscriber_count(), 0);
    }

    #[test]
    fn test_stream_producer_is_send_and_sync_for_non_sync_items() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<StreamProducer<std::cell::Cell<i32>>>();
    }
}
