use crate::bridge::c::{self, Expression, Identifier, TypeFragment};

/// Direct record value carried through JNI as a fixed-size byte array.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub struct RecordValue {
    c_type: Identifier,
    passing: RecordPassing,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum RecordPassing {
    Value,
    Pointer,
    MutablePointer,
}

impl RecordValue {
    /// Returns the C typedef used by the C bridge.
    pub fn c_type(&self) -> &Identifier {
        &self.c_type
    }

    /// Returns the C typedef as a type fragment.
    pub fn c_type_fragment(&self) -> TypeFragment {
        TypeFragment::new(self.c_type.to_string())
    }

    /// Returns the C bridge call expression for this record value.
    pub fn c_argument(&self, local: Identifier) -> Expression {
        let local = Expression::identifier(local);
        match self.passing {
            RecordPassing::Value => local,
            RecordPassing::Pointer | RecordPassing::MutablePointer => Expression::address_of(local),
        }
    }

    /// Whether Rust writes into the record through its pointer.
    pub fn mutated(&self) -> bool {
        self.passing == RecordPassing::MutablePointer
    }

    /// Creates a direct-record JNI value from a C ABI type.
    pub fn from_c_type(ty: &c::Type) -> Option<Self> {
        match ty {
            c::Type::DirectRecord(c_type) => Some(Self {
                c_type: c_type.clone(),
                passing: RecordPassing::Value,
            }),
            c::Type::ConstPointer(inner) => match inner.as_ref() {
                c::Type::DirectRecord(c_type) => Some(Self {
                    c_type: c_type.clone(),
                    passing: RecordPassing::Pointer,
                }),
                _ => None,
            },
            c::Type::MutPointer(inner) => match inner.as_ref() {
                c::Type::DirectRecord(c_type) => Some(Self {
                    c_type: c_type.clone(),
                    passing: RecordPassing::MutablePointer,
                }),
                _ => None,
            },
            _ => None,
        }
    }
}
