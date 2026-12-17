use crate::bridge::{
    c::{Expression, Literal},
    jni::JvmMethodReturn,
};

impl JvmMethodReturn {
    /// Returns the C expression used when JVM dispatch fails.
    pub fn failure_value(&self) -> Expression {
        match self {
            Self::Void { .. } => Expression::literal(Literal::integer_zero()),
            Self::Value { jni_type, .. } => Expression::literal(jni_type.failure_value()),
            Self::Bytes { c_type }
            | Self::Record { c_type }
            | Self::Option { c_type, .. }
            | Self::CallbackHandle { c_type, .. }
            | Self::Closure { c_type, .. } => Expression::cast(
                c_type.clone(),
                Expression::literal(Literal::compound_zero()),
            ),
        }
    }

    /// Returns the JNI expression used when a Rust-owned closure call fails.
    pub fn jni_failure_value(&self) -> Expression {
        Expression::literal(match self {
            Self::Value { jni_type, .. } => jni_type.failure_value(),
            Self::Bytes { .. } | Self::Record { .. } | Self::Option { .. } => {
                Literal::null_pointer()
            }
            Self::Void { .. } | Self::CallbackHandle { .. } | Self::Closure { .. } => {
                Literal::integer_zero()
            }
        })
    }
}
