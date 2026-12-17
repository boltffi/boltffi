use crate::{
    bridge::c::{self, Expression, Identifier},
    core::{Error, Result},
};

use super::RecordValue;

use crate::bridge::jni::JNI_BRIDGE;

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

    /// Creates the record parameter `name` for its direct-record C type.
    pub fn new(name: &str, ty: &c::Type) -> Result<Self> {
        let value = RecordValue::from_c_type(ty).ok_or(Error::BrokenBridgeContract {
            bridge: JNI_BRIDGE,
            invariant: "direct record parameter has no direct record type",
        })?;
        let name = Identifier::escape(name)?;
        Ok(Self {
            local: Identifier::parse(format!("__boltffi_{}_value", name.as_str()))?,
            pointer: Identifier::parse(format!("__boltffi_{}_ptr", name.as_str()))?,
            name,
            value,
        })
    }
}
