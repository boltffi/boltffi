//! Callback method arguments passed from Rust into the JVM.
//!
//! A Rust callback invocation reaches this bridge as a C vtable call. The slot
//! parameters are ABI-shaped, not Java-shaped: some are single values, some are
//! spans of borrowed bytes, and some are grouped handle protocols. The generated
//! JVM method needs a cleaner list of Java values.
//!
//! This module owns that argument contract. It records the Java-visible shape of
//! each callback argument and keeps the original C pieces close enough for the
//! C callback template to build local arrays, handles, and completion tokens.

mod c_bridge;
mod jvm;
mod jvm_setup;

use crate::bridge::{
    c::{Identifier, TypeFragment},
    jni::{CallbackCParameter, CallbackCompletionPayload, JniType, OptionArray, VectorArray},
};

/// One callback vtable argument forwarded to a JVM callback method.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct CallbackArgument {
    kind: CallbackArgumentKind,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum CallbackArgumentKind {
    Value {
        parameter: CallbackCParameter,
        jni_type: JniType,
    },
    Bytes {
        name: Identifier,
        span: CallbackCParameter,
    },
    DirectVector {
        name: Identifier,
        span: CallbackCParameter,
        array: VectorArray,
    },
    Record {
        array: Identifier,
        parameter: CallbackCParameter,
    },
    Option {
        array: Identifier,
        parameter: CallbackCParameter,
        value: OptionArray,
    },
    CallbackHandle {
        handle: Identifier,
        parameter: CallbackCParameter,
    },
    Closure {
        handle: Identifier,
        closure: CallbackCParameter,
        handle_new: Identifier,
        handle_release: Identifier,
    },
    Completion {
        callback: CallbackCParameter,
        context: CallbackCParameter,
        payload: Option<CallbackCompletionPayload>,
        fallible: Option<TypeFragment>,
    },
}
