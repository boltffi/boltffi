use crate::{
    bridge::{
        c::{self, Identifier, TypeFragment},
        jni::{JniType, JvmMethodReturn, OptionArray},
    },
    core::{Error, Result},
};

use crate::bridge::jni::JNI_BRIDGE;

/// Successful async callback completion payload carried from the JVM to Rust.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub struct CallbackCompletionPayload {
    suffix: String,
    value: CallbackCompletionPayloadValue,
    returns: JvmMethodReturn,
}

/// JVM value shape accepted by an async callback completion method.
///
/// The value is narrower than the C payload type. It names the kind of JVM
/// argument the generated completion method receives after the JNI bridge has
/// validated the C payload can cross the boundary.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub enum CallbackCompletionPayloadValue {
    /// A primitive JNI value.
    Scalar(JniType),
    /// An optional primitive carried as a nullable one-element array of this element.
    Option(JniType),
    /// An owned encoded byte buffer.
    Bytes,
    /// A direct record copied through a byte array.
    Record,
    /// A callback handle carried as a JVM long.
    CallbackHandle,
}

impl CallbackCompletionPayload {
    /// Splits the C completion payload, if the completion carries one, into
    /// its `FfiFallible_T` wrapper, when the method returns a `Result`, and the
    /// success value the JVM sees.
    pub fn from_completion(
        payload: Option<&c::Type>,
        callbacks: &[c::Callback],
    ) -> Result<(Option<TypeFragment>, Option<Self>)> {
        match payload {
            None => Ok((None, None)),
            Some(ty @ c::Type::Fallible(success)) => Ok((
                Some(TypeFragment::anonymous(ty)?),
                match success.as_ref() {
                    c::Type::Void => None,
                    success => Some(Self::from_c_type(success, callbacks)?),
                },
            )),
            Some(ty) => Self::from_c_type(ty, callbacks).map(|payload| (None, Some(payload))),
        }
    }

    /// Creates a completion payload from the C completion function pointer payload type.
    pub fn from_c_type(ty: &c::Type, callbacks: &[c::Callback]) -> Result<Self> {
        let returns = JvmMethodReturn::from_c_type(ty, callbacks, None)?;
        let (suffix, value) = match (&returns, ty) {
            (JvmMethodReturn::Bytes { .. }, _) => {
                ("Bytes".to_owned(), CallbackCompletionPayloadValue::Bytes)
            }
            (JvmMethodReturn::Record { .. }, c::Type::DirectRecord(name)) => (
                format!("Record_{}", name.as_str()),
                CallbackCompletionPayloadValue::Record,
            ),
            (JvmMethodReturn::Option { c_type, value }, _) => (
                c_type.to_string(),
                CallbackCompletionPayloadValue::Option(value.element()),
            ),
            (JvmMethodReturn::CallbackHandle { create_handle, .. }, _) => (
                format!(
                    "Callback_{}",
                    create_handle
                        .as_str()
                        .strip_prefix("boltffi_create_callback_")
                        .unwrap_or_else(|| create_handle.as_str())
                ),
                CallbackCompletionPayloadValue::CallbackHandle,
            ),
            (JvmMethodReturn::Value { jni_type, .. }, ty) => (
                Self::scalar_suffix(ty)?,
                CallbackCompletionPayloadValue::Scalar(*jni_type),
            ),
            _ => {
                return Err(Error::UnsupportedBridge {
                    bridge: JNI_BRIDGE,
                    shape: "async callback completion payload",
                });
            }
        };
        Ok(Self {
            suffix,
            value,
            returns,
        })
    }

    /// The payload the Rust completion function receives when the JVM produced no value: an
    /// empty error buffer for bytes, a zeroed value otherwise.
    pub fn failure_value(&self) -> c::Expression {
        if self.is_bytes() {
            c::Expression::call(
                c::Identifier::parse("boltffi_callback_error").expect("runtime symbol"),
                c::ArgumentList::from_iter([
                    c::Expression::literal(c::Literal::null_pointer()),
                    c::Expression::literal(c::Literal::integer_zero()),
                ]),
            )
        } else {
            c::Expression::cast(
                self.c_type().clone(),
                c::Expression::literal(c::Literal::compound_zero()),
            )
        }
    }

    /// Returns the suffix used to deduplicate generated completion invokers.
    pub fn suffix(&self) -> &str {
        &self.suffix
    }

    /// Returns the C payload type passed to the completion function pointer.
    pub fn c_type(&self) -> &TypeFragment {
        self.returns.c_type()
    }

    /// Returns the JNI parameter type accepted by the success invoker.
    pub fn jni_type(&self) -> TypeFragment {
        self.returns.jni_type()
    }

    /// Returns the JVM method descriptor fragment for this payload.
    pub fn jni_signature(&self) -> &'static str {
        self.returns.signature()
    }

    /// Returns the JVM value shape carried by the completion method.
    pub fn value(&self) -> CallbackCompletionPayloadValue {
        self.value
    }

    /// Returns whether the payload is an owned byte buffer.
    pub fn is_bytes(&self) -> bool {
        matches!(self.returns, JvmMethodReturn::Bytes { .. })
    }

    /// Returns whether the payload is a direct record value.
    pub fn is_record(&self) -> bool {
        matches!(self.returns, JvmMethodReturn::Record { .. })
    }

    /// Returns the option carrier when the payload is an optional scalar.
    pub fn option(&self) -> Option<&OptionArray> {
        match &self.returns {
            JvmMethodReturn::Option { value, .. } => Some(value),
            _ => None,
        }
    }

    /// Returns the C callback constructor needed for callback-handle payloads.
    pub fn callback_handle_constructor(&self) -> Option<&Identifier> {
        match &self.returns {
            JvmMethodReturn::CallbackHandle { create_handle, .. } => Some(create_handle),
            _ => None,
        }
    }

    fn scalar_suffix(ty: &c::Type) -> Result<String> {
        Ok(match ty {
            c::Type::Bool => "Bool".to_owned(),
            c::Type::Int8 => "I8".to_owned(),
            c::Type::Uint8 | c::Type::StreamPollResult => "U8".to_owned(),
            c::Type::Int16 => "I16".to_owned(),
            c::Type::Uint16 => "U16".to_owned(),
            c::Type::Int32 => "I32".to_owned(),
            c::Type::Uint32 | c::Type::WaitResult => "U32".to_owned(),
            c::Type::Int64 => "I64".to_owned(),
            c::Type::Uint64 => "U64".to_owned(),
            c::Type::SignedPointerWidth => "ISize".to_owned(),
            c::Type::PointerWidth => "USize".to_owned(),
            c::Type::Float32 => "F32".to_owned(),
            c::Type::Float64 => "F64".to_owned(),
            c::Type::CStyleEnum { name, .. } => format!("Enum_{}", name.as_str()),
            c::Type::Void
            | c::Type::Status
            | c::Type::Buffer
            | c::Type::String
            | c::Type::Span
            | c::Type::SpanMut
            | c::Type::Writeback
            | c::Type::Option(_)
            | c::Type::Fallible(_)
            | c::Type::FutureHandle
            | c::Type::CallbackHandle(_)
            | c::Type::Named(_)
            | c::Type::Closure { .. }
            | c::Type::DirectRecord(_)
            | c::Type::ConstPointer(_)
            | c::Type::MutPointer(_)
            | c::Type::FunctionPointer { .. } => {
                return Err(Error::UnsupportedBridge {
                    bridge: JNI_BRIDGE,
                    shape: "scalar async callback completion payload",
                });
            }
        })
    }
}
