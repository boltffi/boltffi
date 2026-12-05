use core::marker::PhantomData;

#[cfg(any(not(target_arch = "wasm32"), target_os = "wasi"))]
mod native;
#[cfg(all(target_arch = "wasm32", not(target_os = "wasi")))]
mod wasm32;

#[cfg(all(target_arch = "wasm32", not(target_os = "wasi")))]
pub use wasm32::NumberSlot;

/// An `Option` of a number or `bool` that crosses with no encoding.
///
/// Native code passes a presence flag beside the value. Wasm32 carries it in
/// one slot JavaScript reads as a number, with a value no number takes
/// standing for `None`.
pub struct ScalarOption<Value>(PhantomData<Value>);
