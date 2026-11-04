//! Expose a Rust library to Swift, Kotlin, Java, C#, Python, TypeScript and more.
//!
//! Mark what crosses the boundary with these macros, then run the `boltffi` CLI to build the
//! library and generate the bindings for each target.
//!
//! ```
//! use boltffi::{data, export};
//!
//! boltffi::scaffolding!();
//!
//! #[data]
//! #[derive(Clone, Copy)]
//! pub struct Point {
//!     pub x: f64,
//!     pub y: f64,
//! }
//!
//! #[export]
//! pub fn midpoint(a: Point, b: Point) -> Point {
//!     Point { x: (a.x + b.x) / 2.0, y: (a.y + b.y) / 2.0 }
//! }
//! # fn main() {}
//! ```
//!
//! See the [user guide](https://boltffi.dev/docs/overview) and
//! [Getting started](https://boltffi.dev/docs/getting-started).

extern crate self as boltffi;

/// Re-exported so generated user-crate stubs and Dart `@Native` bindings
/// can reach the dual-path runtime without a second crate dependency.
#[cfg(feature = "dart")]
#[doc(hidden)]
pub use boltffi_dart_runtime as __dart_runtime;

/// Sync-export enter/leave used by generated `no_mangle` wrappers.
///
/// Real tracking lives in `boltffi_dart_runtime` when the `dart` feature is
/// on; otherwise this is a no-op so non-Dart crates never need
/// `cfg(boltffi_dart)` (which would trip `unexpected_cfgs`).
#[doc(hidden)]
pub mod __dart_sync_ffi {
    #[cfg(feature = "dart")]
    pub use boltffi_dart_runtime::SyncFfiScope;

    #[cfg(not(feature = "dart"))]
    pub struct SyncFfiScope;

    #[cfg(not(feature = "dart"))]
    impl SyncFfiScope {
        #[inline(always)]
        pub fn enter() -> Self {
            Self
        }
    }
}

pub use boltffi_core::{
    ArcFromCallbackHandle, BoxFromCallbackHandle, CallbackForeignType, CallbackHandle,
    CustomFfiConvertible, CustomTypeConversionError, EventSubscription, FfiType, InternedString,
    InternedStringPool, InternedStringRepr, StreamProducer, UnexpectedFfiCallbackError, custom_ffi,
    custom_type, data, default, error, export, ffi_stream, name, scaffolding, skip,
};

/// Defines a static interned-string pool.
///
/// Pool values must be unique so one semantic string cannot have multiple wire IDs.
///
/// ```
/// boltffi::interned_string_pool! {
///     pub BrowserName {
///         Chrome = "Chrome",
///     }
/// }
///
/// let value = boltffi::InternedString::<BrowserName>::from_str("Chrome");
/// assert_eq!(value, BrowserName::CHROME);
/// ```
///
/// ```compile_fail
/// boltffi::interned_string_pool! {
///     pub BrowserName {
///         CHROME = "Chrome",
///         CHROMIUM = "Chrome",
///     }
/// }
/// ```
pub use boltffi_core::interned_string_pool;

/// Keeps a source record in bindgen's metadata build and drops it from every other build,
/// so records never reach a shipped binary.
#[cfg(boltffi_source_records)]
#[doc(hidden)]
#[macro_export]
macro_rules! __source_record {
    ($($record:tt)*) => { $($record)* };
}

#[cfg(not(boltffi_source_records))]
#[doc(hidden)]
#[macro_export]
macro_rules! __source_record {
    ($($record:tt)*) => {};
}

#[doc(hidden)]
pub mod __private {
    pub use crate::__source_record as source_record;
    pub use boltffi_core::CfgEval;
    pub use boltffi_core::capture;
    pub use boltffi_core::crossing;
    pub use boltffi_core::{
        ArcFromCallbackHandle, AsyncCallback, AsyncCallbackString, AsyncCallbackVoid,
        BoxFromCallbackHandle, CallbackErrorOf, CallbackForeignType, CallbackHandle,
        CallbackLocalHandle, CallbackMarker, ClassifiedCallbackError, ClassifyCallbackError,
        CustomType, DeclaredCallbackError, DeclaredData, EventSubscription, FfiBuf, FfiClosure,
        FfiFallible, FfiOption, FfiRelease, FfiSpan, FfiSpanMut, FfiStatus, FfiWriteback,
        ForeignCall, Instance, InternedString, InternedStringPool, InternedStringRepr,
        NativeCallbackOwner, RustFutureContinuationCallback, RustFutureHandle, SingleThreadedClass,
        StreamContinuationCallback, StreamPollResult, SubscriptionHandle,
        UnexpectedFfiCallbackError, UnexpectedFfiCallbackPayload, WaitResult, callback_arc,
        callback_box, rustfuture, set_last_error, set_last_error_debug, set_last_error_display,
        set_last_error_len, take_last_error, wire,
    };
    #[cfg(target_arch = "wasm32")]
    pub use boltffi_core::{
        AsyncCallbackCompletion, AsyncCallbackCompletionCode, AsyncCallbackCompletionResult,
        AsyncCallbackRegistry, AsyncCallbackRequestGuard, AsyncCallbackRequestId,
        AsyncCallbackWait, WasmCallbackOwner, rust_future_panic_message, rust_future_poll_sync,
        take_packed_bytes, take_packed_utf8_string, write_option_f64_presence,
    };
    pub use boltffi_core::{callback_error, if_url, if_uuid};
}

#[cfg(test)]
mod interned_string_pool_tests {
    crate::interned_string_pool! {
        InternalBrowserName {
            Chrome = "Chrome",
        }
    }

    #[test]
    fn expands_with_the_facade_crate_self_alias() {
        let value = crate::InternedString::<InternalBrowserName>::from_str("Chrome");
        assert_eq!(value, InternalBrowserName::CHROME);
    }
}
