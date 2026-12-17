use core::marker::PhantomData;

use super::{
    Bytes, Crossing, CrossingBatch, CrossingMut, CrossingRef, DeclaredRecord, Direct, DirectEnum,
    DirectRecord, DirectSlice, DirectSliceMut, DirectVec, Discriminated, Encoded, InstanceHandle,
    LendingRef, OptionalEnum, ScalarOption, Text, Void, kind,
};
use crate::types::FfiFallible;

/// The slots a `Value` crosses in, looked up by the kind of its way of
/// crossing.
///
/// A slot is spelled from the value as written and its kind, never from the
/// crate that declared the value, so a wrapper can name the slot of a type
/// declared anywhere. Each kind reads its slot types from one way that
/// crosses in them, so the ways stay their only source.
///
/// # Example
///
/// `IntoRustParam<Meters, { <Meters as Crosses<_>>::KIND }>` is `f64` when
/// `Meters` is an alias of `f64`.
pub struct Slots<Value: ?Sized>(PhantomData<Value>);

/// The slots of a value crossing by value, for one kind.
pub trait ValueSlots<const KIND: u8> {
    type IntoRustParam;
    type OutOfRustReturn;
    type OutOfRustParam;
    type IntoRustReturn;
}

/// The slots of a value lent by shared reference, for one kind.
pub trait RefSlots<const KIND: u8> {
    type Param;
    type OutOfRustParam;
}

/// The slot of a value lent by mutable reference, for one kind.
pub trait MutSlots<const KIND: u8> {
    type Param;
}

/// The slot foreign code passes for a `Value` parameter of a Rust function.
pub type IntoRustParam<Value, const KIND: u8> = <Slots<Value> as ValueSlots<KIND>>::IntoRustParam;

/// The slot a Rust function returns a `Value` in.
pub type OutOfRustReturn<Value, const KIND: u8> =
    <Slots<Value> as ValueSlots<KIND>>::OutOfRustReturn;

/// The slot Rust passes a `Value` argument of a foreign function in.
pub type OutOfRustParam<Value, const KIND: u8> = <Slots<Value> as ValueSlots<KIND>>::OutOfRustParam;

/// The slot a foreign function returns a `Value` in.
pub type IntoRustReturn<Value, const KIND: u8> = <Slots<Value> as ValueSlots<KIND>>::IntoRustReturn;

/// The slots a batch of `Value` stream items crosses in, for one kind.
pub trait BatchSlots<const KIND: u8> {
    type Request;
    type Batch;
}

/// What foreign code passes to ask a stream of `Value` for a batch.
pub type BatchRequest<Value, const KIND: u8> = <Slots<Value> as BatchSlots<KIND>>::Request;

/// What foreign code receives for a batch of a stream of `Value`.
pub type BatchReturn<Value, const KIND: u8> = <Slots<Value> as BatchSlots<KIND>>::Batch;

/// The slot foreign code passes for a `&Value` parameter of a Rust function.
pub type IntoRustRefParam<Value, const KIND: u8> = <Slots<Value> as RefSlots<KIND>>::Param;

/// The slot Rust passes a `&Value` argument of a foreign function in.
pub type OutOfRustRefParam<Value, const KIND: u8> =
    <Slots<Value> as RefSlots<KIND>>::OutOfRustParam;

/// The slot foreign code passes for a `&mut Value` parameter of a Rust function.
pub type IntoRustMutParam<Value, const KIND: u8> = <Slots<Value> as MutSlots<KIND>>::Param;

macro_rules! value_slots {
    ($([$($generics:tt)*] $kind:expr, $target:ty => $way:ty $(, where [$($bound:tt)+])?;)*) => {$(
        impl<$($generics)*> ValueSlots<{ $kind }> for Slots<$target> $(where $($bound)+)? {
            type IntoRustParam = <$way as Crossing>::IntoRustParam;
            type OutOfRustReturn = <$way as Crossing>::OutOfRustReturn;
            type OutOfRustParam = <$way as Crossing>::OutOfRustParam;
            type IntoRustReturn = <$way as Crossing>::IntoRustReturn;
        }
    )*};
}

macro_rules! fallible_slots {
    ($($kind:expr),* $(,)?) => {$(
        impl<Success, Error> ValueSlots<{ kind::fallible($kind) }> for Slots<Result<Success, Error>>
        where
            Slots<Success>: ValueSlots<{ $kind }>,
        {
            type IntoRustParam = <Bytes as Crossing>::IntoRustParam;
            type OutOfRustReturn =
                FfiFallible<<Slots<Success> as ValueSlots<{ $kind }>>::OutOfRustReturn>;
            type OutOfRustParam = <Bytes as Crossing>::OutOfRustParam;
            type IntoRustReturn =
                FfiFallible<<Slots<Success> as ValueSlots<{ $kind }>>::IntoRustReturn>;
        }
    )*};
}

macro_rules! number_slots {
    ($($kind:ident => $number:ty),* $(,)?) => {$(
        value_slots!([Value: ?Sized] kind::$kind, Value => Direct<$number>;);

        impl<Value: ?Sized> RefSlots<{ kind::$kind }> for Slots<Value> {
            type Param = <Direct<$number> as CrossingRef>::Param;
            type OutOfRustParam = <Direct<$number> as LendingRef>::OutOfRustParam;
        }

        impl<Value: ?Sized> MutSlots<{ kind::$kind }> for Slots<Value> {
            type Param = <Direct<$number> as CrossingMut>::Param;
        }

        impl<Value: ?Sized> BatchSlots<{ kind::$kind }> for Slots<Value> {
            type Request = <Direct<$number> as CrossingBatch>::BatchRequest;
            type Batch = <Direct<$number> as CrossingBatch>::Batch;
        }

        fallible_slots!(kind::$kind);
    )*};
}

macro_rules! option_slots {
    ($($kind:ident => $number:ty),* $(,)?) => {$(
        value_slots!([Value: ?Sized] kind::option(kind::$kind), Value => ScalarOption<$number>;);

        fallible_slots!(kind::option(kind::$kind));
    )*};
}

number_slots!(
    BOOL => bool,
    I8 => i8,
    U8 => u8,
    I16 => i16,
    U16 => u16,
    I32 => i32,
    U32 => u32,
    I64 => i64,
    U64 => u64,
    ISIZE => isize,
    USIZE => usize,
    F32 => f32,
    F64 => f64,
);

option_slots!(
    BOOL => bool,
    I8 => i8,
    U8 => u8,
    I16 => i16,
    U16 => u16,
    I32 => i32,
    U32 => u32,
    ISIZE => isize,
    USIZE => usize,
    F64 => f64,
);

#[cfg(any(not(target_arch = "wasm32"), target_os = "wasi"))]
option_slots!(
    I64 => i64,
    U64 => u64,
    F32 => f32,
);

value_slots! {
    [Value: ?Sized] kind::VOID, Value => Void;
    [Value: ?Sized] kind::BUFFER, Value => Bytes;
    [Element: Copy + Send + 'static] kind::SPAN, Vec<Element> => DirectVec<Element>;
    [Record: DeclaredRecord + Copy] kind::RECORD, Record => DirectRecord<Record>;
    [Enum: Discriminated] kind::ENUM, Enum => DirectEnum<Enum>;
    [Enum] kind::OPTIONAL_ENUM, Option<Enum> => OptionalEnum<Enum>, where [OptionalEnum<Enum>: Crossing];
    [Class] kind::HANDLE, Class => InstanceHandle<Class>;
}

impl<Value: ?Sized> BatchSlots<{ kind::BUFFER }> for Slots<Value> {
    type Request = <Encoded<u8> as CrossingBatch>::BatchRequest;
    type Batch = <Encoded<u8> as CrossingBatch>::Batch;
}

impl<Record: DeclaredRecord + Copy> BatchSlots<{ kind::RECORD }> for Slots<Record> {
    type Request = <DirectRecord<Record> as CrossingBatch>::BatchRequest;
    type Batch = <DirectRecord<Record> as CrossingBatch>::Batch;
}

impl<Enum: Discriminated> BatchSlots<{ kind::ENUM }> for Slots<Enum> {
    type Request = <DirectEnum<Enum> as CrossingBatch>::BatchRequest;
    type Batch = <DirectEnum<Enum> as CrossingBatch>::Batch;
}

impl<Value: ?Sized> RefSlots<{ kind::BUFFER }> for Slots<Value> {
    type Param = <Bytes as CrossingRef>::Param;
    type OutOfRustParam = <Bytes as LendingRef>::OutOfRustParam;
}

impl<Value: ?Sized> MutSlots<{ kind::WRITEBACK }> for Slots<Value> {
    type Param = <Text as CrossingMut>::Param;
}

impl<Element: Copy> RefSlots<{ kind::SPAN }> for Slots<[Element]> {
    type Param = <DirectSlice<Element> as CrossingRef>::Param;
    type OutOfRustParam = <DirectSlice<Element> as LendingRef>::OutOfRustParam;
}

impl<Element: Copy> MutSlots<{ kind::SPAN_MUT }> for Slots<[Element]> {
    type Param = <DirectSliceMut<Element> as CrossingMut>::Param;
}

impl<Record: DeclaredRecord + Copy> RefSlots<{ kind::RECORD }> for Slots<Record> {
    type Param = <DirectRecord<Record> as CrossingRef>::Param;
    type OutOfRustParam = <DirectRecord<Record> as LendingRef>::OutOfRustParam;
}

impl<Record: DeclaredRecord + Copy> MutSlots<{ kind::RECORD }> for Slots<Record> {
    type Param = <DirectRecord<Record> as CrossingMut>::Param;
}

impl<Enum: Discriminated> RefSlots<{ kind::ENUM }> for Slots<Enum> {
    type Param = <DirectEnum<Enum> as CrossingRef>::Param;
    type OutOfRustParam = <DirectEnum<Enum> as LendingRef>::OutOfRustParam;
}

impl<Enum: Discriminated> MutSlots<{ kind::ENUM }> for Slots<Enum> {
    type Param = <DirectEnum<Enum> as CrossingMut>::Param;
}

impl<Class> RefSlots<{ kind::HANDLE }> for Slots<Class> {
    type Param = <InstanceHandle<Class> as CrossingRef>::Param;
    type OutOfRustParam = <InstanceHandle<Class> as Crossing>::OutOfRustParam;
}

impl<Class> MutSlots<{ kind::HANDLE }> for Slots<Class> {
    type Param = <InstanceHandle<Class> as CrossingMut>::Param;
}

fallible_slots!(
    kind::VOID,
    kind::RECORD,
    kind::ENUM,
    kind::BUFFER,
    kind::SPAN,
    kind::HANDLE,
    kind::OPTIONAL_ENUM,
);

#[cfg(test)]
mod tests {
    use core::any::TypeId;

    use super::*;
    use crate::crossing::{Converted, DirectVec, Encoded, Fallible, FieldLayout, Repr};
    use crate::custom_ffi::CustomType;
    use crate::types::{FfiBuf, FfiSpan, FfiSpanMut};

    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    #[repr(C)]
    struct Point {
        x: f64,
        y: f64,
    }

    unsafe impl DeclaredRecord for Point {
        const REPR: &'static [Repr] = &[];
        const FIELDS: &'static [Option<FieldLayout>] =
            &[Some(FieldLayout::scalar(8)), Some(FieldLayout::scalar(8))];
    }

    struct Millis(i64);

    enum Home {}

    impl CustomType<Home> for Millis {
        type Repr = i64;
        type Error = String;

        fn into_ffi(value: &Self) -> i64 {
            value.0
        }

        fn try_from_ffi(repr: i64) -> Result<Self, String> {
            Ok(Millis(repr))
        }
    }

    fn same<Left: 'static, Right: 'static>() -> bool {
        TypeId::of::<Left>() == TypeId::of::<Right>()
    }

    #[test]
    fn a_number_kind_names_the_number_whatever_value_holds_it() {
        type Timestamp = Converted<Millis, Home, Direct<i64>>;

        assert_eq!(<Timestamp as Crossing>::KIND, kind::I64);
        assert!(same::<IntoRustParam<Millis, { kind::I64 }>, i64>());
        assert!(same::<<Timestamp as Crossing>::IntoRustParam, i64>());
    }

    #[test]
    fn an_encoded_value_crosses_in_the_buffer_kind() {
        type Route = Encoded<Vec<String>>;

        assert_eq!(<Route as Crossing>::KIND, kind::BUFFER);
        assert!(same::<IntoRustParam<Vec<String>, { kind::BUFFER }>, FfiSpan>());
        assert!(same::<OutOfRustReturn<Vec<String>, { kind::BUFFER }>, FfiBuf>());
        assert_eq!(<Text as Crossing>::KIND, kind::BUFFER);
    }

    #[test]
    fn a_vector_of_numbers_crosses_in_a_span_of_its_elements() {
        assert_eq!(<DirectVec<u32> as Crossing>::KIND, kind::SPAN);
        assert!(same::<IntoRustParam<Vec<u32>, { kind::SPAN }>, FfiSpan<u32>>());
        assert!(same::<OutOfRustReturn<Vec<u32>, { kind::SPAN }>, FfiBuf>());
        assert!(same::<
            IntoRustRefParam<[Point], { kind::SPAN }>,
            FfiSpan<Point>,
        >());
        assert!(same::<
            IntoRustMutParam<[f64], { kind::SPAN_MUT }>,
            FfiSpanMut<f64>,
        >());
        assert!(same::<IntoRustMutParam<[u8], { kind::SPAN_MUT }>, FfiSpanMut>());
    }

    #[test]
    fn a_record_of_numbers_crosses_in_its_own_memory() {
        assert_eq!(<DirectRecord<Point> as Crossing>::KIND, kind::RECORD);
        assert!(same::<
            IntoRustParam<Point, { kind::RECORD }>,
            <DirectRecord<Point> as Crossing>::IntoRustParam,
        >());
        assert!(same::<OutOfRustReturn<Point, { kind::RECORD }>, Point>());
    }

    #[test]
    fn an_optional_number_crosses_in_its_numbers_option_slot() {
        assert_eq!(
            <ScalarOption<i64> as Crossing>::KIND,
            kind::option(kind::I64)
        );
        assert!(same::<
            IntoRustParam<Option<i64>, { kind::option(kind::I64) }>,
            <ScalarOption<i64> as Crossing>::IntoRustParam,
        >());
    }

    #[test]
    fn a_returned_result_carries_its_success_values_slot() {
        type Counted = Fallible<u32, String, Direct<u32>, ((), ())>;

        assert_eq!(<Counted as Crossing>::KIND, kind::fallible(kind::U32));
        assert!(same::<
            OutOfRustReturn<Result<u32, String>, { kind::fallible(kind::U32) }>,
            <Counted as Crossing>::OutOfRustReturn,
        >());
        assert!(same::<
            OutOfRustReturn<Result<Point, String>, { kind::fallible(kind::RECORD) }>,
            FfiFallible<Point>,
        >());
    }
}
