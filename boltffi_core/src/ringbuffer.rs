use std::cell::UnsafeCell;
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

#[repr(align(64))]
struct CacheLinePadded<T>(T);

impl<T> CacheLinePadded<T> {
    fn new(value: T) -> Self {
        Self(value)
    }

    fn get(&self) -> &T {
        &self.0
    }
}

fn take_turn(turn: &Mutex<()>) -> MutexGuard<'_, ()> {
    turn.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A bounded queue. One producer and one consumer never wait for each other.
/// More producers, or more consumers, take turns.
pub struct SpscRingBuffer<T> {
    buffer: Box<[UnsafeCell<MaybeUninit<T>>]>,
    capacity: usize,
    capacity_mask: usize,
    producer_index: CacheLinePadded<AtomicUsize>,
    consumer_index: CacheLinePadded<AtomicUsize>,
    producer_turn: CacheLinePadded<Mutex<()>>,
    consumer_turn: CacheLinePadded<Mutex<()>>,
}

unsafe impl<T: Send> Send for SpscRingBuffer<T> {}
unsafe impl<T: Send> Sync for SpscRingBuffer<T> {}

impl<T> SpscRingBuffer<T> {
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.next_power_of_two();
        let buffer = (0..capacity)
            .map(|_| UnsafeCell::new(MaybeUninit::uninit()))
            .collect::<Vec<_>>()
            .into_boxed_slice();

        Self {
            buffer,
            capacity,
            capacity_mask: capacity - 1,
            producer_index: CacheLinePadded::new(AtomicUsize::new(0)),
            consumer_index: CacheLinePadded::new(AtomicUsize::new(0)),
            producer_turn: CacheLinePadded::new(Mutex::new(())),
            consumer_turn: CacheLinePadded::new(Mutex::new(())),
        }
    }

    #[inline]
    fn slot_index(&self, sequence: usize) -> usize {
        sequence & self.capacity_mask
    }

    pub fn push(&self, value: T) -> Result<(), T> {
        let _turn = take_turn(self.producer_turn.get());
        let producer_position = self.producer_index.get().load(Ordering::Relaxed);
        let consumer_position = self.consumer_index.get().load(Ordering::Acquire);

        let used_slots = producer_position.wrapping_sub(consumer_position);
        if used_slots >= self.capacity {
            return Err(value);
        }

        let slot_index = self.slot_index(producer_position);
        unsafe {
            (*self.buffer[slot_index].get()).write(value);
        }

        self.producer_index
            .get()
            .store(producer_position.wrapping_add(1), Ordering::Release);

        Ok(())
    }

    pub fn pop(&self) -> Option<T> {
        let _turn = take_turn(self.consumer_turn.get());
        let consumer_position = self.consumer_index.get().load(Ordering::Relaxed);
        let producer_position = self.producer_index.get().load(Ordering::Acquire);

        if consumer_position == producer_position {
            return None;
        }

        let slot_index = self.slot_index(consumer_position);
        let value = unsafe { (*self.buffer[slot_index].get()).assume_init_read() };

        self.consumer_index
            .get()
            .store(consumer_position.wrapping_add(1), Ordering::Release);

        Some(value)
    }

    pub fn pop_batch_into(&self, output_buffer: &mut [MaybeUninit<T>]) -> usize {
        let _turn = take_turn(self.consumer_turn.get());
        let consumer_position = self.consumer_index.get().load(Ordering::Relaxed);
        let producer_position = self.producer_index.get().load(Ordering::Acquire);

        let available_count = producer_position.wrapping_sub(consumer_position);
        let batch_size = available_count.min(output_buffer.len());

        if batch_size == 0 {
            return 0;
        }

        output_buffer
            .iter_mut()
            .take(batch_size)
            .enumerate()
            .for_each(|(offset, output_slot)| {
                let slot_index = self.slot_index(consumer_position.wrapping_add(offset));
                let value = unsafe { (*self.buffer[slot_index].get()).assume_init_read() };
                output_slot.write(value);
            });

        self.consumer_index.get().store(
            consumer_position.wrapping_add(batch_size),
            Ordering::Release,
        );

        batch_size
    }

    pub fn available_count(&self) -> usize {
        let consumer_position = self.consumer_index.get().load(Ordering::Acquire);
        let producer_position = self.producer_index.get().load(Ordering::Acquire);
        producer_position
            .wrapping_sub(consumer_position)
            .min(self.capacity)
    }

    pub fn is_empty(&self) -> bool {
        self.available_count() == 0
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }
}

impl<T> Drop for SpscRingBuffer<T> {
    fn drop(&mut self) {
        let consumer_position = self.consumer_index.get().load(Ordering::Relaxed);
        let producer_position = self.producer_index.get().load(Ordering::Relaxed);
        let pending_count = producer_position.wrapping_sub(consumer_position);

        for offset in 0..pending_count {
            let slot_index = self.slot_index(consumer_position.wrapping_add(offset));
            unsafe {
                (*self.buffer[slot_index].get()).assume_init_drop();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;
    use std::thread;

    #[test]
    fn test_push_pop_single() {
        let ring_buffer = SpscRingBuffer::<i32>::new(4);
        assert!(ring_buffer.push(42).is_ok());
        assert_eq!(ring_buffer.pop(), Some(42));
        assert_eq!(ring_buffer.pop(), None);
    }

    #[test]
    fn test_push_until_full() {
        let ring_buffer = SpscRingBuffer::<i32>::new(4);
        assert!(ring_buffer.push(1).is_ok());
        assert!(ring_buffer.push(2).is_ok());
        assert!(ring_buffer.push(3).is_ok());
        assert!(ring_buffer.push(4).is_ok());
        assert!(ring_buffer.push(5).is_err());
    }

    #[test]
    fn test_fifo_order() {
        let ring_buffer = SpscRingBuffer::<i32>::new(8);
        (0..5).for_each(|index| {
            ring_buffer.push(index).unwrap();
        });
        (0..5).for_each(|expected| {
            assert_eq!(ring_buffer.pop(), Some(expected));
        });
    }

    #[test]
    fn test_pop_batch() {
        let ring_buffer = SpscRingBuffer::<i32>::new(16);
        (0..10).for_each(|index| {
            ring_buffer.push(index).unwrap();
        });

        let mut batch_buffer: [MaybeUninit<i32>; 4] =
            unsafe { MaybeUninit::uninit().assume_init() };
        let popped_count = ring_buffer.pop_batch_into(&mut batch_buffer);
        assert_eq!(popped_count, 4);

        batch_buffer
            .iter()
            .take(popped_count)
            .enumerate()
            .for_each(|(index, slot)| {
                assert_eq!(unsafe { slot.assume_init() }, index as i32);
            });

        assert_eq!(ring_buffer.available_count(), 6);
    }

    #[test]
    fn test_wraparound() {
        let ring_buffer = SpscRingBuffer::<i32>::new(4);

        (0..3).for_each(|index| ring_buffer.push(index).unwrap());
        (0..3).for_each(|_| {
            ring_buffer.pop();
        });

        (10..14).for_each(|index| ring_buffer.push(index).unwrap());
        (10..14).for_each(|expected| {
            assert_eq!(ring_buffer.pop(), Some(expected));
        });
    }

    #[test]
    fn test_concurrent_pop_delivers_each_item_once() {
        let item_count = if cfg!(miri) { 64 } else { 65_536 };
        let ring_buffer = SpscRingBuffer::<usize>::new(item_count);
        (0..item_count).for_each(|item| ring_buffer.push(item).unwrap());
        let start = Barrier::new(2);

        let mut popped = thread::scope(|scope| {
            [(); 2]
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        std::iter::from_fn(|| ring_buffer.pop()).collect::<Vec<_>>()
                    })
                })
                .into_iter()
                .flat_map(|consumer| consumer.join().expect("consumer thread panicked"))
                .collect::<Vec<_>>()
        });

        popped.sort_unstable();
        assert!(
            popped.into_iter().eq(0..item_count),
            "two consumers must not pop the same item"
        );
    }

    #[test]
    fn test_concurrent_push_keeps_each_item() {
        let items_per_producer = if cfg!(miri) { 32 } else { 32_768 };
        let item_count = items_per_producer * 2;
        let ring_buffer = SpscRingBuffer::<usize>::new(item_count);
        let start = Barrier::new(2);

        thread::scope(|scope| {
            (0..2).for_each(|producer| {
                let (ring_buffer, start) = (&ring_buffer, &start);
                scope.spawn(move || {
                    start.wait();
                    (0..items_per_producer).for_each(|item| {
                        ring_buffer
                            .push(producer * items_per_producer + item)
                            .expect("ring has room for every item");
                    });
                });
            });
        });

        let mut pushed = std::iter::from_fn(|| ring_buffer.pop()).collect::<Vec<_>>();
        pushed.sort_unstable();
        assert!(
            pushed.into_iter().eq(0..item_count),
            "two producers must not write the same slot"
        );
    }

    #[test]
    fn test_push_pop_and_batch_survive_index_wraparound() {
        let ring_buffer = SpscRingBuffer::<usize>::new(4);
        let near_max = usize::MAX - 1;
        ring_buffer
            .producer_index
            .get()
            .store(near_max, Ordering::Relaxed);
        ring_buffer
            .consumer_index
            .get()
            .store(near_max, Ordering::Relaxed);

        for item in 0..4 {
            assert!(ring_buffer.push(item).is_ok());
        }
        assert!(ring_buffer.push(99).is_err());
        assert_eq!(ring_buffer.available_count(), 4);
        assert_eq!(ring_buffer.pop(), Some(0));
        assert_eq!(ring_buffer.available_count(), 3);

        let mut batch = [const { MaybeUninit::uninit() }; 4];
        let popped_count = ring_buffer.pop_batch_into(&mut batch);
        assert_eq!(popped_count, 3);
        let popped: Vec<usize> = batch[..popped_count]
            .iter()
            .map(|slot| unsafe { slot.assume_init() })
            .collect();
        assert_eq!(popped, vec![1, 2, 3]);
        assert_eq!(ring_buffer.available_count(), 0);
        assert_eq!(ring_buffer.pop(), None);
    }

    #[test]
    fn test_drop_releases_buffered_items_across_index_wraparound() {
        use std::sync::Arc;
        use std::sync::atomic::AtomicUsize;

        struct DropCounter(Arc<AtomicUsize>);
        impl Drop for DropCounter {
            fn drop(&mut self) {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
        }

        let dropped = Arc::new(AtomicUsize::new(0));
        {
            let ring_buffer = SpscRingBuffer::<DropCounter>::new(4);
            let near_max = usize::MAX - 1;
            ring_buffer
                .producer_index
                .get()
                .store(near_max, Ordering::Relaxed);
            ring_buffer
                .consumer_index
                .get()
                .store(near_max, Ordering::Relaxed);

            for _ in 0..4 {
                assert!(ring_buffer.push(DropCounter(Arc::clone(&dropped))).is_ok());
            }
            assert_eq!(dropped.load(Ordering::Relaxed), 0);
        }

        assert_eq!(dropped.load(Ordering::Relaxed), 4);
    }
}
