//! Direct-record parameters for JNI native methods.
//!
//! Java passes direct records as fixed-size byte arrays. The C bridge expects
//! the concrete record ABI type, so the generated method copies the Java bytes
//! into native storage before calling Rust. Mutable record parameters need a
//! second native local and a byte-array writeback after the call.
//!
//! This module owns that parameter contract: input byte array, native record
//! value, and optional writeback. Templates receive those facts directly instead
//! of deciding record mutability from the source type.

use crate::{
    bridge::c::{self, Expression, Identifier},
    core::Result,
};

use super::RecordValue;

/// JNI parameter carrying one direct record value.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct RecordParameter {
    name: Identifier,
    value: RecordValue,
    pointer: Identifier,
    local: Identifier,
}

impl RecordParameter {
    /// Returns the generated JNI byte-array parameter name.
    pub fn name(&self) -> &Identifier {
        &self.name
    }

    /// Returns the C typedef used by the C bridge.
    pub fn c_type(&self) -> &Identifier {
        self.value.c_type()
    }

    /// Returns the local C record value passed to the C bridge.
    pub fn local(&self) -> &Identifier {
        &self.local
    }

    /// Returns the direct-buffer address used during the native call.
    pub fn pointer(&self) -> &Identifier {
        &self.pointer
    }

    /// Returns the expression passed to the C bridge function.
    pub fn c_argument(&self) -> Expression {
        self.value.c_argument(self.local.clone())
    }

    /// Whether Rust writes into the record, so the native value is copied
    /// back into the Java byte array after the call.
    pub fn mutated(&self) -> bool {
        self.value.mutated()
    }

    /// Creates a record parameter from one direct-record C ABI parameter.
    pub fn from_c_parameter(parameter: &c::Parameter) -> Result<Option<Self>> {
        let Some(value) = RecordValue::from_c_type(parameter.ty()) else {
            return Ok(None);
        };
        let name = Identifier::escape(parameter.name())?;
        Ok(Some(Self {
            local: Identifier::parse(format!("__boltffi_{}_value", name.as_str()))?,
            pointer: Identifier::parse(format!("__boltffi_{}_ptr", name.as_str()))?,
            name,
            value,
        }))
    }
}
