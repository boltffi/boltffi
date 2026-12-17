use crate::{CanonicalName, FieldKey};

/// The identity of a value bound by a repeated codec node.
///
/// A sequence, optional, result or map node introduces a fresh binder for
/// the element it walks; nested nodes refer to outer binders by id.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct BinderId(u32);

impl BinderId {
    /// Wraps a numeric binder id.
    pub const fn from_raw(raw: u32) -> Self {
        Self(raw)
    }

    /// Returns the underlying numeric value.
    pub const fn raw(self) -> u32 {
        self.0
    }
}

/// Where a [`ValueRef`] starts.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum ValueRoot {
    /// The value currently being encoded or decoded.
    SelfValue,
    /// A named callable parameter.
    Named(CanonicalName),
    /// The element bound by an enclosing repeated node.
    Binder(BinderId),
}

/// A path to a value available while a plan renders.
///
/// Begins at a [`ValueRoot`] and walks zero or more [`FieldKey`] accesses.
/// Storing the path as data keeps every renderer consistent about what
/// `self.name.first` or `payload.0` actually points at, even across
/// languages with different field-access syntax.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ValueRef {
    root: ValueRoot,
    path: Vec<FieldKey>,
}

impl ValueRef {
    fn rooted(root: ValueRoot) -> Self {
        Self {
            root,
            path: Vec::new(),
        }
    }

    /// References the value currently being moved across the boundary.
    pub fn self_value() -> Self {
        Self::rooted(ValueRoot::SelfValue)
    }

    /// References a named value.
    pub fn named(name: CanonicalName) -> Self {
        Self::rooted(ValueRoot::Named(name))
    }

    /// References an element bound by a repeated node.
    pub fn binder(id: BinderId) -> Self {
        Self::rooted(ValueRoot::Binder(id))
    }

    /// Appends a field or tuple-position access to the path.
    pub fn field(mut self, field: FieldKey) -> Self {
        self.path.push(field);
        self
    }

    /// Returns the root.
    pub fn root(&self) -> &ValueRoot {
        &self.root
    }

    /// Returns the field path from the root.
    pub fn path(&self) -> &[FieldKey] {
        &self.path
    }
}
