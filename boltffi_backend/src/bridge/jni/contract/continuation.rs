use crate::{
    bridge::{
        c::{self, Expression, Identifier, TypeFragment},
        jni::ScalarParameter,
    },
    core::{Error, Result},
};

use crate::bridge::jni::JNI_BRIDGE;

/// A Java callback-data token expanded to the C async poll continuation pair.
///
/// The first C argument is the Java token. The second C argument is the fixed
/// JNI continuation callback emitted by the bridge source file.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct ContinuationParameter {
    data: ScalarParameter,
}

impl ContinuationParameter {
    /// Returns the generated JNI parameter name.
    pub fn name(&self) -> &Identifier {
        self.data.name()
    }

    /// Returns the JNI parameter type.
    pub fn ty(&self) -> TypeFragment {
        self.data.ty().as_type_fragment()
    }

    /// Returns C bridge call arguments produced from this JNI parameter.
    pub fn c_arguments(&self) -> Result<Vec<Expression>> {
        Ok(vec![
            self.data.c_argument()?,
            Expression::identifier(Identifier::parse("boltffi_jni_continuation_callback")?),
        ])
    }

    /// Creates a JNI continuation parameter from a C continuation parameter.
    pub fn from_c_parameter(parameter: &c::Parameter) -> Result<Self> {
        let slots = parameter.slots();
        let data = slots.first().ok_or(Error::BrokenBridgeContract {
            bridge: JNI_BRIDGE,
            invariant: "continuation parameter has no data slot",
        })?;
        ScalarParameter::new(data.name(), data.ty()).map(|data| Self { data })
    }
}
