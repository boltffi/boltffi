use core::mem::MaybeUninit;

use super::{
    Crossing, DeclaredRecord, Direct, DirectEnum, DirectRecord, Discriminated, Encoded, Number,
};
use crate::runtime::subscription::EventSubscription;
use crate::types::{FfiBuf, FfiSpanMut};
use crate::wire::{WireDecode, WireEncode};

/// A way of crossing that a stream hands foreign code its values in, a batch
/// at a time.
///
/// A way whose values cross as their own slot fills a span of slots foreign
/// code lends and returns how many it filled. An encoded way returns the
/// batch encoded.
///
/// # Safety
///
/// [`Self::pop_batch`] must initialize only slots inside the span it is
/// lent, and return exactly how many it initialized.
pub unsafe trait CrossingBatch: Crossing {
    type BatchRequest;
    type Batch;

    unsafe fn pop_batch(
        subscription: &EventSubscription<Self::Value>,
        request: Self::BatchRequest,
    ) -> Self::Batch
    where
        Self::Value: Send + 'static;

    fn empty_batch() -> Self::Batch;
}

unsafe fn lent_slots<'lent, Slot>(span: FfiSpanMut<Slot>) -> &'lent mut [MaybeUninit<Slot>] {
    match span.ptr.is_null() || span.len == 0 {
        true => &mut [],
        false => unsafe { core::slice::from_raw_parts_mut(span.ptr.cast(), span.len) },
    }
}

unsafe impl<Value: Number> CrossingBatch for Direct<Value> {
    type BatchRequest = FfiSpanMut<Value>;
    type Batch = usize;

    unsafe fn pop_batch(subscription: &EventSubscription<Value>, slots: FfiSpanMut<Value>) -> usize
    where
        Value: Send + 'static,
    {
        subscription.pop_batch_into(unsafe { lent_slots::<Value>(slots) })
    }

    fn empty_batch() -> usize {
        0
    }
}

unsafe impl<Record> CrossingBatch for DirectRecord<Record>
where
    Record: DeclaredRecord + Copy,
{
    type BatchRequest = FfiSpanMut<Record>;
    type Batch = usize;

    unsafe fn pop_batch(
        subscription: &EventSubscription<Record>,
        slots: FfiSpanMut<Record>,
    ) -> usize
    where
        Record: Send + 'static,
    {
        subscription.pop_batch_into(unsafe { lent_slots::<Record>(slots) })
    }

    fn empty_batch() -> usize {
        0
    }
}

unsafe impl<Enum: Discriminated> CrossingBatch for DirectEnum<Enum> {
    type BatchRequest = FfiSpanMut<Enum::Discriminant>;
    type Batch = usize;

    unsafe fn pop_batch(
        subscription: &EventSubscription<Enum>,
        slots: FfiSpanMut<Enum::Discriminant>,
    ) -> usize
    where
        Enum: Send + 'static,
    {
        unsafe { lent_slots::<Enum::Discriminant>(slots) }
            .iter_mut()
            .map_while(|slot| {
                let item = subscription.pop_event()?;
                slot.write(item.discriminant());
                Some(())
            })
            .count()
    }

    fn empty_batch() -> usize {
        0
    }
}

unsafe impl<Value, Home> CrossingBatch for Encoded<Value, Home>
where
    Value: WireEncode<Home> + WireDecode<Home>,
{
    type BatchRequest = usize;
    type Batch = FfiBuf;

    unsafe fn pop_batch(subscription: &EventSubscription<Value>, max_count: usize) -> FfiBuf
    where
        Value: Send + 'static,
    {
        let mut items = Vec::with_capacity(max_count.min(subscription.available_count()));
        items.extend(core::iter::from_fn(|| subscription.pop_event()).take(max_count));
        match items.is_empty() {
            true => FfiBuf::default(),
            false => <Encoded<Vec<Value>, Home> as Crossing>::send_return(items),
        }
    }

    fn empty_batch() -> FfiBuf {
        FfiBuf::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crossing::{FieldLayout, Repr};

    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    #[repr(C)]
    struct Sample {
        at: f64,
        value: f64,
    }

    unsafe impl DeclaredRecord for Sample {
        const REPR: &'static [Repr] = &[];
        const FIELDS: &'static [Option<FieldLayout>] = &[Some(FieldLayout::scalar(8)); 2];
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Signal {
        Low = 0,
        High = 1,
    }

    unsafe impl Discriminated for Signal {
        type Discriminant = i32;

        fn discriminant(&self) -> i32 {
            *self as i32
        }

        fn from_discriminant(discriminant: i32) -> Option<Self> {
            match discriminant {
                0 => Some(Self::Low),
                1 => Some(Self::High),
                _ => None,
            }
        }
    }

    fn subscription<Item>(items: &[Item]) -> EventSubscription<Item>
    where
        Item: Clone + Send + 'static,
    {
        let subscription = EventSubscription::new(8);
        items.iter().cloned().for_each(|item| {
            subscription.push_event(item);
        });
        subscription
    }

    #[test]
    fn a_batch_of_records_fills_the_lent_slots_it_has_room_for() {
        let samples = [
            Sample {
                at: 1.0,
                value: 2.0,
            },
            Sample {
                at: 3.0,
                value: 4.0,
            },
            Sample {
                at: 5.0,
                value: 6.0,
            },
        ];
        let subscription = subscription(&samples);
        let mut slots = [Sample::default(); 2];

        let filled = unsafe {
            <DirectRecord<Sample> as CrossingBatch>::pop_batch(
                &subscription,
                FfiSpanMut::of(&mut slots),
            )
        };

        assert_eq!(filled, 2);
        assert_eq!(slots, [samples[0], samples[1]]);
    }

    #[test]
    fn a_batch_of_variants_fills_the_lent_slots_with_discriminants() {
        let subscription = subscription(&[Signal::High, Signal::Low]);
        let mut slots = [-1_i32; 4];

        let filled = unsafe {
            <DirectEnum<Signal> as CrossingBatch>::pop_batch(
                &subscription,
                FfiSpanMut::of(&mut slots),
            )
        };

        assert_eq!(filled, 2);
        assert_eq!(slots[..2], [1, 0]);
    }

    #[test]
    fn a_batch_lent_no_slots_takes_nothing() {
        let subscription = subscription(&[7_u32]);

        let filled = unsafe {
            <Direct<u32> as CrossingBatch>::pop_batch(&subscription, FfiSpanMut::empty())
        };

        assert_eq!(filled, 0);
        assert_eq!(subscription.pop_event(), Some(7));
    }

    #[test]
    fn an_encoded_batch_returns_at_most_the_items_asked_for() {
        let subscription = subscription(&["a".to_owned(), "b".to_owned(), "c".to_owned()]);

        let batch = unsafe { <Encoded<String> as CrossingBatch>::pop_batch(&subscription, 2) };

        let items =
            crate::wire::decode::<Vec<String>, ()>(unsafe { batch.as_byte_slice() }).unwrap();
        assert_eq!(items, ["a", "b"]);
        assert_eq!(subscription.pop_event().as_deref(), Some("c"));
    }

    #[test]
    fn an_empty_encoded_batch_is_an_empty_buffer() {
        let subscription = subscription::<String>(&[]);

        let batch = unsafe { <Encoded<String> as CrossingBatch>::pop_batch(&subscription, 4) };

        assert!(unsafe { batch.as_byte_slice() }.is_empty());
    }
}
