use std::{error::Error, fmt};

use crate::BindingError;

/// An error returned while lowering source into a binding contract.
///
/// Lowering fails before a [`Bindings`](crate::Bindings) value exists.
/// Failures here describe source shapes the lowering pass cannot represent
/// yet, unresolved declaration references, or invalid binding values
/// rejected during final validation.
#[derive(Debug)]
pub struct LowerError {
    kind: LowerErrorKind,
    location: Box<SourceLocation>,
}

impl LowerError {
    pub(crate) fn new(kind: LowerErrorKind) -> Self {
        Self {
            kind,
            location: Box::default(),
        }
    }

    pub(crate) fn in_declaration(mut self, id: impl fmt::Display) -> Self {
        self.location.declaration = Some(id.to_string());
        self
    }

    pub(crate) fn in_member(mut self, name: impl fmt::Display) -> Self {
        self.location.member = Some(name.to_string());
        self
    }

    pub(crate) fn at(mut self, position: SourcePosition) -> Self {
        self.location.position = Some(position);
        self
    }

    pub(crate) fn unsupported_declaration(family: DeclarationFamily) -> Self {
        Self::new(LowerErrorKind::UnsupportedDeclaration(family))
    }

    pub(crate) fn unsupported_type(unsupported: UnsupportedType) -> Self {
        Self::new(LowerErrorKind::UnsupportedType(unsupported))
    }

    pub(crate) fn duplicate_source_id(family: DeclarationFamily, id: impl fmt::Display) -> Self {
        Self::new(LowerErrorKind::DuplicateSourceId {
            family,
            id: id.to_string(),
        })
    }

    pub(crate) fn foreign_name_collision(
        name: impl fmt::Display,
        first: impl fmt::Display,
        second: impl fmt::Display,
    ) -> Self {
        Self::new(LowerErrorKind::ForeignNameCollision {
            name: name.to_string(),
            first: first.to_string(),
            second: second.to_string(),
        })
    }

    pub(crate) fn unknown_record(id: impl fmt::Display) -> Self {
        Self::new(LowerErrorKind::UnknownRecord(id.to_string()))
    }

    pub(crate) fn unknown_enum(id: impl fmt::Display) -> Self {
        Self::new(LowerErrorKind::UnknownEnum(id.to_string()))
    }

    pub(crate) fn unknown_class(id: impl fmt::Display) -> Self {
        Self::new(LowerErrorKind::UnknownClass(id.to_string()))
    }

    pub(crate) fn unknown_callback(id: impl fmt::Display) -> Self {
        Self::new(LowerErrorKind::UnknownCallback(id.to_string()))
    }

    pub(crate) fn unknown_custom(id: impl fmt::Display) -> Self {
        Self::new(LowerErrorKind::UnknownCustom(id.to_string()))
    }

    pub(crate) fn unknown_constant(id: impl fmt::Display) -> Self {
        Self::new(LowerErrorKind::UnknownConstant(id.to_string()))
    }

    pub(crate) fn invalid_constant_value(id: impl fmt::Display) -> Self {
        Self::new(LowerErrorKind::InvalidConstantValue(id.to_string()))
    }

    pub(crate) fn mismatched_default(expected: String) -> Self {
        Self::new(LowerErrorKind::MismatchedDefault(expected))
    }

    pub(crate) fn unknown_stream(id: impl fmt::Display) -> Self {
        Self::new(LowerErrorKind::UnknownStream(id.to_string()))
    }

    pub(crate) fn unknown_function(id: impl fmt::Display) -> Self {
        Self::new(LowerErrorKind::UnknownFunction(id.to_string()))
    }

    pub(crate) fn invalid_alignment(bytes: u64) -> Self {
        Self::new(LowerErrorKind::InvalidAlignment(bytes))
    }

    pub(crate) fn discriminant_overflow() -> Self {
        Self::new(LowerErrorKind::DiscriminantOverflow)
    }

    pub(crate) fn variant_tag_overflow() -> Self {
        Self::new(LowerErrorKind::VariantTagOverflow)
    }

    pub(crate) fn field_position_overflow() -> Self {
        Self::new(LowerErrorKind::FieldPositionOverflow)
    }

    pub(crate) fn invalid_transparent_variant(
        enumeration: impl fmt::Display,
        variant: impl fmt::Display,
        reason: &'static str,
    ) -> Self {
        Self::new(LowerErrorKind::InvalidTransparentVariant {
            enumeration: enumeration.to_string(),
            variant: variant.to_string(),
            reason,
        })
    }

    /// Returns the reason lowering failed.
    pub fn kind(&self) -> &LowerErrorKind {
        &self.kind
    }

    /// Returns where in the source lowering failed.
    pub fn location(&self) -> &SourceLocation {
        &self.location
    }
}

/// Where in the source a declaration failed to lower, as far as the pass knew it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub struct SourceLocation {
    declaration: Option<String>,
    member: Option<String>,
    position: Option<SourcePosition>,
}

impl SourceLocation {
    /// Names the declaration by its source id, replacing any earlier one.
    pub fn in_declaration(mut self, id: impl fmt::Display) -> Self {
        self.declaration = Some(id.to_string());
        self
    }

    /// Names the method or variant by its source spelling, replacing any earlier one.
    pub fn in_member(mut self, name: impl fmt::Display) -> Self {
        self.member = Some(name.to_string());
        self
    }

    /// Records the position inside the member or declaration, replacing any earlier one.
    pub fn at(mut self, position: SourcePosition) -> Self {
        self.position = Some(position);
        self
    }

    /// Returns the source id of the declaration that failed.
    pub fn declaration(&self) -> Option<&str> {
        self.declaration.as_deref()
    }

    /// Returns the method or variant that failed.
    pub fn member(&self) -> Option<&str> {
        self.member.as_deref()
    }

    /// Returns the position that failed.
    pub fn position(&self) -> Option<SourcePosition> {
        self.position
    }
}

/// A position inside a declaration or member.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub enum SourcePosition {
    /// The method's receiver.
    Receiver,
    /// A parameter, counted after the receiver.
    Parameter(usize),
    /// The return type.
    Return,
    /// A record or variant field, counted in source order.
    Field(usize),
}

impl fmt::Display for LowerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            LowerErrorKind::UnsupportedDeclaration(family) => {
                write!(formatter, "{} lowering is not implemented", family)
            }
            LowerErrorKind::UnsupportedType(
                UnsupportedType::MutableClassReceiverRequiresUnsafeSingleThreaded,
            ) => formatter.write_str(
                "a `&mut self` method needs `#[export(single_threaded)]` on its class's struct or \
                 enum, since a thread-safe class can be borrowed from many threads at once",
            ),
            LowerErrorKind::UnsupportedType(
                UnsupportedType::MutableClassParameterRequiresUnsafeSingleThreaded,
            ) => formatter.write_str(
                "a `&mut` class parameter needs `#[export(single_threaded)]` on the class's struct \
                 or enum, since a thread-safe class can be borrowed from many threads at once",
            ),
            LowerErrorKind::UnsupportedType(UnsupportedType::InvalidCallbackReceiver) => formatter
                .write_str(
                    "a callback trait method must take `&self`, the only receiver a foreign \
                     implementation can be called through",
                ),
            LowerErrorKind::UnsupportedType(UnsupportedType::BorrowedCallbackParameter) => {
                formatter.write_str(
                    "a callback parameter must be passed by value: take `impl Trait`, `Box<dyn \
                     Trait>`, or `Arc<dyn Trait>` instead of a reference",
                )
            }
            LowerErrorKind::UnsupportedType(UnsupportedType::SelfInCallbackTrait) => formatter
                .write_str(
                    "`Self` can't appear in a callback trait method, since a foreign \
                     implementation has no Rust type to stand in for it; use a concrete type",
                ),
            LowerErrorKind::UnsupportedType(UnsupportedType::OwnedClassReceiver) => formatter
                .write_str(
                    "a class method must take `&self`, `&mut self`, or no receiver; taking `self` \
                     would consume a handle the foreign side still holds",
                ),
            LowerErrorKind::UnsupportedType(UnsupportedType::OpaqueRustContainer) => formatter
                .write_str(
                    "`Box` and `Arc` cross only around a trait object, such as `Box<dyn Trait>`; \
                     in a parameter or return, pass the inner type itself, for example `Self` \
                     instead of `Arc<Self>`",
                ),
            LowerErrorKind::UnsupportedType(UnsupportedType::RecursiveBox) => formatter.write_str(
                "a record or enum can't contain itself through `Box` or `Arc`; hold the \
                 nested values in a `Vec` instead",
            ),
            LowerErrorKind::UnsupportedType(UnsupportedType::ClosureInValuePosition) => formatter
                .write_str(
                    "a closure crosses only on its own, as an `impl Fn` or `Box<dyn Fn>` \
                     parameter or return value, not behind a reference or `Arc`, in a field, or \
                     inside a `Vec`, tuple, or map",
                ),
            LowerErrorKind::UnsupportedType(UnsupportedType::DefaultValue) => formatter.write_str(
                "a default must be a `true` or `false`, number, or string literal, `None` for \
                 an `Option`, or a variant of its enum type",
            ),
            LowerErrorKind::UnsupportedType(unsupported) => {
                write!(
                    formatter,
                    "{} cannot be represented in binding IR yet",
                    unsupported
                )
            }
            LowerErrorKind::InvalidFunctionForm => {
                formatter.write_str("function declaration has non-function callable form")
            }
            LowerErrorKind::DuplicateSourceId { family, id } => {
                write!(formatter, "duplicate {} source id `{id}`", family)
            }
            LowerErrorKind::ForeignNameCollision {
                name,
                first,
                second,
            } => write!(
                formatter,
                "`{first}` and `{second}` both bind as `{name}`; rename one of them"
            ),
            LowerErrorKind::UnknownRecord(record) => {
                write!(formatter, "unknown record id `{record}`")
            }
            LowerErrorKind::UnknownEnum(enumeration) => {
                write!(formatter, "unknown enum id `{enumeration}`")
            }
            LowerErrorKind::UnknownClass(class) => {
                write!(formatter, "unknown class id `{class}`")
            }
            LowerErrorKind::UnknownCallback(callback) => {
                write!(formatter, "unknown callback id `{callback}`")
            }
            LowerErrorKind::UnknownCustom(custom) => {
                write!(formatter, "unknown custom type id `{custom}`")
            }
            LowerErrorKind::UnknownConstant(constant) => {
                write!(formatter, "unknown constant id `{constant}`")
            }
            LowerErrorKind::InvalidConstantValue(constant) => {
                write!(
                    formatter,
                    "constant `{constant}` value does not match its declared type"
                )
            }
            LowerErrorKind::MismatchedDefault(expected) => write!(
                formatter,
                "this default doesn't fit its type, which takes {expected}"
            ),
            LowerErrorKind::UnknownStream(stream) => {
                write!(formatter, "unknown stream id `{stream}`")
            }
            LowerErrorKind::UnknownFunction(function) => {
                write!(formatter, "unknown function id `{function}`")
            }
            LowerErrorKind::InvalidAlignment(alignment) => {
                write!(formatter, "invalid record alignment {alignment}")
            }
            LowerErrorKind::DiscriminantOverflow => {
                formatter.write_str("enum discriminant overflow")
            }
            LowerErrorKind::VariantTagOverflow => formatter.write_str("enum variant tag overflow"),
            LowerErrorKind::FieldPositionOverflow => formatter.write_str("field position overflow"),
            LowerErrorKind::InvalidTransparentVariant {
                enumeration,
                variant,
                reason,
            } => {
                write!(
                    formatter,
                    "transparent variant `{enumeration}::{variant}` {reason}"
                )
            }
            LowerErrorKind::InvalidBindings(error) => error.fmt(formatter),
        }
    }
}

impl Error for LowerError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match &self.kind {
            LowerErrorKind::InvalidBindings(error) => Some(error),
            _ => None,
        }
    }
}

/// The reason source lowering failed.
///
/// Variants are precise enough for diagnostics to point at the unsupported
/// declaration family, unresolved reference, or invalid value that stopped
/// construction.
#[derive(Debug)]
#[non_exhaustive]
pub enum LowerErrorKind {
    /// A top-level declaration family is not lowered by this slice yet.
    UnsupportedDeclaration(DeclarationFamily),
    /// A source type has no binding-IR representation yet.
    UnsupportedType(UnsupportedType),
    /// A function declaration carried a non-function source placement.
    InvalidFunctionForm,
    /// Two declarations in the same family share one source id.
    DuplicateSourceId {
        /// Declaration family where the duplicate was found.
        family: DeclarationFamily,
        /// Duplicated source id.
        id: String,
    },
    /// Declarations from two crates would get one foreign name.
    ForeignNameCollision {
        /// The shared name.
        name: String,
        /// Source id of the first declaration.
        first: String,
        /// Source id of the second declaration.
        second: String,
    },
    /// A record reference could not be resolved inside the source contract.
    UnknownRecord(String),
    /// An enum reference could not be resolved inside the source contract.
    UnknownEnum(String),
    /// A class reference could not be resolved inside the source contract.
    UnknownClass(String),
    /// A callback reference could not be resolved inside the source contract.
    UnknownCallback(String),
    /// A custom type reference could not be resolved inside the source contract.
    UnknownCustom(String),
    /// A constant reference could not be resolved inside the source contract.
    UnknownConstant(String),
    /// A constant literal cannot inhabit its declared type.
    InvalidConstantValue(String),
    /// A literal default does not fit its type, which takes the literal named.
    MismatchedDefault(String),
    /// A stream reference could not be resolved inside the source contract.
    UnknownStream(String),
    /// A free function reference could not be resolved inside the source contract.
    UnknownFunction(String),
    /// A computed record alignment was not a valid ABI alignment.
    InvalidAlignment(u64),
    /// An enum discriminant sequence overflowed `i128`.
    DiscriminantOverflow,
    /// A data enum variant index could not fit in a variant tag.
    VariantTagOverflow,
    /// A tuple field index could not fit in a field position.
    FieldPositionOverflow,
    /// A `#[boltffi::transparent]` variant has a shape the attribute cannot
    /// take: a payload that is not exactly one record or C-style enum, or a
    /// payload type another transparent variant of the same enum already
    /// carries.
    InvalidTransparentVariant {
        /// Enum owning the variant.
        enumeration: String,
        /// Variant carrying the attribute.
        variant: String,
        /// Why the shape is rejected.
        reason: &'static str,
    },
    /// The lowered contract failed binding validation.
    InvalidBindings(BindingError),
}

/// A declaration family known to the lowering pass.
///
/// Used in diagnostics when an entire family is unsupported or contains
/// duplicate source IDs.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub enum DeclarationFamily {
    /// Record declarations.
    Records,
    /// Enum declarations.
    Enums,
    /// Free function declarations.
    Functions,
    /// Class-style object declarations.
    Classes,
    /// Trait declarations.
    Traits,
    /// Stream declarations.
    Streams,
    /// Constant declarations.
    Constants,
    /// Custom type declarations.
    CustomTypes,
    /// Methods attached to records.
    RecordMethods,
    /// Methods attached to enums.
    EnumMethods,
}

impl fmt::Display for DeclarationFamily {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Records => "records",
            Self::Enums => "enums",
            Self::Functions => "functions",
            Self::Classes => "classes",
            Self::Traits => "traits",
            Self::Streams => "streams",
            Self::Constants => "constants",
            Self::CustomTypes => "custom types",
            Self::RecordMethods => "record methods",
            Self::EnumMethods => "enum methods",
        })
    }
}

/// A source type shape the lowering pass cannot represent yet.
///
/// These are gaps in the current binding-IR slice, not generic parse errors.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub enum UnsupportedType {
    /// A direct record field was not a fixed-width primitive.
    RecordField,
    /// An enum representation did not resolve to an integer carrier.
    EnumRepr,
    /// `Self` appeared where the lowering pass did not have an owning declaration.
    SelfType,
    /// A generic type parameter appeared in exported source.
    TypeParameter,
    /// A default value cannot be emitted as binding metadata yet.
    DefaultValue,
    /// `()` appeared in a position that requires a value-shaped type (a field
    /// or parameter). Unit is only meaningful as a callable result; carrying
    /// it as a value would force every consumer to special-case empty data.
    UnitInValuePosition,
    /// `Self` appeared in a callback trait signature where the trait object
    /// has no concrete implementer type to substitute.
    SelfInCallbackTrait,
    /// A callback method snake-cases to a name already taken by the vtable
    /// lifecycle slot (`free` or `clone`) or by another callback method.
    CallbackMethodSlotCollision,
    /// A callback method declared a receiver the callback handle protocol
    /// cannot dispatch.
    InvalidCallbackReceiver,
    /// A callback handle parameter was borrowed instead of passed by value.
    BorrowedCallbackParameter,
    /// An owned class receiver has no handle-transfer protocol yet.
    OwnedClassReceiver,
    /// A mutable class receiver needs the class to be exported as unsafe
    /// single-threaded because `Send + Sync` does not make concurrent mutable
    /// borrows sound.
    MutableClassReceiverRequiresUnsafeSingleThreaded,
    /// A `&mut` class parameter needs the class to be exported as unsafe
    /// single-threaded for the same reason as a mutable receiver.
    MutableClassParameterRequiresUnsafeSingleThreaded,
    /// An inline closure appeared inside a value-shaped position
    /// (record field, vec element, tuple element, map key or value,
    /// `Option` inner, ...). Closures cross at callable parameter
    /// slots and at the return slot of a callable that returns one,
    /// not as elements embedded in encoded values.
    ClosureInValuePosition,
    /// A Rust-owned pointer container appeared where only callback-handle
    /// carrier spellings are supported.
    OpaqueRustContainer,
    /// A record or enum field holds its own declaration through `Box` or `Arc`.
    RecursiveBox,
    /// A stream item type was not wire-encodable.
    StreamItem,
    /// A custom type converter cannot be represented as a binding converter.
    CustomConverter,
    /// An interned string cannot currently serve as a custom type representation
    /// because representation conversion does not retain the pool's Rust type.
    InternedStringCustomRepresentation,
}

impl fmt::Display for UnsupportedType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::RecordField => "record field",
            Self::EnumRepr => "enum repr",
            Self::SelfType => "Self",
            Self::TypeParameter => "type parameter",
            Self::DefaultValue => "default value",
            Self::UnitInValuePosition => "unit type `()` in a value position",
            Self::SelfInCallbackTrait => "Self in callback trait method",
            Self::CallbackMethodSlotCollision => "callback method name collides with vtable slot",
            Self::InvalidCallbackReceiver => "callback method receiver",
            Self::BorrowedCallbackParameter => "borrowed callback parameter",
            Self::OwnedClassReceiver => "owned class receiver",
            Self::MutableClassReceiverRequiresUnsafeSingleThreaded => {
                "mutable class receiver without unsafe single-threaded export"
            }
            Self::MutableClassParameterRequiresUnsafeSingleThreaded => {
                "mutable class parameter without unsafe single-threaded export"
            }
            Self::ClosureInValuePosition => "closure in a value-shaped position",
            Self::OpaqueRustContainer => "opaque Rust pointer container",
            Self::RecursiveBox => "recursive `Box` field",
            Self::StreamItem => "stream item type",
            Self::CustomConverter => "custom type converter",
            Self::InternedStringCustomRepresentation => "InternedString custom type representation",
        })
    }
}
