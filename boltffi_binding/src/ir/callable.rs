use boltffi_ast::FnTraitKind;

use crate::{
    AsyncProtocolIntrospect, BindingError, BindingErrorKind, BufferShapeRules, CanonicalName,
    ClassId, ClosureRegistrationIntrospect, ClosureSignature, CodecPlan, CustomTypeId,
    DirectValueType, DirectVectorElementType, ElementMeta, EnumId, HandlePresence, HandleTarget,
    NativeSymbol, Primitive, ReadPlan, Surface, TypeRef, WritePlan,
};

/// Which side of the boundary runs a callable's body.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Body {
    /// Rust runs the body; parameters cross into Rust and the result crosses out.
    Rust,
    /// The foreign side runs the body; parameters cross out of Rust and the result crosses in.
    Foreign,
}

/// How one value crosses the boundary.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum Crossing<S: Surface> {
    /// Copied bit for bit in the value's native layout, with no buffer or conversion.
    Direct(DirectValueType),
    /// Written into a wire buffer by the sending side and decoded by the receiving side.
    Encoded(Encoded<S>),
    /// Passed as an opaque handle that keeps the object on its home side.
    Handle {
        /// The declaration that owns the object the handle names.
        target: HandleTarget,
        /// The integer or pointer type the handle travels as on this surface.
        carrier: S::HandleCarrier,
        /// Whether the handle may be absent, written as a null carrier.
        presence: HandlePresence,
    },
    /// An optional primitive passed in a fixed-size slot with a presence tag instead of a buffer.
    ScalarOption {
        /// The primitive the slot holds when the value is present.
        primitive: Primitive,
        /// The C-style enum whose discriminant the primitive carries, when the value is an enum.
        enumeration: Option<EnumId>,
    },
    /// A vector whose elements are copied in their native layout, without per-element encoding.
    DirectVec {
        /// The element every slot of the vector holds.
        element: DirectVectorElementType,
        /// Whether the elements are lent, lent for writing, or handed over as an owned buffer.
        shape: S::BufferShape,
    },
    /// A closure, called across the boundary through its own invoke signature.
    Closure(Box<Closure<S>>),
    /// A custom type converted to its representation before crossing and back after.
    Custom {
        /// The custom type declaration that owns the conversion.
        id: CustomTypeId,
        /// How the converted representation crosses.
        representation: Box<Crossing<S>>,
    },
}

impl<S: Surface> Crossing<S> {
    /// The crossing that actually moves the bits: a custom type's representation, followed until it is not custom.
    pub fn resolved(&self) -> &Self {
        match self {
            Self::Custom { representation, .. } => representation.resolved(),
            crossing => crossing,
        }
    }

    /// The source-level type this crossing carries; `None` for closures and stream handles, which have no value type.
    pub fn value_type(&self) -> Option<TypeRef> {
        match self {
            Self::Direct(ty) => Some(match ty {
                DirectValueType::Primitive(primitive) => TypeRef::Primitive(*primitive),
                DirectValueType::Record(id) => TypeRef::Record(*id),
                DirectValueType::Enum(id) => TypeRef::Enum(*id),
            }),
            Self::Encoded(encoded) => Some(encoded.ty.clone()),
            Self::Handle {
                target, presence, ..
            } => {
                let ty = match target {
                    HandleTarget::Class(id) => TypeRef::Class(*id),
                    HandleTarget::Callback(id) => TypeRef::Callback(*id),
                    HandleTarget::Stream(_) => return None,
                };
                Some(match presence {
                    HandlePresence::Required => ty,
                    HandlePresence::Nullable => TypeRef::Optional(Box::new(ty)),
                })
            }
            Self::ScalarOption { primitive, .. } => {
                Some(TypeRef::Optional(Box::new(TypeRef::Primitive(*primitive))))
            }
            Self::DirectVec { element, .. } => Some(TypeRef::Sequence(Box::new(match element {
                DirectVectorElementType::Primitive(primitive) => {
                    TypeRef::Primitive(primitive.primitive())
                }
                DirectVectorElementType::Record(id) => TypeRef::Record(*id),
            }))),
            Self::Closure(_) => None,
            Self::Custom { id, .. } => Some(TypeRef::Custom(*id)),
        }
    }

    /// The class whose handle this crossing passes, if it passes one.
    pub fn class_handle(&self) -> Option<ClassId> {
        match self {
            Self::Handle {
                target: HandleTarget::Class(class),
                ..
            } => Some(*class),
            _ => None,
        }
    }

    /// The closure this crossing passes, if it passes one.
    pub fn as_closure(&self) -> Option<&Closure<S>> {
        match self {
            Self::Closure(closure) => Some(closure),
            _ => None,
        }
    }

    fn buffer_shape(&self) -> Option<S::BufferShape> {
        match self {
            Self::Encoded(encoded) => Some(encoded.shape),
            Self::DirectVec { shape, .. } => Some(*shape),
            Self::Custom { representation, .. } => representation.buffer_shape(),
            _ => None,
        }
    }

    fn native_symbols(&self) -> Box<dyn Iterator<Item = &NativeSymbol> + '_> {
        match self {
            Self::Closure(closure) => closure.native_symbols(),
            Self::Custom { representation, .. } => representation.native_symbols(),
            _ => Box::new(std::iter::empty()),
        }
    }
}

/// A value that crosses as a wire buffer, with the codec both sides use and the buffer's ownership.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Encoded<S: Surface> {
    ty: TypeRef,
    codec: CodecPlan,
    shape: S::BufferShape,
}

impl<S: Surface> Encoded<S> {
    pub(crate) fn new(ty: TypeRef, codec: CodecPlan, shape: S::BufferShape) -> Self {
        Self { ty, codec, shape }
    }

    /// The source-level type the buffer holds.
    pub fn ty(&self) -> &TypeRef {
        &self.ty
    }

    /// The codec tree with both of its traversals: decoding and encoding.
    pub fn codec(&self) -> &CodecPlan {
        &self.codec
    }

    /// The traversal the receiving side runs to decode the buffer.
    pub fn read(&self) -> &ReadPlan {
        self.codec.read()
    }

    /// The traversal the sending side runs to encode the value, rooted at the value it starts from.
    pub fn write(&self) -> &WritePlan {
        self.codec.write()
    }

    /// Whether the buffer is lent, lent for write-back, or handed over owned.
    pub fn shape(&self) -> S::BufferShape {
        self.shape
    }
}

/// One parameter of a callable: its name, how the body takes it, and how it crosses.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Param<S: Surface> {
    name: CanonicalName,
    meta: ElementMeta,
    receive: Receive,
    crossing: Crossing<S>,
}

impl<S: Surface> Param<S> {
    pub(crate) fn new(
        name: CanonicalName,
        meta: ElementMeta,
        receive: Receive,
        crossing: Crossing<S>,
    ) -> Self {
        Self {
            name,
            meta,
            receive,
            crossing,
        }
    }

    /// The name as written in the Rust signature.
    pub fn name(&self) -> &CanonicalName {
        &self.name
    }

    /// Docs, default value and deprecation carried over from the source.
    pub fn meta(&self) -> &ElementMeta {
        &self.meta
    }

    /// Whether the Rust signature takes the value owned, borrowed, or mutably borrowed.
    pub fn receive(&self) -> Receive {
        self.receive
    }

    /// How the value crosses the boundary.
    pub fn crossing(&self) -> &Crossing<S> {
        &self.crossing
    }
}

/// Everything a backend needs to call, or be called through, one callable: which side runs the body, the receiver, parameters, result, error and async protocol.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Signature<S: Surface> {
    body: Body,
    receiver: Option<Receive>,
    params: Vec<Param<S>>,
    returns: Option<Crossing<S>>,
    error: Option<Encoded<S>>,
    execution: Option<S::AsyncProtocol>,
}

impl<S: Surface> Signature<S> {
    pub(crate) fn new(
        body: Body,
        receiver: Option<Receive>,
        params: Vec<Param<S>>,
        returns: Option<Crossing<S>>,
        error: Option<Encoded<S>>,
        execution: Option<S::AsyncProtocol>,
    ) -> Result<Self, BindingError> {
        let signature = Self {
            body,
            receiver,
            params,
            returns,
            error,
            execution,
        };
        signature.validate()?;
        Ok(signature)
    }

    /// Rejects a borrowed buffer in return position and an owned return buffer in parameter position.
    pub fn validate(&self) -> Result<(), BindingError> {
        if self
            .params
            .iter()
            .filter_map(|param| param.crossing.buffer_shape())
            .any(|shape| !shape.is_valid_in_param())
        {
            return Err(BindingError::new(
                BindingErrorKind::ReturnBufferInParamPosition,
            ));
        }
        if self
            .returns
            .iter()
            .filter_map(Crossing::buffer_shape)
            .chain(self.error.iter().map(Encoded::shape))
            .any(|shape| !shape.is_valid_in_return())
        {
            return Err(BindingError::new(
                BindingErrorKind::BorrowedBufferInReturnPosition,
            ));
        }
        Ok(())
    }

    /// Which side runs the body, and so which way parameters and results flow.
    pub const fn body(&self) -> Body {
        self.body
    }

    /// How a method takes `self`; `None` for functions and initializers.
    pub const fn receiver(&self) -> Option<Receive> {
        self.receiver
    }

    /// The parameters in declaration order, receiver excluded.
    pub fn params(&self) -> &[Param<S>] {
        &self.params
    }

    /// How the result crosses; `None` when the callable returns nothing.
    pub fn returns(&self) -> Option<&Crossing<S>> {
        self.returns.as_ref()
    }

    /// How an error crosses; `None` when the callable cannot fail.
    pub fn error(&self) -> Option<&Encoded<S>> {
        self.error.as_ref()
    }

    /// The async protocol; `None` when the callable completes synchronously.
    pub fn execution(&self) -> Option<&S::AsyncProtocol> {
        self.execution.as_ref()
    }

    /// Returns whether the callable completes through its async protocol instead of returning directly.
    pub fn is_async(&self) -> bool {
        self.execution.is_some()
    }

    /// The native symbols the signature's closures and async protocol add beyond the callable's own symbol.
    pub fn native_symbols(&self) -> Box<dyn Iterator<Item = &NativeSymbol> + '_> {
        Box::new(
            self.params
                .iter()
                .flat_map(|param| param.crossing.native_symbols())
                .chain(self.returns.iter().flat_map(Crossing::native_symbols))
                .chain(
                    self.execution
                        .iter()
                        .flat_map(AsyncProtocolIntrospect::native_symbols),
                ),
        )
    }
}

/// A closure crossing the boundary: how it is written, registered, and invoked.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Closure<S: Surface> {
    form: ClosureForm,
    signature: ClosureSignature,
    presence: HandlePresence,
    registration: ClosureRegistration<S>,
    invoke: Signature<S>,
}

impl<S: Surface> Closure<S> {
    pub(crate) fn new(
        form: ClosureForm,
        signature: ClosureSignature,
        presence: HandlePresence,
        registration: ClosureRegistration<S>,
        invoke: Signature<S>,
    ) -> Self {
        Self {
            form,
            signature,
            presence,
            registration,
            invoke,
        }
    }

    /// Whether the closure was written as an `fn` pointer or an `Fn`, `FnMut` or `FnOnce` closure.
    pub fn form(&self) -> ClosureForm {
        self.form
    }

    /// The name shared by every closure with the same parameter and return types.
    pub fn signature(&self) -> &ClosureSignature {
        &self.signature
    }

    /// Whether the closure may be absent, as in `Option<impl Fn(..)>`.
    pub fn presence(&self) -> HandlePresence {
        self.presence
    }

    /// The entry points the calling side uses to invoke and release the closure.
    pub fn registration(&self) -> &ClosureRegistration<S> {
        &self.registration
    }

    /// The closure's own signature, whose body runs on the side that owns the closure.
    pub fn invoke(&self) -> &Signature<S> {
        &self.invoke
    }

    fn native_symbols(&self) -> Box<dyn Iterator<Item = &NativeSymbol> + '_> {
        Box::new(
            self.registration
                .native_symbols()
                .chain(self.invoke.native_symbols()),
        )
    }
}

/// The entry points that let one side call and release a closure owned by the other.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum ClosureRegistration<S: Surface> {
    /// A closure owned by the foreign side that Rust calls into.
    Incoming(S::IncomingClosureRegistration),
    /// A closure owned by Rust that the foreign side calls into.
    Outgoing(S::OutgoingClosureRegistration),
}

impl<S: Surface> ClosureRegistration<S> {
    fn native_symbols(&self) -> Box<dyn Iterator<Item = &NativeSymbol> + '_> {
        match self {
            Self::Incoming(registration) => registration.native_symbols(),
            Self::Outgoing(registration) => registration.native_symbols(),
        }
    }
}

/// How a closure parameter or return was written in the Rust signature.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ClosureForm {
    /// A plain `fn` pointer, which captures nothing.
    FunctionPointer,
    /// An `impl Fn` or `Box<dyn Fn>`, callable any number of times through a shared borrow.
    Fn,
    /// An `impl FnMut` or `Box<dyn FnMut>`, callable any number of times through an exclusive borrow.
    FnMut,
    /// An `impl FnOnce` or `Box<dyn FnOnce>`, callable once.
    FnOnce,
}

impl From<FnTraitKind> for ClosureForm {
    fn from(trait_kind: FnTraitKind) -> Self {
        match trait_kind {
            FnTraitKind::Fn => Self::Fn,
            FnTraitKind::FnMut => Self::FnMut,
            FnTraitKind::FnOnce => Self::FnOnce,
        }
    }
}

/// How a Rust signature takes a value.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Receive {
    /// Owned: the body takes the value and the caller gives it up.
    ByValue,
    /// Borrowed for the call: the body reads the value and the caller keeps it.
    ByRef,
    /// Mutably borrowed for the call: changes the body makes are visible to the caller afterwards.
    ByMutRef,
}
