use crate::{
    bridge::{
        c::{self, Identifier},
        jni::JvmMethodReturn,
    },
    core::Result,
};

use super::CallbackMethod;
use crate::bridge::jni::contract::UpcallArgument;

impl CallbackMethod {
    /// Builds a JNI callback method from one C callback vtable slot.
    pub fn from_slot(
        stem: &str,
        slot: &c::CallbackSlot,
        callbacks: &[c::Callback],
    ) -> Result<Self> {
        let (value, fallible) = match slot.returns() {
            c::Type::Fallible(success) => (
                success.as_ref(),
                Some(c::TypeFragment::anonymous(slot.returns())?),
            ),
            value => (value, None),
        };
        let returns = JvmMethodReturn::from_c_type(value, callbacks, slot.returned_closure())?;
        let arguments = Self::build_arguments(slot, callbacks)?;
        let transfers_classes = UpcallArgument::c_parameters(&arguments)
            .any(|parameter| parameter.class_release().is_some());
        let signature = format!(
            "({}{}){}",
            UpcallArgument::signature(&arguments),
            if transfers_classes {
                "Ljava/nio/ByteBuffer;"
            } else {
                ""
            },
            returns.signature()
        );
        Ok(Self {
            function: Identifier::parse(format!("{stem}_{}", slot.name()))?,
            method: slot.name().clone(),
            method_id: Identifier::parse(format!("g_{stem}_{}_method", slot.name()))?,
            signature,
            returns,
            fallible,
            arguments,
        })
    }

    fn build_arguments(
        slot: &c::CallbackSlot,
        callbacks: &[c::Callback],
    ) -> Result<Vec<UpcallArgument>> {
        std::iter::once(UpcallArgument::handle())
            .chain(
                slot.params()
                    .iter()
                    .chain(slot.completion())
                    .map(|parameter| UpcallArgument::new(parameter, callbacks)),
            )
            .collect()
    }
}
