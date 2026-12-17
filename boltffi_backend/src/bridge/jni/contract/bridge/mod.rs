mod build;

use boltffi_binding::{CallbackId, Native, SymbolId};

use crate::{
    bridge::{
        c::{HeaderInclude, Identifier},
        jni::{JniHeaderStyle, JvmClassPath},
    },
    core::{BridgeCapabilities, BridgeContract, Error, Result, contract::sealed},
};

use super::{
    CallbackCompletionArgument, CallbackCompletionInvoker, CallbackHandleLifecycle,
    CallbackRegistration, ClosureRegistration, DirectStreamBatchMethod, NativeMethod, OptionArray,
    StreamProtocolMethods,
};

/// A complete JNI bridge contract for one generated C source file.
///
/// The value is built from one `CBridgeContract` and is ready for rendering. It
/// is intentionally crate-wide because JNI source generation needs shared
/// tables for callback classes, closure signatures, lifecycle hooks, and stream
/// helpers before individual method bodies can be printed.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct JniBridgeContract {
    capabilities: BridgeCapabilities,
    class: JvmClassPath,
    c_header: HeaderInclude,
    header_style: JniHeaderStyle,
    free_buffer: Identifier,
    buffer_with_len: Identifier,
    callback_error: Identifier,
    callback_handle_lifecycle: Option<CallbackHandleLifecycle>,
    callbacks: Vec<CallbackRegistration>,
    callback_completions: Vec<CallbackCompletionInvoker>,
    closures: Vec<ClosureRegistration>,
    methods: Vec<NativeMethod>,
    streams: Vec<StreamProtocolMethods>,
    options: Vec<OptionArray>,
}

impl JniBridgeContract {
    /// Returns the JVM class that owns generated native methods.
    pub fn class(&self) -> &JvmClassPath {
        &self.class
    }

    /// Returns the C header include path used by the JNI source.
    pub fn c_header(&self) -> &HeaderInclude {
        &self.c_header
    }

    /// Returns how the generated C header is included by the JNI source.
    pub const fn header_style(&self) -> JniHeaderStyle {
        self.header_style
    }

    /// Returns the C support function that releases owned BoltFFI byte buffers.
    pub fn free_buffer(&self) -> &Identifier {
        &self.free_buffer
    }

    pub(crate) fn callback_error(&self) -> &Identifier {
        &self.callback_error
    }

    pub(crate) fn buffer_with_len(&self) -> &Identifier {
        &self.buffer_with_len
    }

    /// Returns callback handle lifecycle methods when Rust-owned callback handles are exposed.
    pub fn callback_handle_lifecycle(&self) -> Option<&CallbackHandleLifecycle> {
        self.callback_handle_lifecycle.as_ref()
    }

    /// Returns generated callback registrations.
    pub fn callbacks(&self) -> &[CallbackRegistration] {
        &self.callbacks
    }

    /// Returns the JNI registration selected for a source callback.
    pub fn source_callback(&self, callback: CallbackId) -> Option<&CallbackRegistration> {
        self.callbacks
            .iter()
            .find(|registration| registration.id() == callback)
    }

    /// Returns async callback completion invokers.
    pub fn callback_completions(&self) -> &[CallbackCompletionInvoker] {
        &self.callback_completions
    }

    /// Returns the shared invoker that completes `completion`.
    pub fn callback_completion(
        &self,
        completion: &CallbackCompletionArgument,
    ) -> Result<&CallbackCompletionInvoker> {
        self.callback_completions
            .iter()
            .find(|invoker| {
                invoker.payload() == completion.payload()
                    && invoker.fallible() == completion.fallible()
            })
            .ok_or(Error::BrokenBridgeContract {
                bridge: "jni",
                invariant: "async callback completion has a shared JNI invoker",
            })
    }

    /// Returns generated closure trampoline registrations.
    pub fn closures(&self) -> &[ClosureRegistration] {
        &self.closures
    }

    /// Every method the generated source exports as a `Java_*` function: the plain functions
    /// first, then each stream's protocol methods. Direct stream batches are listed apart in
    /// [`Self::direct_batches`].
    pub fn native_methods(&self) -> impl Iterator<Item = &NativeMethod> {
        self.methods
            .iter()
            .chain(self.streams.iter().flat_map(StreamProtocolMethods::methods))
    }

    /// Stream batch methods that return all their items in one byte array. They are exported
    /// apart from [`Self::native_methods`] because their body allocates and copies instead of
    /// forwarding to a C function.
    pub fn direct_batches(&self) -> impl Iterator<Item = &DirectStreamBatchMethod> {
        self.streams
            .iter()
            .flat_map(StreamProtocolMethods::direct_batches)
    }

    /// Returns generated native methods.
    pub fn methods(&self) -> &[NativeMethod] {
        &self.methods
    }

    /// Returns the JNI native method selected for a source symbol.
    pub fn source_method(&self, symbol: SymbolId) -> Option<&NativeMethod> {
        self.native_methods()
            .find(|method| method.source_symbol() == symbol)
    }

    /// Returns the direct stream batch method selected for a source symbol.
    pub fn source_direct_batch(&self, symbol: SymbolId) -> Option<&DirectStreamBatchMethod> {
        self.direct_batches()
            .find(|batch| batch.source_symbol() == symbol)
    }

    /// Returns generated stream protocol methods.
    pub fn streams(&self) -> &[StreamProtocolMethods] {
        &self.streams
    }

    /// Returns the optional scalars the source file converts between C and the JVM.
    pub fn options(&self) -> &[OptionArray] {
        &self.options
    }
}

impl BridgeContract for JniBridgeContract {
    type Surface = Native;

    fn capabilities(&self) -> &BridgeCapabilities {
        &self.capabilities
    }
}

impl sealed::BridgeContract for JniBridgeContract {}
