//! Closure registrations discovered inside C closure calls.
//!
//! Functions, callback slots, and closure trampolines all describe closures
//! with one C closure call shape. A closure can appear as an argument, as a
//! returned value, or nested inside another closure signature.
//!
//! This module extracts closure signatures from those shared parameter groups
//! and feeds the registration index. Keeping the scan here avoids one closure
//! discovery path per declaration kind.

use crate::{
    bridge::{c, jni::JvmClassPath},
    core::Result,
};

use super::super::build::ClosureRegistrationConstructor;
use super::ClosureRegistrationIndex;

impl ClosureRegistrationIndex {
    pub fn insert_closure(
        &mut self,
        class: &JvmClassPath,
        closure: &c::ClosureCall,
        callback_handle: bool,
        callbacks: &[c::Callback],
    ) -> Result<()> {
        let inserted = match self.registrations.get_mut(closure.signature()) {
            Some(registration) => {
                if callback_handle {
                    ClosureRegistrationConstructor::retain_callback_handle(
                        registration,
                        class,
                        closure,
                    )?;
                }
                false
            }
            None => {
                self.registrations.insert(
                    closure.signature().clone(),
                    ClosureRegistrationConstructor::from_closure_call(
                        class,
                        closure,
                        callback_handle,
                        callbacks,
                    )?,
                );
                true
            }
        };

        if inserted {
            closure
                .parameter_groups()
                .iter()
                .try_for_each(|group| -> Result<()> {
                    if let c::ParameterGroup::Closure(nested) = group {
                        self.insert_closure(class, nested.call(), true, callbacks)?;
                    }
                    Ok(())
                })?;
        }

        Ok(())
    }
}
