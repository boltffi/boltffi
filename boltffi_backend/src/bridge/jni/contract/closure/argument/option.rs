use crate::{
    bridge::{
        c::{self, Expression, Identifier},
        jni::{ClosureCParameter, OptionArray},
    },
    core::{Error, Result},
};

use crate::bridge::jni::JNI_BRIDGE;

/// Optional-scalar closure argument crossing the JNI bridge as a nullable array.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct ClosureOptionArgument {
    parameter: ClosureCParameter,
    array: Identifier,
    value: OptionArray,
}

impl ClosureOptionArgument {
    pub(in crate::bridge::jni::contract::closure) fn from_parameter(
        parameter: &c::Parameter,
    ) -> Result<Self> {
        let value =
            OptionArray::from_c_type(parameter.ty())?.ok_or(Error::BrokenBridgeContract {
                bridge: JNI_BRIDGE,
                invariant: "closure option argument is not a C option",
            })?;
        let parameter = ClosureCParameter::from_parameter(parameter)?;
        Ok(Self {
            array: Identifier::parse(format!("__boltffi_{}_array", parameter.name()))?,
            parameter,
            value,
        })
    }

    pub fn parameter(&self) -> &ClosureCParameter {
        &self.parameter
    }

    pub fn array(&self) -> &Identifier {
        &self.array
    }

    pub fn value(&self) -> &OptionArray {
        &self.value
    }

    pub fn c_parameters(&self) -> Vec<ClosureCParameter> {
        vec![self.parameter.clone()]
    }

    pub fn handle_parameters(&self) -> Vec<ClosureCParameter> {
        vec![ClosureCParameter::new(
            self.parameter.name().clone(),
            self.value.jni_type(),
        )]
    }

    pub fn jvm_arguments(&self) -> Vec<Expression> {
        vec![Expression::identifier(self.array.clone())]
    }

    pub fn rust_arguments(&self) -> Vec<Expression> {
        vec![
            self.value
                .received(Expression::identifier(self.parameter.name().clone())),
        ]
    }

    pub fn jni_signature(&self) -> &'static str {
        self.value.signature()
    }
}
