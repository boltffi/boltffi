//! Inline closures returned from JVM callback methods.
//!
//! Some callback methods return a closure to Rust. The JVM method returns a
//! handle token, and the C callback slot returns one `FfiClosure` value built
//! from that handle and the registered call and release trampolines.
//!
//! This module owns that closure-return contract for callback slots and
//! connects the returned JVM handle to the registered closure signature.

use crate::{
    bridge::{
        c::{self, Identifier},
        jni::ClosureRegistration,
    },
    core::{Error, Result},
};

use crate::bridge::jni::JNI_BRIDGE;

/// Closure returned from a JVM callback method as an `FfiClosure` value.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct CallbackClosureReturn {
    invoke: Identifier,
    release: Identifier,
}

impl CallbackClosureReturn {
    /// Returns the C closure invoke function.
    pub fn invoke(&self) -> &Identifier {
        &self.invoke
    }

    /// Returns the C closure release function.
    pub fn release(&self) -> &Identifier {
        &self.release
    }

    /// Builds a closure return contract from the closure a callback slot returns.
    pub fn from_call(
        returned: &c::ClosureCall,
        registrations: &[ClosureRegistration],
    ) -> Result<Self> {
        let registration = registrations
            .iter()
            .find(|registration| registration.signature() == returned.signature())
            .ok_or(Error::BrokenBridgeContract {
                bridge: JNI_BRIDGE,
                invariant: "callback closure return has no JNI closure registration",
            })?;
        Ok(Self {
            invoke: registration.call().clone(),
            release: registration.release().clone(),
        })
    }
}
