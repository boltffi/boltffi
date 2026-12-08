use crate::crossing::{FieldLayout, MemoryLayout};

/// Canonical identity of a named FFI type, implemented at its `#[data]`/`custom_type!` site.
///
/// `Tag` is the referencing crate's anchor type, which is what keeps remote registrations
/// inside the orphan rule.
#[diagnostic::on_unimplemented(
    message = "`{Self}` has no canonical id, so it cannot cross the FFI boundary",
    label = "no canonical id",
    note = "annotate `{Self}` with `#[data]`, or declare it with `custom_type!` if it is foreign"
)]
pub trait TypeInfo<Tag> {
    /// The defining module path, as `module_path!()` sees it at the definition site.
    const MODULE: &'static str;
    /// The type name at the definition site.
    const NAME: &'static str;
}

/// Structural descriptor of a type at an FFI use site, composable in const context so
/// aliases to containers resolve through the compiler.
///
/// Every type has exactly one descriptor. `Tag` is the type itself when its crate declares it,
/// the declaring crate's anchor for a custom type, `()` for a primitive, and the tag of the
/// parts for a container, so a use site reads `<T as TypeDesc<_>>::DESC` and the compiler
/// selects the declaration however `T` is spelled, including through aliases and paths into
/// other crates.
#[diagnostic::on_unimplemented(
    message = "`{Self}` has no canonical id, so it cannot cross the FFI boundary",
    label = "no canonical id",
    note = "annotate `{Self}` with `#[data]`, or declare it with `custom_type!` if it is foreign"
)]
pub trait TypeDesc<Tag> {
    /// One JSON type node: `{"id":..}`, `{"prim":..}`, or
    /// `{"shape":..,"args":[..]}`.
    const DESC: DescBuf;

    /// The bytes a value of this type takes as a field of a record that
    /// crosses as its memory, or `None` for any type that is not a
    /// fixed-width number or `bool`.
    const FIELD: Option<FieldLayout> = None;
}

/// Descriptor of an exported class, implemented by the `#[export]` struct or enum that
/// declares it.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not an exported class",
    label = "an `#[export] impl` block adds methods to an exported class",
    note = "declare the class with `#[export]` on the struct or enum `{Self}`",
    note = "a `#[data]` type takes its methods in a `#[data(impl)]` block, and a custom type takes no methods block"
)]
pub trait ClassDesc<Tag> {
    /// One JSON type node naming the class.
    const DESC: DescBuf;
}

/// Descriptor of a callback trait, carried by the marker value its export site defines
/// under the trait's own name.
pub trait TraitDesc {
    /// One JSON type node naming the trait.
    const DESC: DescBuf;
}

/// A type some BoltFFI declaration covers, checked where a signature names it.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not declared for BoltFFI",
    label = "not declared",
    note = "add `#[data]` or `#[error]` to a record or enum, `#[export]` to a class, or declare a \
            foreign type with `custom_type!`"
)]
pub trait Declared<Tag> {
    /// Names the impl, so a use site checks a type with `<T as Declared<_>>::DECLARED`.
    const DECLARED: () = ();
}

#[diagnostic::do_not_recommend]
impl<T: ?Sized + TypeDesc<Tag>, Tag> Declared<Tag> for T {}

/// Reads the descriptor of the trait whose marker value `marker` is.
pub const fn trait_desc<M: TraitDesc>(_marker: &M) -> DescBuf {
    M::DESC
}

/// Capacity of a [`DescBuf`]; deep nesting past this is a compile error.
pub const DESC_CAPACITY: usize = 1024;

/// A fixed-capacity const string buffer holding one composed type descriptor.
#[derive(Clone, Copy)]
pub struct DescBuf {
    bytes: [u8; DESC_CAPACITY],
    len: usize,
}

impl DescBuf {
    /// Creates an empty buffer.
    pub const fn new() -> Self {
        Self {
            bytes: [0; DESC_CAPACITY],
            len: 0,
        }
    }

    /// Builds the node for a declared type from its [`TypeInfo`] constants.
    pub const fn declared(module: &str, name: &str) -> Self {
        Self::new()
            .push(b"{\"id\":\"")
            .push_str(module)
            .push(b"::")
            .push_str(name)
            .push(b"\"}")
    }

    /// Builds the node for a primitive or builtin leaf type.
    pub const fn primitive(name: &str) -> Self {
        Self::new()
            .push(b"{\"prim\":\"")
            .push_str(name)
            .push(b"\"}")
    }

    /// Builds the node for a one-argument container shape.
    pub const fn shape_with_one_arg(name: &str, arg: Self) -> Self {
        Self::shape_open(name).concat(arg).push(b"]}")
    }

    /// Builds the node for a two-argument container shape.
    pub const fn shape_with_two_args(name: &str, first: Self, second: Self) -> Self {
        Self::shape_open(name)
            .concat(first)
            .push(b",")
            .concat(second)
            .push(b"]}")
    }

    /// Builds the source fragment that carries how rustc compiled a record:
    /// its memory, when it crosses as its memory, or its encoding.
    pub const fn record_crossing(record: &str, memory: Option<MemoryLayout<'_>>) -> Self {
        let described = Self::new()
            .push(b"{\"record_crossing\":{\"record\":\"")
            .push_str(record)
            .push(b"\",\"compiled\":");
        let compiled = match memory {
            Some(memory) => described
                .push(b"{\"Memory\":{\"size\":")
                .push_u64(memory.size())
                .push(b",\"alignment\":")
                .push_u64(memory.alignment())
                .push(b",\"offsets\":[")
                .push_offsets(&memory, 0)
                .push(b"]}}"),
            None => described.push(b"\"Encoded\""),
        };
        compiled.push(b"}}")
    }

    const fn push_offsets(self, memory: &MemoryLayout<'_>, index: usize) -> Self {
        let Some(offset) = memory.offset(index) else {
            return self;
        };
        let separated = match index {
            0 => self,
            _ => self.push(b","),
        };
        separated.push_u64(offset).push_offsets(memory, index + 1)
    }

    const fn push_u64(self, value: u64) -> Self {
        let leading = match value / 10 {
            0 => self,
            rest => self.push_u64(rest),
        };
        leading.push(&[b'0' + (value % 10) as u8])
    }

    const fn shape_open(name: &str) -> Self {
        Self::new()
            .push(b"{\"shape\":\"")
            .push_str(name)
            .push(b"\",\"args\":[")
    }

    const fn push(mut self, source: &[u8]) -> Self {
        assert!(
            self.len + source.len() <= DESC_CAPACITY,
            "type descriptor exceeds the capture buffer"
        );
        let (_, free) = self.bytes.split_at_mut(self.len);
        let (target, _) = free.split_at_mut(source.len());
        target.copy_from_slice(source);
        self.len += source.len();
        self
    }

    const fn push_str(self, value: &str) -> Self {
        self.push(value.as_bytes())
    }

    const fn concat(self, other: Self) -> Self {
        self.push(other.as_bytes())
    }

    /// Returns the composed descriptor bytes.
    pub const fn as_bytes(&self) -> &[u8] {
        self.bytes.split_at(self.len).0
    }

    /// Returns the composed descriptor as a string.
    pub const fn as_str(&self) -> &str {
        match str::from_utf8(self.as_bytes()) {
            Ok(value) => value,
            Err(_) => panic!("type descriptor is not utf-8"),
        }
    }
}

impl Default for DescBuf {
    fn default() -> Self {
        Self::new()
    }
}

macro_rules! primitive_desc {
    ($($ty:ty),* $(,)?) => {
        $(
            impl TypeDesc<()> for $ty {
                const DESC: DescBuf = DescBuf::primitive(stringify!($ty));
            }
        )*
    };
}

macro_rules! fixed_width_desc {
    ($($ty:ty),* $(,)?) => {
        $(
            impl TypeDesc<()> for $ty {
                const DESC: DescBuf = DescBuf::primitive(stringify!($ty));
                const FIELD: Option<FieldLayout> =
                    Some(FieldLayout::scalar(core::mem::size_of::<$ty>() as u64));
            }
        )*
    };
}

fixed_width_desc!(bool, u8, u16, u32, u64, i8, i16, i32, i64, f32, f64);

primitive_desc!(usize, isize);

impl TypeDesc<()> for String {
    const DESC: DescBuf = DescBuf::primitive("String");
}

impl<Tag, T: TypeDesc<Tag>> TypeDesc<Tag> for Vec<T> {
    const DESC: DescBuf = DescBuf::shape_with_one_arg("Vec", T::DESC);
}

impl<Tag, T: TypeDesc<Tag>> TypeDesc<Tag> for Option<T> {
    const DESC: DescBuf = DescBuf::shape_with_one_arg("Option", T::DESC);
}

impl<Tag, T: TypeDesc<Tag>> TypeDesc<Tag> for Box<T> {
    const DESC: DescBuf = DescBuf::shape_with_one_arg("Box", T::DESC);
}

impl<Tag, T: TypeDesc<Tag>> TypeDesc<Tag> for std::sync::Arc<T> {
    const DESC: DescBuf = DescBuf::shape_with_one_arg("Arc", T::DESC);
}

impl<KeyTag, ValueTag, K: TypeDesc<KeyTag>, V: TypeDesc<ValueTag>> TypeDesc<(KeyTag, ValueTag)>
    for std::collections::HashMap<K, V>
{
    const DESC: DescBuf = DescBuf::shape_with_two_args("HashMap", K::DESC, V::DESC);
}

impl<KeyTag, ValueTag, K: TypeDesc<KeyTag>, V: TypeDesc<ValueTag>> TypeDesc<(KeyTag, ValueTag)>
    for std::collections::BTreeMap<K, V>
{
    const DESC: DescBuf = DescBuf::shape_with_two_args("BTreeMap", K::DESC, V::DESC);
}

impl<OkTag, ErrTag, T: TypeDesc<OkTag>, E: TypeDesc<ErrTag>> TypeDesc<(OkTag, ErrTag)>
    for Result<T, E>
{
    const DESC: DescBuf = DescBuf::shape_with_two_args("Result", T::DESC, E::DESC);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::{record, record_len};

    #[test]
    fn a_record_of_numbers_describes_its_memory() {
        let number = Some(FieldLayout::scalar(8));
        let described =
            DescBuf::record_crossing("$self::Point", MemoryLayout::of(&[], &[number, number]));

        assert_eq!(
            described.as_str(),
            r#"{"record_crossing":{"record":"$self::Point","compiled":{"Memory":{"size":16,"alignment":8,"offsets":[0,8]}}}}"#
        );
    }

    #[test]
    fn a_record_with_a_field_that_is_not_a_number_describes_its_encoding() {
        let described = DescBuf::record_crossing("$self::Named", None);

        assert_eq!(
            described.as_str(),
            r#"{"record_crossing":{"record":"$self::Named","compiled":"Encoded"}}"#
        );
    }

    #[test]
    fn fixed_width_numbers_take_their_width_as_record_fields() {
        assert_eq!(<u16 as TypeDesc<()>>::FIELD, Some(FieldLayout::scalar(2)));
        assert_eq!(<f64 as TypeDesc<()>>::FIELD, Some(FieldLayout::scalar(8)));
        assert_eq!(<usize as TypeDesc<()>>::FIELD, None);
        assert_eq!(<String as TypeDesc<()>>::FIELD, None);
    }

    struct UnitsTag;

    struct Point;

    impl<Tag> TypeInfo<Tag> for Point {
        const MODULE: &'static str = "demo::geometry";
        const NAME: &'static str = "Point";
    }

    impl TypeDesc<Point> for Point {
        const DESC: DescBuf = DescBuf::declared(
            <Point as TypeInfo<Point>>::MODULE,
            <Point as TypeInfo<Point>>::NAME,
        );
    }

    struct Meters;

    impl TypeDesc<UnitsTag> for Meters {
        const DESC: DescBuf = DescBuf::declared("demo::units", "Meters");
    }

    type Points = Vec<Point>;

    #[test]
    fn composes_a_declared_leaf() {
        const DESC: &DescBuf = &<Point as TypeDesc<_>>::DESC;
        assert_eq!(
            DESC.as_str(),
            r#"{"id":"demo::geometry::Point"}"#,
            "declared types carry their canonical id"
        );
    }

    #[test]
    fn composes_through_container_aliases() {
        const DESC: &DescBuf = &<Points as TypeDesc<_>>::DESC;
        assert_eq!(
            DESC.as_str(),
            r#"{"shape":"Vec","args":[{"id":"demo::geometry::Point"}]}"#,
            "an alias to a container resolves to the container's structure"
        );
    }

    #[test]
    fn composes_nested_two_argument_shapes() {
        const DESC: &DescBuf = &<HashMapAlias as TypeDesc<_>>::DESC;
        type HashMapAlias = std::collections::HashMap<String, Option<Point>>;
        assert_eq!(
            DESC.as_str(),
            concat!(
                r#"{"shape":"HashMap","args":[{"prim":"String"},"#,
                r#"{"shape":"Option","args":[{"id":"demo::geometry::Point"}]}]}"#
            ),
            "two-argument shapes separate their arguments"
        );
    }

    #[test]
    fn composes_declarations_from_different_crates() {
        const DESC: &DescBuf = &<Result<Point, Meters> as TypeDesc<_>>::DESC;
        assert_eq!(
            DESC.as_str(),
            concat!(
                r#"{"shape":"Result","args":[{"id":"demo::geometry::Point"},"#,
                r#"{"id":"demo::units::Meters"}]}"#
            ),
            "each part keeps the descriptor of the crate that declares it"
        );
    }

    #[test]
    fn descriptor_strings_promote_to_static_slots() {
        const DESC: &DescBuf = &<Points as TypeDesc<_>>::DESC;
        const SLOT: &str = DESC.as_str();
        const SLOTS: &[&str] = &[SLOT];
        const LEN: usize = record_len("p", "", "m", SLOTS, b"{}");
        static RECORD: [u8; LEN] = record("p", "", "m", SLOTS, b"{}");
        assert!(
            RECORD.len() > SLOT.len(),
            "a record embeds the promoted descriptor"
        );
    }
}
