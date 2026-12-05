//! Closure registrations discovered inside callback methods.
//!
//! Callback vtable slots can mention closures in both directions: Rust can pass
//! a closure into the JVM callback, and the JVM callback can return a closure to
//! Rust. Both forms must resolve to the same shared closure registration table.
//!
//! This module scans callback slots for those closure shapes and feeds the
//! registration index. It does not build template data; it only ensures the
//! required closure signatures are registered once.

use crate::{
    bridge::{c, jni::JvmClassPath},
    core::Result,
};

use super::ClosureRegistrationIndex;

impl ClosureRegistrationIndex {
    pub fn collect_callback_method(
        self,
        class: &JvmClassPath,
        method: &c::CallbackSlot,
        returned_callback: bool,
        callbacks: &[c::Callback],
    ) -> Result<Self> {
        let mut index = method.parameter_groups().iter().try_fold(
            self,
            |mut index, group| -> Result<ClosureRegistrationIndex> {
                if let c::ParameterGroup::Closure(closure) = group {
                    index.insert_closure(class, closure.call(), true, callbacks)?;
                }
                Ok(index)
            },
        )?;
        if let Some(returned) = method.returned_closure() {
            index.insert_closure(class, returned, returned_callback, callbacks)?;
        }
        Ok(index)
    }
}
