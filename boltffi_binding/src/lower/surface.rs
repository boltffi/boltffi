//! Per-surface lowering decisions.
//!
//! The IR's [`Surface`] trait defines what each target's
//! divergent shapes *are* — `BufferShape`, `HandleCarrier`,
//! `AsyncProtocol`, `CallbackProtocol`. It does not say which value to
//! pick at a given call site. The lowering pass needs that pick: a
//! string parameter on Wasm32 must cross as `Slice`, a record returned
//! by value on Wasm32 must cross as `Packed`, and so on.
//!
//! [`SurfaceLower`] adds those decisions to a [`Surface`] without
//! touching the IR. It is sealed: only [`Native`] and [`Wasm32`] can
//! implement it. The public lowering function carries the
//! `S: SurfaceLower` bound so external callers cannot supply a surface
//! the lowering pass has not been taught about.
//!
//! [`Surface`]: crate::Surface
//! [`Native`]: crate::Native
//! [`Wasm32`]: crate::Wasm32

use boltffi_ast::FnSig;

use crate::{IntegerRepr, Native, Primitive, Receive, Surface, Wasm32, native, wasm32};

use super::async_protocol::AsyncProtocolBuilder;
use super::callbacks::CallbackProtocolBuilder;
use super::symbol::SymbolAllocator;
use super::{LowerError, wasm_closure};

mod sealed {
    /// Seals [`super::SurfaceLower`].
    ///
    /// Only the two surfaces shipped with this crate implement it; an
    /// external crate cannot teach the lowering pass to handle a new
    /// surface without changes here.
    pub trait Sealed {}

    impl Sealed for crate::Native {}
    impl Sealed for crate::Wasm32 {}
}

/// A [`Surface`] paired with the lowering-pass decisions that pick its
/// concrete shape values.
///
/// Each method names a fixed call-site role and returns the shape the
/// pass must use there. The choices follow the boltffi convention
/// shared with the foreign-side bindings.
///
/// A private supertrait carries the surface-specific constructor for
/// `Self::CallbackProtocol` so the constructor never appears in this
/// trait's public method set.
#[allow(private_bounds)]
pub trait SurfaceLower:
    Surface + sealed::Sealed + CallbackProtocolBuilder + AsyncProtocolBuilder
{
    /// Buffer shape used for an encoded parameter crossing.
    ///
    /// Encoded params (strings, vecs, encoded records, ...) cross as
    /// pointer-plus-count on every supported surface today.
    #[doc(hidden)]
    fn encoded_param_shape() -> Self::BufferShape;

    /// Buffer shape used for an encoded parameter or receiver a surface
    /// call hands to Rust.
    ///
    /// Native receives a value or a shared borrow as one `FfiSpan`, and a
    /// mutable borrow as one `FfiWriteback` Rust reads and replaces, so each
    /// takes one slot like every other value Rust receives.
    #[doc(hidden)]
    fn received_encoded_shape(receive: Receive) -> Self::BufferShape;

    #[doc(hidden)]
    fn received_span_shape(receive: Receive) -> Self::BufferShape;

    #[doc(hidden)]
    fn encoded_return_shape() -> Self::BufferShape;

    #[doc(hidden)]
    fn scalar_option(primitive: Primitive) -> Option<Primitive>;

    /// Primitive a C-style enum's discriminant crosses as when it rides the
    /// scalar-option slot, or `None` to keep the enum wire-encoded.
    #[doc(hidden)]
    fn scalar_option_enum(_repr: IntegerRepr) -> Option<Primitive> {
        None
    }

    #[doc(hidden)]
    fn root_string_codec() -> crate::CodecNode;

    /// Codec for a byte buffer returned from an exported callable.
    ///
    /// Surfaces that carry the buffer length alongside the pointer can take the
    /// bytes unframed and skip the shift that making room for a length prefix
    /// costs.
    fn root_bytes_return_codec() -> crate::CodecNode {
        crate::CodecNode::Bytes
    }

    /// Whether a `&mut [u8]` parameter crosses as a direct vector.
    ///
    /// Native surfaces keep it on byte-buffer transport, where the wrapper
    /// hands the callee a raw `*mut u8` and the host reads its own buffer back
    /// afterwards — nothing to copy, nothing to decode. Wasm32 has no such
    /// path: its byte-buffer decode builds a `Vec` the wrapper owns, so
    /// everything the callee wrote would be dropped with it. Direct-vector
    /// transport carries the pointer unframed and copies back, which is the
    /// shape that works there.
    fn writable_byte_slice_is_direct_vector() -> bool {
        false
    }

    /// Handle carrier used for a class instance crossing.
    ///
    /// Native classes cross as a 64-bit token
    /// ([`native::HandleCarrier::U64`]). Wasm32 classes cross as a
    /// 32-bit token ([`wasm32::HandleCarrier::U32`]).
    #[doc(hidden)]
    fn class_handle_carrier() -> Self::HandleCarrier;

    /// Handle carrier used for a named callback trait crossing.
    ///
    /// Native callbacks cross through the runtime's
    /// [`native::HandleCarrier::CallbackHandle`] struct so the inner
    /// vtable pointer travels with the handle. Wasm32 callbacks cross
    /// as a 32-bit handle whose vtable dispatch happens through wasm
    /// imports resolved at link time.
    #[doc(hidden)]
    fn callback_handle_carrier() -> Self::HandleCarrier;

    /// Handle carrier used for a stream subscription crossing.
    #[doc(hidden)]
    fn stream_handle_carrier() -> Self::HandleCarrier;

    /// Wire shape used when a foreign-provided closure enters Rust.
    #[doc(hidden)]
    fn incoming_closure_registration(
        closure: &FnSig,
    ) -> Result<Self::IncomingClosureRegistration, LowerError>;

    /// Wire shape used when a Rust-provided closure leaves Rust.
    #[doc(hidden)]
    fn outgoing_closure_registration(
        allocator: &mut SymbolAllocator,
    ) -> Result<Self::OutgoingClosureRegistration, LowerError>;
}

impl SurfaceLower for Native {
    fn encoded_param_shape() -> Self::BufferShape {
        native::BufferShape::Span
    }

    fn received_encoded_shape(receive: Receive) -> Self::BufferShape {
        match receive {
            Receive::ByMutRef => native::BufferShape::Writeback,
            _ => native::BufferShape::Span,
        }
    }

    fn received_span_shape(receive: Receive) -> Self::BufferShape {
        match receive {
            Receive::ByMutRef => native::BufferShape::SpanMut,
            _ => native::BufferShape::Span,
        }
    }

    fn encoded_return_shape() -> Self::BufferShape {
        native::BufferShape::Buffer
    }

    fn scalar_option(primitive: Primitive) -> Option<Primitive> {
        Some(primitive)
    }

    fn root_string_codec() -> crate::CodecNode {
        crate::CodecNode::String
    }

    fn class_handle_carrier() -> Self::HandleCarrier {
        native::HandleCarrier::U64
    }

    fn callback_handle_carrier() -> Self::HandleCarrier {
        native::HandleCarrier::CallbackHandle
    }

    fn stream_handle_carrier() -> Self::HandleCarrier {
        native::HandleCarrier::U64
    }

    fn incoming_closure_registration(
        _closure: &FnSig,
    ) -> Result<Self::IncomingClosureRegistration, LowerError> {
        Ok(native::ClosureRegistration::InvokeContextRelease)
    }

    fn outgoing_closure_registration(
        _allocator: &mut SymbolAllocator,
    ) -> Result<Self::OutgoingClosureRegistration, LowerError> {
        Ok(native::ClosureRegistration::InvokeContextRelease)
    }
}

impl SurfaceLower for Wasm32 {
    fn encoded_param_shape() -> Self::BufferShape {
        wasm32::BufferShape::Span
    }

    fn received_encoded_shape(receive: Receive) -> Self::BufferShape {
        match receive {
            Receive::ByMutRef => wasm32::BufferShape::Writeback,
            _ => wasm32::BufferShape::Span,
        }
    }

    fn received_span_shape(receive: Receive) -> Self::BufferShape {
        match receive {
            Receive::ByMutRef => wasm32::BufferShape::SpanMut,
            _ => wasm32::BufferShape::Span,
        }
    }

    fn encoded_return_shape() -> Self::BufferShape {
        wasm32::BufferShape::Buffer
    }

    fn scalar_option(primitive: Primitive) -> Option<Primitive> {
        matches!(
            primitive,
            Primitive::Bool
                | Primitive::I8
                | Primitive::U8
                | Primitive::I16
                | Primitive::U16
                | Primitive::I32
                | Primitive::U32
                | Primitive::ISize
                | Primitive::USize
                | Primitive::F64
        )
        .then_some(primitive)
    }

    fn scalar_option_enum(repr: IntegerRepr) -> Option<Primitive> {
        // i64/u64 discriminants would round-trip through f64 lossily, and
        match repr {
            IntegerRepr::I8 => Some(Primitive::I8),
            IntegerRepr::U8 => Some(Primitive::U8),
            IntegerRepr::I16 => Some(Primitive::I16),
            IntegerRepr::U16 => Some(Primitive::U16),
            IntegerRepr::I32 => Some(Primitive::I32),
            IntegerRepr::U32 => Some(Primitive::U32),
            _ => None,
        }
    }

    fn root_string_codec() -> crate::CodecNode {
        crate::CodecNode::Utf8String
    }

    fn root_bytes_return_codec() -> crate::CodecNode {
        crate::CodecNode::RawBytes
    }

    fn writable_byte_slice_is_direct_vector() -> bool {
        true
    }

    fn class_handle_carrier() -> Self::HandleCarrier {
        wasm32::HandleCarrier::U32
    }

    fn callback_handle_carrier() -> Self::HandleCarrier {
        wasm32::HandleCarrier::U32
    }

    fn stream_handle_carrier() -> Self::HandleCarrier {
        wasm32::HandleCarrier::U32
    }

    fn incoming_closure_registration(
        closure: &FnSig,
    ) -> Result<Self::IncomingClosureRegistration, LowerError> {
        wasm_closure::incoming_registration(closure)
    }

    fn outgoing_closure_registration(
        allocator: &mut SymbolAllocator,
    ) -> Result<Self::OutgoingClosureRegistration, LowerError> {
        wasm_closure::outgoing_registration(allocator)
    }
}
