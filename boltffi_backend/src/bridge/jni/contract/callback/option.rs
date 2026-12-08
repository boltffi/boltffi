use crate::bridge::{c::Identifier, jni::OptionArray};

/// Optional-scalar argument passed from Rust into a JVM callback method.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct CallbackOptionArgument<'argument> {
    array: &'argument Identifier,
    parameter: &'argument Identifier,
    value: &'argument OptionArray,
}

impl<'argument> CallbackOptionArgument<'argument> {
    pub(in crate::bridge::jni::contract::callback) fn new(
        array: &'argument Identifier,
        parameter: &'argument Identifier,
        value: &'argument OptionArray,
    ) -> Self {
        Self {
            array,
            parameter,
            value,
        }
    }

    /// Returns the local JNI array variable.
    pub fn array(&self) -> &Identifier {
        self.array
    }

    /// Returns the C option parameter.
    pub fn parameter(&self) -> &Identifier {
        self.parameter
    }

    /// Returns the option carrier.
    pub fn value(&self) -> &OptionArray {
        self.value
    }
}
