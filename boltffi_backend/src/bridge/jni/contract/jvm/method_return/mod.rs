mod build;
mod failure;

use crate::bridge::{
    c::{Identifier, TypeFragment},
    jni::{JniType, OptionArray},
};

/// Return contract for a static JVM method called from generated C.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub enum JvmMethodReturn {
    /// The JVM method returns `void`.
    Void {
        /// C return type of the generated trampoline.
        c_type: TypeFragment,
    },
    /// The JVM method returns one JNI scalar value.
    Value {
        /// C return type of the generated trampoline.
        c_type: TypeFragment,
        /// JNI scalar type returned by `CallStatic*Method`.
        jni_type: JniType,
    },
    /// The JVM method returns a Java byte array copied into `FfiBuf_u8`.
    Bytes {
        /// C return type of the generated trampoline.
        c_type: TypeFragment,
    },
    /// The JVM method returns a Java byte array copied into one C record.
    Record {
        /// C return type of the generated trampoline.
        c_type: TypeFragment,
    },
    /// The JVM method returns a nullable array read into one C option.
    Option {
        /// C return type of the generated trampoline.
        c_type: TypeFragment,
        /// The nullable array the JVM method returns.
        value: OptionArray,
    },
    /// The JVM method returns a callback object handle.
    CallbackHandle {
        /// C return type of the generated trampoline.
        c_type: TypeFragment,
        /// C callback handle constructor.
        create_handle: Identifier,
    },
    /// The JVM method returns a closure handle and the C trampoline returns `FfiStatus`.
    Closure {
        /// C return type of the generated trampoline.
        c_type: TypeFragment,
        /// The generated C function that invokes the closure.
        call: Identifier,
        /// The generated C function that releases the closure.
        release: Identifier,
    },
}

impl JvmMethodReturn {
    /// Returns the generated C return type.
    pub fn c_type(&self) -> &TypeFragment {
        match self {
            Self::Void { c_type }
            | Self::Value { c_type, .. }
            | Self::Bytes { c_type }
            | Self::Record { c_type }
            | Self::Option { c_type, .. }
            | Self::CallbackHandle { c_type, .. }
            | Self::Closure { c_type, .. } => c_type,
        }
    }

    /// Returns the JNI C return type.
    pub fn jni_type(&self) -> TypeFragment {
        match self {
            Self::Void { c_type } => c_type.clone(),
            Self::Value { jni_type, .. } => jni_type.as_type_fragment(),
            Self::Bytes { .. } | Self::Record { .. } => TypeFragment::new("jbyteArray"),
            Self::Option { value, .. } => value.jni_type(),
            Self::CallbackHandle { .. } | Self::Closure { .. } => TypeFragment::new("jlong"),
        }
    }

    /// Returns the JNI method descriptor return segment.
    pub fn signature(&self) -> &'static str {
        match self {
            Self::Void { .. } => "V",
            Self::Value { jni_type, .. } => jni_type.signature(),
            Self::Bytes { .. } | Self::Record { .. } => "[B",
            Self::Option { value, .. } => value.signature(),
            Self::CallbackHandle { .. } | Self::Closure { .. } => "J",
        }
    }
}
