//! Return values from generated `Java_*` native methods.
//!
//! Java rarely receives the raw C bridge return unchanged. Encoded payloads and
//! direct records become `jbyteArray`, callback handles become opaque numeric
//! tokens, fallible void calls become status checks, and async starts return a
//! future handle that is completed by separate protocol methods.
//!
//! This module owns the native-method return contract. It answers the questions
//! the method template actually needs: which JNI type to declare, which C result
//! local to allocate, whether direct-record bytes must be copied out, and which
//! expression leaves the `Java_*` method. Those answers come from the C bridge
//! return shape, not from reinterpreting the original Rust return type.

use crate::{
    bridge::{
        c::{self, Expression, TypeFragment},
        jni::{BytesWriteback, CallbackReturn, OptionArray, RecordValue, ScalarReturn},
    },
    core::{Error, Result},
};

use crate::bridge::jni::JNI_BRIDGE;

/// JNI return behavior for one native method.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub enum NativeReturn {
    /// The C function returns `void`.
    Void,
    /// The C function returns a scalar value directly.
    Value(ScalarReturn),
    /// The C function returns an optional scalar, handed to the JVM as a nullable array.
    Option(OptionArray),
    /// The C function returns an owned BoltFFI byte buffer.
    Bytes,
    /// The C function returns a direct record by value.
    Record(RecordValue),
    /// The C function returns a callback handle by value.
    Callback(CallbackReturn),
    /// The C function returns `FfiStatus` and the JNI method returns `void`.
    Status,
    /// The C function returns `FfiStatus` and writes an encoded mutation buffer.
    StatusWriteback(BytesWriteback),
    /// The C function returns `FfiFallible_T`, and the JNI method throws unless the call
    /// succeeded.
    Fallible(FallibleReturn),
}

/// A native-method return carried in one `FfiFallible_T`.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub struct FallibleReturn {
    c_type: TypeFragment,
    success: Box<NativeReturn>,
}

impl NativeReturn {
    /// Returns the JNI method return type as C syntax.
    pub fn jni_type(&self) -> TypeFragment {
        match self {
            Self::Void | Self::Status => TypeFragment::new("void"),
            Self::StatusWriteback(_) => TypeFragment::new("jbyteArray"),
            Self::Value(scalar) => scalar.jni_type().as_type_fragment(),
            Self::Option(option) => option.jni_type(),
            Self::Callback(callback) => callback.jni_type(),
            Self::Bytes | Self::Record(_) => TypeFragment::new("jbyteArray"),
            Self::Fallible(fallible) => fallible.success.jni_type(),
        }
    }

    /// Returns the temporary C result type used inside the JNI body.
    pub fn c_result_type(&self) -> Result<TypeFragment> {
        match self {
            Self::Void => Ok(TypeFragment::new("void")),
            Self::Status | Self::StatusWriteback(_) => TypeFragment::anonymous(&c::Type::Status),
            Self::Value(scalar) => scalar.c_result_type(),
            Self::Option(option) => Ok(option.c_type().clone()),
            Self::Bytes => TypeFragment::anonymous(&c::Type::Buffer),
            Self::Record(record) => Ok(record.c_type_fragment()),
            Self::Callback(callback) => callback.c_result_type(),
            Self::Fallible(fallible) => fallible.success.c_result_type(),
        }
    }

    /// Returns the expression returned from the JNI method for scalar values.
    pub fn return_expression(&self, value: Expression) -> Result<Expression> {
        match self {
            Self::Value(scalar) => Ok(scalar.return_expression(value)),
            Self::Option(option) => Ok(option.sent(value)),
            Self::Callback(callback) => callback.return_expression(value),
            Self::StatusWriteback(writeback) => Ok(writeback.output()),
            Self::Void | Self::Bytes | Self::Record(_) | Self::Status => Ok(value),
            Self::Fallible(fallible) => fallible.success.return_expression(value),
        }
    }

    /// Returns direct-record return details when this return carries a record.
    pub fn record(&self) -> Option<&RecordValue> {
        match self {
            Self::Void
            | Self::Value(_)
            | Self::Option(_)
            | Self::Bytes
            | Self::Callback(_)
            | Self::Status
            | Self::StatusWriteback(_) => None,
            Self::Record(record) => Some(record),
            Self::Fallible(fallible) => fallible.success.record(),
        }
    }

    /// Returns whether the JVM method returns an owned byte array.
    pub fn is_bytes(&self) -> bool {
        match self {
            Self::Bytes | Self::StatusWriteback(_) => true,
            Self::Fallible(fallible) => fallible.success.is_bytes(),
            Self::Void
            | Self::Value(_)
            | Self::Option(_)
            | Self::Record(_)
            | Self::Callback(_)
            | Self::Status => false,
        }
    }

    /// Returns whether the JVM method returns a direct-record byte array.
    pub fn is_record(&self) -> bool {
        self.record().is_some()
    }

    /// Returns whether the JVM method return needs a boolean cast.
    pub fn is_boolean(&self) -> bool {
        match self {
            Self::Value(scalar) => scalar.jni_type().is_boolean(),
            Self::Fallible(fallible) => fallible.success.is_boolean(),
            Self::Void
            | Self::Option(_)
            | Self::Bytes
            | Self::Record(_)
            | Self::Callback(_)
            | Self::Status
            | Self::StatusWriteback(_) => false,
        }
    }

    /// Returns whether this return carries a callback handle.
    pub fn is_callback(&self) -> bool {
        match self {
            Self::Callback(_) => true,
            Self::Fallible(fallible) => fallible.success.is_callback(),
            Self::Void
            | Self::Value(_)
            | Self::Option(_)
            | Self::Bytes
            | Self::Record(_)
            | Self::Status
            | Self::StatusWriteback(_) => false,
        }
    }

    /// Returns whether the JNI method returns no value.
    pub fn is_void(&self) -> bool {
        match self {
            Self::Void => true,
            Self::Fallible(fallible) => fallible.success.is_void(),
            Self::Value(_)
            | Self::Option(_)
            | Self::Bytes
            | Self::Record(_)
            | Self::Callback(_)
            | Self::Status
            | Self::StatusWriteback(_) => false,
        }
    }

    /// Returns the outcome check when the C function returns `FfiFallible_T`.
    pub fn fallible(&self) -> Option<&FallibleReturn> {
        match self {
            Self::Fallible(fallible) => Some(fallible),
            _ => None,
        }
    }

    /// Creates the JNI return behavior for a C ABI return type.
    pub fn from_c_type(ty: &c::Type) -> Result<Self> {
        if let Some(record) = RecordValue::from_c_type(ty) {
            return Ok(Self::Record(record));
        }
        if let Some(callback) = CallbackReturn::from_c_type(ty) {
            return Ok(Self::Callback(callback));
        }
        if let Some(option) = OptionArray::from_c_type(ty)? {
            return Ok(Self::Option(option));
        }
        match ty {
            c::Type::Void => Ok(Self::Void),
            c::Type::Status => Ok(Self::Status),
            c::Type::Buffer => Ok(Self::Bytes),
            ty @ (c::Type::Bool
            | c::Type::Int8
            | c::Type::Uint8
            | c::Type::Int16
            | c::Type::Uint16
            | c::Type::Int32
            | c::Type::Uint32
            | c::Type::Int64
            | c::Type::Uint64
            | c::Type::SignedPointerWidth
            | c::Type::PointerWidth
            | c::Type::Float32
            | c::Type::Float64
            | c::Type::FutureHandle
            | c::Type::StreamPollResult
            | c::Type::WaitResult
            | c::Type::ConstPointer(_)
            | c::Type::MutPointer(_)
            | c::Type::FunctionPointer { .. }
            | c::Type::CStyleEnum { .. }) => ScalarReturn::from_c_type(ty).map(Self::Value),
            c::Type::String
            | c::Type::Span
            | c::Type::SpanMut
            | c::Type::Writeback
            | c::Type::Named(_) => Err(Error::UnsupportedBridge {
                bridge: JNI_BRIDGE,
                shape: "native method return",
            }),
            c::Type::Closure { .. } => Err(Error::UnsupportedBridge {
                bridge: JNI_BRIDGE,
                shape: "closure return on a native method",
            }),
            c::Type::Fallible(success) => Ok(Self::Fallible(FallibleReturn {
                c_type: TypeFragment::anonymous(ty)?,
                success: Box::new(Self::from_c_type(success)?),
            })),
            c::Type::CallbackHandle(_) | c::Type::DirectRecord(_) | c::Type::Option(_) => {
                Err(Error::BrokenBridgeContract {
                    bridge: JNI_BRIDGE,
                    invariant: "native return should have been handled before scalar mapping",
                })
            }
        }
    }

    /// Creates the JNI return behavior for a complete C ABI function.
    pub fn from_c_function(function: &c::Function) -> Result<Self> {
        let status = Self::from_c_type(function.returns())?;
        let writeback = function
            .parameter_groups()
            .iter()
            .filter_map(|group| match group {
                c::ParameterGroup::Value(index) => Some(function.parameter(*index)),
                _ => None,
            })
            .filter(|parameter| {
                matches!(parameter.ty(), c::Type::MutPointer(target) if target.as_ref() == &c::Type::Writeback)
            })
            .map(BytesWriteback::from_c_writeback)
            .collect::<Result<Vec<_>>>()?;
        if !writeback.is_empty() {
            if writeback.len() != 1 {
                return Err(Error::BrokenBridgeContract {
                    bridge: JNI_BRIDGE,
                    invariant: "encoded writeback must be the only hidden mutation return",
                });
            }
            let [writeback]: [BytesWriteback; 1] =
                writeback
                    .try_into()
                    .map_err(|_| Error::BrokenBridgeContract {
                        bridge: JNI_BRIDGE,
                        invariant: "encoded writeback must be the only hidden mutation return",
                    })?;
            return match status {
                Self::Status => Ok(Self::StatusWriteback(writeback)),
                _ => Err(Error::BrokenBridgeContract {
                    bridge: JNI_BRIDGE,
                    invariant: "encoded writeback must pair with FfiStatus",
                }),
            };
        }

        Ok(status)
    }
}

impl FallibleReturn {
    /// Returns the C `FfiFallible_T` type the lower bridge returns.
    pub fn c_type(&self) -> &TypeFragment {
        &self.c_type
    }

    /// Returns the Java-visible return behavior of the success value.
    pub fn success(&self) -> &NativeReturn {
        &self.success
    }
}
