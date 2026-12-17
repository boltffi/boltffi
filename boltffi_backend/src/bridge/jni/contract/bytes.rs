use crate::{
    bridge::c::{self, Expression, Identifier},
    core::Result,
};

/// A JVM direct-buffer parameter borrowed as C pointer and length arguments.
///
/// The parameter owns the JVM-facing buffer and length names and the generated
/// pointer local used by the native method body.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct BytesParameter {
    name: Identifier,
    pointer: Identifier,
    length: Identifier,
    slots: ByteSlots,
    writeback: Option<BytesWriteback>,
}

/// How the bytes occupy the C bridge call.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub enum ByteSlots {
    /// One `FfiSpan` holding the pointer and the length.
    Span,
    /// One `FfiSpanMut` over bytes Rust writes in place.
    SpanMut,
    /// One pointer to an `FfiWriteback` that lends the bytes and takes back
    /// the bytes Rust writes.
    Writeback,
}

impl BytesParameter {
    /// Returns the generated JNI direct-buffer parameter name.
    pub fn name(&self) -> &Identifier {
        &self.name
    }

    /// Returns the local pointer variable passed to the C bridge.
    pub fn pointer(&self) -> &Identifier {
        &self.pointer
    }

    /// Returns the generated JNI payload-length parameter.
    pub fn length(&self) -> &Identifier {
        &self.length
    }

    /// Returns the encoded mutation output written by the C bridge.
    pub fn writeback(&self) -> Option<&BytesWriteback> {
        self.writeback.as_ref()
    }

    /// Returns how the bytes occupy the C bridge call.
    pub fn slots(&self) -> ByteSlots {
        self.slots
    }

    /// Creates the byte-array parameter `name` for its encoded C type: an
    /// `FfiSpan`, an `FfiSpanMut` or an `FfiWriteback *`.
    pub fn from_c_encoded(name: &str, ty: &c::Type) -> Result<Self> {
        match ty {
            c::Type::SpanMut => Self::named(name, ByteSlots::SpanMut, None),
            c::Type::MutPointer(_) => {
                Self::named(name, ByteSlots::Writeback, Some(BytesWriteback::of(name)?))
            }
            _ => Self::named(name, ByteSlots::Span, None),
        }
    }

    fn named(name: &str, slots: ByteSlots, writeback: Option<BytesWriteback>) -> Result<Self> {
        Ok(Self {
            pointer: Identifier::parse(format!("__boltffi_{name}_ptr"))?,
            length: Identifier::parse(format!("__boltffi_{name}_len"))?,
            name: Identifier::escape(name)?,
            slots,
            writeback,
        })
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
/// Native `FfiWriteback` that lends the JVM bytes to Rust and receives the
/// encoded mutation result returned to the JVM.
pub struct BytesWriteback {
    local: Identifier,
}

impl BytesWriteback {
    /// Returns the local `FfiWriteback` passed to the C bridge.
    pub fn local(&self) -> &Identifier {
        &self.local
    }

    /// Returns the `FfiBuf_u8` that holds the bytes Rust wrote back.
    pub fn output(&self) -> Expression {
        Expression::member(Expression::identifier(self.local.clone()), "output")
    }

    /// Creates the mutation storage of the `FfiWriteback *` parameter `name`.
    pub fn of(name: &str) -> Result<Self> {
        Ok(Self {
            local: Identifier::parse(format!("__boltffi_{name}_writeback"))?,
        })
    }
}
