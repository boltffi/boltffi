use crate::{
    bridge::{
        c::{Expression, Identifier, TypeFragment},
        jni::{
            ByteSlots, BytesParameter, CallbackParameter, ClosureParameter, ContinuationParameter,
            DirectVectorParameter, OptionParameter, RecordParameter, ScalarParameter,
        },
    },
    core::{Error, Result},
};

use crate::bridge::jni::JNI_BRIDGE;
use crate::bridge::jni::contract::CParameter;

/// JNI parameter accepted by one native method.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct NativeParameter {
    kind: NativeParameterKind,
}

impl NativeParameter {
    pub(in crate::bridge::jni::contract::parameter) fn new(kind: NativeParameterKind) -> Self {
        Self { kind }
    }

    /// Returns the generated C parameter name.
    pub fn name(&self) -> &Identifier {
        match &self.kind {
            NativeParameterKind::Scalar(parameter) => parameter.name(),
            NativeParameterKind::Option(parameter) => parameter.name(),
            NativeParameterKind::Bytes(parameter) => parameter.name(),
            NativeParameterKind::DirectVector(parameter) => parameter.name(),
            NativeParameterKind::Record(parameter) => parameter.name(),
            NativeParameterKind::Callback(parameter) => parameter.name(),
            NativeParameterKind::Closure(parameter) => parameter.name(),
            NativeParameterKind::Continuation(parameter) => parameter.name(),
        }
    }

    /// Returns the parameter shape selected by the JNI bridge.
    pub fn kind(&self) -> &NativeParameterKind {
        &self.kind
    }

    /// Returns C bridge call arguments produced from this JNI parameter.
    pub fn c_arguments(&self) -> Result<Vec<Expression>> {
        match &self.kind {
            NativeParameterKind::Scalar(parameter) => {
                parameter.c_argument().map(|value| vec![value])
            }
            NativeParameterKind::Option(parameter) => Ok(vec![parameter.c_argument()]),
            NativeParameterKind::Bytes(parameter) => {
                let pointer = Expression::cast(
                    TypeFragment::new("const uint8_t *"),
                    Expression::identifier(parameter.pointer().clone()),
                );
                let length = Expression::cast(
                    TypeFragment::new("uintptr_t"),
                    Expression::identifier(parameter.length().clone()),
                );
                match (parameter.slots(), parameter.writeback()) {
                    (ByteSlots::Span, None) => Ok(vec![Expression::span(pointer, length)]),
                    (ByteSlots::SpanMut, None) => Ok(vec![Expression::span_mut(
                        Expression::cast(
                            TypeFragment::new("uint8_t *"),
                            Expression::identifier(parameter.pointer().clone()),
                        ),
                        length,
                    )]),
                    (ByteSlots::Writeback, Some(writeback)) => Ok(vec![Expression::address_of(
                        Expression::identifier(writeback.local().clone()),
                    )]),
                    _ => Err(Error::BrokenBridgeContract {
                        bridge: JNI_BRIDGE,
                        invariant: "byte parameter writeback disagrees with its C slots",
                    }),
                }
            }
            NativeParameterKind::DirectVector(parameter) => Ok(parameter.c_arguments()),
            NativeParameterKind::Record(parameter) => Ok(vec![parameter.c_argument()]),
            NativeParameterKind::Callback(parameter) => Ok(vec![parameter.c_argument()]),
            NativeParameterKind::Closure(parameter) => Ok(parameter.c_arguments()),
            NativeParameterKind::Continuation(parameter) => parameter.c_arguments(),
        }
    }

    /// Returns byte-array parameter details when this parameter carries bytes.
    pub fn bytes(&self) -> Option<&BytesParameter> {
        match &self.kind {
            NativeParameterKind::Scalar(_)
            | NativeParameterKind::Option(_)
            | NativeParameterKind::DirectVector(_)
            | NativeParameterKind::Record(_)
            | NativeParameterKind::Callback(_)
            | NativeParameterKind::Closure(_)
            | NativeParameterKind::Continuation(_) => None,
            NativeParameterKind::Bytes(parameter) => Some(parameter),
        }
    }

    /// Returns direct-record parameter details when this parameter carries a record.
    pub fn record(&self) -> Option<&RecordParameter> {
        match &self.kind {
            NativeParameterKind::Scalar(_)
            | NativeParameterKind::Option(_)
            | NativeParameterKind::Bytes(_)
            | NativeParameterKind::DirectVector(_)
            | NativeParameterKind::Callback(_)
            | NativeParameterKind::Closure(_)
            | NativeParameterKind::Continuation(_) => None,
            NativeParameterKind::Record(parameter) => Some(parameter),
        }
    }

    /// Returns direct-vector parameter details when this parameter carries a Java array.
    pub fn direct_vector(&self) -> Option<&DirectVectorParameter> {
        match &self.kind {
            NativeParameterKind::Scalar(_)
            | NativeParameterKind::Option(_)
            | NativeParameterKind::Bytes(_)
            | NativeParameterKind::Record(_)
            | NativeParameterKind::Callback(_)
            | NativeParameterKind::Closure(_)
            | NativeParameterKind::Continuation(_) => None,
            NativeParameterKind::DirectVector(parameter) => Some(parameter),
        }
    }

    /// The generated function's parameters this value takes; a buffer also takes its length.
    pub fn jni_parameters(&self) -> Vec<CParameter> {
        let own = |name: &Identifier, ty: TypeFragment| CParameter::new(name.clone(), ty);
        match &self.kind {
            NativeParameterKind::Scalar(parameter) => {
                vec![own(parameter.name(), parameter.ty().as_type_fragment())]
            }
            NativeParameterKind::Option(parameter) => {
                vec![own(parameter.name(), parameter.value().jni_type())]
            }
            NativeParameterKind::Bytes(parameter) => vec![
                own(parameter.name(), TypeFragment::new("jobject")),
                own(parameter.length(), TypeFragment::new("jint")),
            ],
            NativeParameterKind::DirectVector(parameter) => {
                vec![own(parameter.name(), parameter.array_type())]
            }
            NativeParameterKind::Record(parameter) => {
                vec![own(parameter.name(), TypeFragment::new("jobject"))]
            }
            NativeParameterKind::Callback(parameter) => vec![own(parameter.name(), parameter.ty())],
            NativeParameterKind::Closure(parameter) => vec![own(parameter.name(), parameter.ty())],
            NativeParameterKind::Continuation(parameter) => {
                vec![own(parameter.name(), parameter.ty())]
            }
        }
    }

    /// Whether any parameter is a direct buffer or record the call must validate before
    /// reading.
    pub fn borrows_direct(parameters: &[Self]) -> bool {
        parameters.iter().any(|parameter| {
            matches!(
                parameter.kind,
                NativeParameterKind::Bytes(_) | NativeParameterKind::Record(_)
            )
        })
    }

    /// Whether any parameter borrows Java memory, such as a buffer, array or record, that a
    /// failing path must release.
    pub fn borrows(parameters: &[Self]) -> bool {
        parameters.iter().any(|parameter| {
            matches!(
                parameter.kind,
                NativeParameterKind::Bytes(_)
                    | NativeParameterKind::DirectVector(_)
                    | NativeParameterKind::Record(_)
            )
        })
    }

    /// Returns whether this parameter supplies a callback handle.
    pub fn is_callback(&self) -> bool {
        matches!(self.kind, NativeParameterKind::Callback(_))
    }

    /// Returns whether this parameter supplies a C poll continuation.
    pub fn is_continuation(&self) -> bool {
        matches!(self.kind, NativeParameterKind::Continuation(_))
    }
}

/// JNI parameter shape selected from one or more C ABI parameters.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum NativeParameterKind {
    /// A scalar JNI parameter passed directly to the C bridge.
    Scalar(ScalarParameter),
    /// A nullable one-element JNI array read into one C option.
    Option(OptionParameter),
    /// A direct buffer plus exact length expanded to pointer and length C bridge arguments.
    Bytes(BytesParameter),
    /// A Java primitive array expanded to pointer and length C bridge arguments.
    DirectVector(DirectVectorParameter),
    /// A direct buffer copied into one direct C record value.
    Record(RecordParameter),
    /// A `jlong` Java callback handle converted through a C callback constructor.
    Callback(CallbackParameter),
    /// A `jlong` Java closure handle expanded to call, context, and release C ABI parameters.
    Closure(ClosureParameter),
    /// A `jlong` callback data value paired with the generated JNI continuation callback.
    Continuation(ContinuationParameter),
}
