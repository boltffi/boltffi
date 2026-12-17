mod batch;
mod builtins;
mod bytes;
mod converted;
mod custom;
mod direct;
mod direct_enum;
mod direct_record;
mod direct_vec;
mod encoded;
mod fallible;
mod instance_handle;
pub mod kind;
mod optional_builtins;
mod received;
mod rejected;
mod scalar_option;
mod slot;
mod text;
mod void;

pub use batch::CrossingBatch;
pub use bytes::Bytes;
pub use converted::Converted;
pub use custom::{CustomWayOf, Representation};
pub use direct::{Direct, Number, NumberWay};
pub use direct_enum::{DirectEnum, Discriminated, OptionalEnum};
pub use direct_record::{
    Choose, Copied, Decided, DeclaredRecord, DirectRecord, FieldLayout, MemoryLayout, Offsets, Repr,
};
pub use direct_vec::{DirectSlice, DirectSliceMut, DirectVec};
pub use encoded::{Encoded, EncodedSlice};
pub use fallible::Fallible;
pub use instance_handle::{InstanceHandle, OptionalInstanceHandle};
#[cfg(feature = "url")]
pub use optional_builtins::url;
#[cfg(feature = "uuid")]
pub use optional_builtins::uuid;
pub use received::Received;
pub use rejected::{Invalid, Rejected, present};
#[cfg(all(target_arch = "wasm32", not(target_os = "wasi")))]
pub use scalar_option::NumberSlot;
pub use scalar_option::ScalarOption;
pub use slot::{
    BatchRequest, BatchReturn, BatchSlots, IntoRustMutParam, IntoRustParam, IntoRustRefParam,
    IntoRustReturn, MutSlots, OutOfRustParam, OutOfRustRefParam, OutOfRustReturn, RefSlots, Slots,
    ValueSlots,
};
pub use text::Text;
pub use void::Void;

/// The way `Self` crosses, as the binding classifier decided it.
///
/// `Home` is where the decision was rendered: `Self` for a declared type,
/// the declaring crate's anchor for a custom type, `()` for a builtin.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not declared for BoltFFI",
    label = "not declared",
    note = "add `#[data]` or `#[error]` to a record or enum, `#[export]` to a class, or declare a \
            foreign type with `custom_type!`",
    note = "`Duration`, `SystemTime`, `Uuid` and `Url` cross only while boltffi's `duration`, \
            `system-time`, `uuid` and `url` features are on"
)]
pub trait Crosses<Home>: Sized {
    type As: Crossing<Value = Self>;

    const KIND: u8 = <Self::As as Crossing>::KIND;

    #[inline(always)]
    unsafe fn receive_param(param: WayParam<Home, Self>) -> Result<Self, Rejected> {
        unsafe { <Self::As as Crossing>::receive_param(param) }
    }

    #[inline(always)]
    fn send_return(value: Self) -> WayReturn<Home, Self> {
        <Self::As as Crossing>::send_return(value)
    }

    #[inline(always)]
    fn rejected_return() -> WayReturn<Home, Self> {
        <Self::As as Crossing>::rejected_return()
    }

    #[inline(always)]
    fn lend(value: Self) -> Lent<Home, Self> {
        <Self::As as Crossing>::lend(value)
    }

    #[inline(always)]
    fn lent_param(lent: &Lent<Home, Self>) -> <Self::As as Crossing>::OutOfRustParam {
        <Self::As as Crossing>::lent_param(lent)
    }

    #[inline(always)]
    unsafe fn receive_return(
        returned: <Self::As as Crossing>::IntoRustReturn,
    ) -> Result<Self, Rejected> {
        unsafe { <Self::As as Crossing>::receive_return(returned) }
    }
}

type WayParam<Home, T> = <<T as Crosses<Home>>::As as Crossing>::IntoRustParam;
type WayReturn<Home, T> = <<T as Crosses<Home>>::As as Crossing>::OutOfRustReturn;

/// What keeps a `T` argument of a foreign function valid until the call returns.
pub type Lent<Home, T> = <<T as Crosses<Home>>::As as Crossing>::Lent;

/// What a `&T` parameter borrows from for the length of the call.
pub type HeldRef<Home, T> = <<T as CrossesByRef<Home>>::As as CrossingRef>::Held;

/// What keeps a `&T` argument of a foreign function valid until the call returns.
pub type LentRef<Home, T> = <<T as CrossesByRef<Home>>::As as LendingRef>::Lent;

/// What a `&mut T` parameter borrows from for the length of the call.
pub type HeldMut<Home, T> = <<T as CrossesByMut<Home>>::As as CrossingMut>::Held;

/// The way `Vec<Self>` crosses.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not declared for BoltFFI",
    label = "not declared",
    note = "add `#[data]` or `#[error]` to a record or enum, `#[export]` to a class, or declare a \
            foreign type with `custom_type!`",
    note = "`Duration`, `SystemTime`, `Uuid` and `Url` cross only while boltffi's `duration`, \
            `system-time`, `uuid` and `url` features are on"
)]
pub trait CrossesInSequence<Home>: Sized {
    type As: Crossing<Value = Vec<Self>>;
}

/// The way `Option<Self>` crosses.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not declared for BoltFFI",
    label = "not declared",
    note = "add `#[data]` or `#[error]` to a record or enum, `#[export]` to a class, or declare a \
            foreign type with `custom_type!`",
    note = "`Duration`, `SystemTime`, `Uuid` and `Url` cross only while boltffi's `duration`, \
            `system-time`, `uuid` and `url` features are on"
)]
pub trait CrossesInOption<Home>: Sized {
    type As: Crossing<Value = Option<Self>>;
}

/// The way `Self` crosses as the item of a stream, a batch at a time.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not declared for BoltFFI",
    label = "not declared",
    note = "add `#[data]` or `#[error]` to a record or enum, `#[export]` to a class, or declare a \
            foreign type with `custom_type!`",
    note = "`Duration`, `SystemTime`, `Uuid` and `Url` cross only while boltffi's `duration`, \
            `system-time`, `uuid` and `url` features are on"
)]
pub trait CrossesInStream<Home>: Sized {
    type As: CrossingBatch<Value = Self>;

    const KIND: u8 = <Self::As as Crossing>::KIND;

    #[inline(always)]
    unsafe fn pop_batch(
        subscription: &crate::runtime::subscription::EventSubscription<Self>,
        request: <Self::As as CrossingBatch>::BatchRequest,
    ) -> <Self::As as CrossingBatch>::Batch
    where
        Self: Send + 'static,
    {
        unsafe { <Self::As as CrossingBatch>::pop_batch(subscription, request) }
    }

    #[inline(always)]
    fn empty_batch() -> <Self::As as CrossingBatch>::Batch {
        <Self::As as CrossingBatch>::empty_batch()
    }
}

/// The way `&[Self]` crosses as a Rust function's parameter.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not declared for BoltFFI",
    label = "not declared",
    note = "add `#[data]` or `#[error]` to a record or enum, `#[export]` to a class, or declare a \
            foreign type with `custom_type!`",
    note = "`Duration`, `SystemTime`, `Uuid` and `Url` cross only while boltffi's `duration`, \
            `system-time`, `uuid` and `url` features are on"
)]
pub trait CrossesInSlice<Home>: Sized {
    type As: CrossingRef<Target = [Self]>;
}

/// The way `&mut [Self]` crosses as a Rust function's parameter.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not declared for BoltFFI",
    label = "not declared",
    note = "add `#[data]` or `#[error]` to a record or enum, `#[export]` to a class, or declare a \
            foreign type with `custom_type!`",
    note = "`Duration`, `SystemTime`, `Uuid` and `Url` cross only while boltffi's `duration`, \
            `system-time`, `uuid` and `url` features are on"
)]
pub trait CrossesInSliceMut<Home>: Sized {
    type As: CrossingMut<Target = [Self]>;
}

/// The way `&Self` crosses as a Rust function's parameter.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not declared for BoltFFI",
    label = "not declared",
    note = "add `#[data]` or `#[error]` to a record or enum, `#[export]` to a class, or declare a \
            foreign type with `custom_type!`",
    note = "`Duration`, `SystemTime`, `Uuid` and `Url` cross only while boltffi's `duration`, \
            `system-time`, `uuid` and `url` features are on"
)]
pub trait CrossesByRef<Home> {
    type As: CrossingRef<Target = Self>;

    const KIND: u8 = <Self::As as CrossingRef>::KIND;

    #[inline(always)]
    unsafe fn hold(
        param: <Self::As as CrossingRef>::Param,
    ) -> Result<HeldRef<Home, Self>, Rejected> {
        unsafe { <Self::As as CrossingRef>::hold(param) }
    }

    #[inline(always)]
    fn borrow(held: &HeldRef<Home, Self>) -> &Self {
        <Self::As as CrossingRef>::borrow(held)
    }

    #[inline(always)]
    unsafe fn retain(
        param: <Self::As as CrossingRef>::Param,
    ) -> Result<<Self::As as RetainingRef>::Retained, Rejected>
    where
        Self::As: RetainingRef,
    {
        unsafe { <Self::As as RetainingRef>::retain(param) }
    }

    #[inline(always)]
    fn borrow_retained(retained: &<Self::As as RetainingRef>::Retained) -> &Self
    where
        Self::As: RetainingRef,
    {
        <Self::As as RetainingRef>::borrow_retained(retained)
    }

    #[inline(always)]
    fn lend(value: &Self) -> LentRef<Home, Self>
    where
        Self::As: LendingRef,
    {
        <Self::As as LendingRef>::lend(value)
    }

    #[inline(always)]
    fn lent_param(lent: &LentRef<Home, Self>) -> <Self::As as LendingRef>::OutOfRustParam
    where
        Self::As: LendingRef,
    {
        <Self::As as LendingRef>::lent_param(lent)
    }
}

/// The way `&mut Self` crosses as a Rust function's parameter.
#[diagnostic::on_unimplemented(
    message = "`{Self}` can't cross BoltFFI as `&mut`",
    label = "not passable as `&mut`",
    note = "a `&mut` class parameter needs `#[export(single_threaded)]` on the class's struct or \
            enum, since a thread-safe class can be borrowed from many threads at once",
    note = "a type BoltFFI doesn't know needs `#[data]`, `#[error]`, `#[export]` or `custom_type!`"
)]
pub trait CrossesByMut<Home> {
    type As: CrossingMut<Target = Self>;

    const KIND: u8 = <Self::As as CrossingMut>::KIND;

    #[inline(always)]
    unsafe fn hold(
        param: <Self::As as CrossingMut>::Param,
    ) -> Result<HeldMut<Home, Self>, Rejected> {
        unsafe { <Self::As as CrossingMut>::hold(param) }
    }

    #[inline(always)]
    fn borrow_mut(held: &mut HeldMut<Home, Self>) -> &mut Self {
        <Self::As as CrossingMut>::borrow_mut(held)
    }

    #[inline(always)]
    unsafe fn write_back(held: HeldMut<Home, Self>, param: <Self::As as CrossingMut>::Param) {
        unsafe { <Self::As as CrossingMut>::write_back(held, param) }
    }

    #[inline(always)]
    unsafe fn retain(
        param: <Self::As as CrossingMut>::Param,
    ) -> Result<<Self::As as RetainingMut>::Retained, Rejected>
    where
        Self::As: RetainingMut,
    {
        unsafe { <Self::As as RetainingMut>::retain(param) }
    }

    #[inline(always)]
    fn borrow_retained(retained: &mut <Self::As as RetainingMut>::Retained) -> &mut Self
    where
        Self::As: RetainingMut,
    {
        <Self::As as RetainingMut>::borrow_retained(retained)
    }
}

/// One way values cross, in every position.
///
/// # Safety
///
/// Each slot type must be the value foreign code passes or receives for
/// that position, and each conversion must uphold the ownership the
/// position describes.
pub unsafe trait Crossing {
    type Value;
    const KIND: u8;
    type IntoRustParam;
    type OutOfRustReturn;
    type OutOfRustParam;
    type Lent;
    type IntoRustReturn;

    unsafe fn receive_param(param: Self::IntoRustParam) -> Result<Self::Value, Rejected>;

    fn send_return(value: Self::Value) -> Self::OutOfRustReturn;

    fn rejected_return() -> Self::OutOfRustReturn;

    fn lend(value: Self::Value) -> Self::Lent;

    fn lent_param(lent: &Self::Lent) -> Self::OutOfRustParam;

    unsafe fn receive_return(returned: Self::IntoRustReturn) -> Result<Self::Value, Rejected>;
}

/// One way `&Target` crosses as a Rust function's parameter.
///
/// # Safety
///
/// [`Self::borrow`] must only reach memory that [`Self::hold`] validated
/// and that stays valid while the held value lives.
pub unsafe trait CrossingRef {
    type Target: ?Sized;
    const KIND: u8;
    type Param;
    type Held;

    unsafe fn hold(param: Self::Param) -> Result<Self::Held, Rejected>;

    fn borrow(held: &Self::Held) -> &Self::Target;
}

/// One way a `&Target` Rust lends to a foreign function crosses.
///
/// A borrowed argument stays the caller's: the foreign function reads it for
/// the length of the call and copies anything it keeps. A way whose values
/// only cross by moving them, such as a class handle, does not lend borrows.
///
/// # Safety
///
/// [`Self::lent_param`] must describe the value [`Self::lend`] was given for
/// as long as what it returned lives, and only while the value does.
pub unsafe trait LendingRef: CrossingRef {
    type Lent;
    type OutOfRustParam;

    fn lend(value: &Self::Target) -> Self::Lent;

    fn lent_param(lent: &Self::Lent) -> Self::OutOfRustParam;
}

/// One way of crossing whose `&Target` parameter an async function can keep
/// across an await: what it retains keeps the borrowed value alive for as
/// long as the future runs, after the foreign caller has moved on.
///
/// # Safety
///
/// [`Self::borrow_retained`] must only reach a value that what
/// [`Self::retain`] returned keeps alive.
#[diagnostic::on_unimplemented(
    message = "an async export keeps a borrowed argument across an await only when it is an exported class",
    note = "take the argument by value instead"
)]
pub unsafe trait RetainingRef: CrossingRef {
    type Retained: Send + 'static;

    unsafe fn retain(param: Self::Param) -> Result<Self::Retained, Rejected>;

    fn borrow_retained(retained: &Self::Retained) -> &Self::Target;
}

/// One way `&mut Target` crosses as a Rust function's parameter.
///
/// # Safety
///
/// [`Self::borrow_mut`] must only reach memory that [`Self::hold`]
/// validated, and [`Self::write_back`] must leave the parameter describing
/// the value as the call left it.
pub unsafe trait CrossingMut {
    type Target: ?Sized;
    const KIND: u8;
    type Param: Copy;
    type Held;

    unsafe fn hold(param: Self::Param) -> Result<Self::Held, Rejected>;

    fn borrow_mut(held: &mut Self::Held) -> &mut Self::Target;

    unsafe fn write_back(held: Self::Held, param: Self::Param);
}

/// One way of crossing whose `&mut Target` parameter an async function can
/// keep across an await, the way [`RetainingRef`] keeps a `&Target`.
///
/// # Safety
///
/// [`Self::borrow_retained`] must only reach a value that what
/// [`Self::retain`] returned keeps alive.
#[diagnostic::on_unimplemented(
    message = "an async export keeps a mutably borrowed argument across an await only when it is an exported class",
    note = "take the argument by value instead"
)]
pub unsafe trait RetainingMut: CrossingMut {
    type Retained: Send + 'static;

    unsafe fn retain(param: Self::Param) -> Result<Self::Retained, Rejected>;

    fn borrow_retained(retained: &mut Self::Retained) -> &mut Self::Target;
}
