//! JNI bridge.
//!
//! Turns the C bridge contract into the glue a JVM host loads: one C source
//! whose `Java_*` functions convert JVM values into the C bridge's parameters
//! and back, plus the trampolines that let Rust call callback and closure
//! objects living on the JVM. The contract stays typed Rust data, so the Kotlin
//! and Java renderers declare their native methods from it instead of parsing
//! the generated C.

mod bridge;
mod contract;
mod name;
mod template;

pub use bridge::{JniBridge, JniHeaderStyle};
pub use contract::{
    ByteSlots, BytesParameter, BytesWriteback, CallbackClosureHandle, CallbackCompletionArgument,
    CallbackCompletionInvoker, CallbackCompletionPayload, CallbackCompletionPayloadValue,
    CallbackHandleClosureReturn, CallbackHandleCompletion, CallbackHandleLifecycle,
    CallbackHandleMethod, CallbackMethod, CallbackParameter, CallbackRegistration, CallbackReturn,
    ClosureParameter, ClosureRegistration, ContinuationParameter, DirectStreamBatchMethod,
    DirectVectorParameter, DirectVectorStackCopy, FallibleReturn, JniBridgeContract, JniType,
    JvmMethodReturn, NativeMethod, NativeParameter, NativeParameterKind, NativeReturn, OptionArray,
    OptionParameter, RecordParameter, RecordValue, ScalarParameter, ScalarReturn, VectorArray,
};
pub use name::{JniSymbolName, JvmClassPath, JvmNameSegment};

/// The bridge name JNI contract errors report.
pub const JNI_BRIDGE: &str = "jni";
