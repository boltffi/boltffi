use crate::{
    bridge::{
        c::{self, ArgumentList, Expression, Identifier, TypeFragment},
        jni::{CallbackCompletionArgument, JniType, OptionArray, VectorArray},
    },
    core::{Error, Result},
};

use super::closure::ClosureNames;
use crate::bridge::jni::JNI_BRIDGE;
use crate::bridge::jni::contract::CParameter;

#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct UpcallArgument {
    parameters: Vec<CParameter>,
    kind: UpcallKind,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum UpcallKind {
    Scalar(JniType),
    Bytes {
        array: Identifier,
        buffer: Identifier,
    },
    Vector {
        array: Identifier,
        vector: VectorArray,
        pointer: Identifier,
        length: Identifier,
    },
    Record {
        array: Identifier,
        value: Identifier,
    },
    Option {
        array: Identifier,
        option: OptionArray,
    },
    Callback {
        handle: Identifier,
    },
    Closure {
        handle: Identifier,
        parameter: Identifier,
        new: Identifier,
        release: Identifier,
        call: Identifier,
        free: Identifier,
    },
    Completion(CallbackCompletionArgument),
}

impl UpcallArgument {
    pub fn handle() -> Result<Self> {
        Ok(Self {
            parameters: vec![CParameter::new(
                Identifier::parse("handle")?,
                TypeFragment::anonymous(&c::Type::Uint64)?,
            )],
            kind: UpcallKind::Scalar(JniType::from_c_type(&c::Type::Uint64)?),
        })
    }

    pub fn new(parameter: &c::Parameter, callbacks: &[c::Callback]) -> Result<Self> {
        let name = parameter.name();
        let local = |suffix: &str| Identifier::parse(format!("__boltffi_{name}_{suffix}"));
        let kind = match parameter.kind() {
            c::ParameterKind::Scalar(ty) | c::ParameterKind::Class { ty, .. } => {
                UpcallKind::Scalar(JniType::from_c_type(ty)?)
            }
            c::ParameterKind::Encoded(_) => UpcallKind::Bytes {
                array: local("bytes")?,
                buffer: local("buffer")?,
            },
            c::ParameterKind::DirectVector { element, .. } => UpcallKind::Vector {
                array: local("array")?,
                vector: VectorArray::of(element)?,
                pointer: local("ptr")?,
                length: local("len")?,
            },
            c::ParameterKind::Record(_) => UpcallKind::Record {
                array: local("array")?,
                value: local("value")?,
            },
            c::ParameterKind::Option(ty) => UpcallKind::Option {
                array: local("array")?,
                option: OptionArray::of(ty)?,
            },
            c::ParameterKind::Callback(_) => UpcallKind::Callback {
                handle: local("handle")?,
            },
            c::ParameterKind::Closure { call, .. } => {
                let names = ClosureNames::new(call.signature());
                UpcallKind::Closure {
                    handle: local("handle")?,
                    parameter: Identifier::escape(name)?,
                    new: names.handle_new()?,
                    release: names.handle_release()?,
                    call: names.call()?,
                    free: names.release()?,
                }
            }
            c::ParameterKind::CallbackCompletion { payload } => UpcallKind::Completion(
                CallbackCompletionArgument::new(parameter, payload.as_ref(), callbacks)?,
            ),
            c::ParameterKind::StatusOut | c::ParameterKind::Continuation { .. } => {
                return Err(Error::BrokenBridgeContract {
                    bridge: JNI_BRIDGE,
                    invariant: "upcall argument cannot be an async poll parameter",
                });
            }
        };
        Ok(Self {
            parameters: CParameter::slots_of(parameter)?,
            kind,
        })
    }

    pub fn parameters(&self) -> &[CParameter] {
        &self.parameters
    }

    pub fn kind(&self) -> &UpcallKind {
        &self.kind
    }

    pub fn span(&self) -> &Identifier {
        self.parameters[0].name()
    }

    pub fn ty(&self) -> &TypeFragment {
        self.parameters[0].ty()
    }

    pub fn pointer(&self) -> Expression {
        Expression::member(Expression::identifier(self.span().clone()), "ptr")
    }

    pub fn length(&self) -> Expression {
        let length = Expression::member(Expression::identifier(self.span().clone()), "len");
        match &self.kind {
            UpcallKind::Vector { vector, .. } => vector.length_of(length),
            _ => length,
        }
    }

    pub fn array(&self) -> Option<&Identifier> {
        match &self.kind {
            UpcallKind::Bytes { array, .. }
            | UpcallKind::Vector { array, .. }
            | UpcallKind::Record { array, .. }
            | UpcallKind::Option { array, .. } => Some(array),
            _ => None,
        }
    }

    pub fn phase(&self) -> usize {
        match &self.kind {
            UpcallKind::Scalar(_) | UpcallKind::Completion(_) => 0,
            UpcallKind::Bytes { .. } => 1,
            UpcallKind::Vector { .. } => 2,
            UpcallKind::Record { .. } => 3,
            UpcallKind::Option { .. } => 4,
            UpcallKind::Callback { .. } => 5,
            UpcallKind::Closure { .. } => 6,
        }
    }

    pub fn jni_signature(&self) -> &'static str {
        match &self.kind {
            UpcallKind::Scalar(jni_type) => jni_type.signature(),
            UpcallKind::Bytes { .. } | UpcallKind::Record { .. } => "[B",
            UpcallKind::Vector { vector, .. } => vector.jni_type().array_signature(),
            UpcallKind::Option { option, .. } => option.signature(),
            UpcallKind::Callback { .. } | UpcallKind::Closure { .. } => "J",
            UpcallKind::Completion(_) => "JJ",
        }
    }

    pub fn jvm_arguments(&self) -> Vec<Expression> {
        let local = |name: &Identifier| vec![Expression::identifier(name.clone())];
        match &self.kind {
            UpcallKind::Scalar(jni_type) => vec![Expression::cast(
                jni_type.as_type_fragment(),
                Expression::identifier(self.span().clone()),
            )],
            UpcallKind::Bytes { array, .. }
            | UpcallKind::Vector { array, .. }
            | UpcallKind::Record { array, .. }
            | UpcallKind::Option { array, .. } => local(array),
            UpcallKind::Callback { handle } | UpcallKind::Closure { handle, .. } => local(handle),
            UpcallKind::Completion(_) => self
                .parameters
                .iter()
                .map(|parameter| {
                    Expression::cast(
                        TypeFragment::new("jlong"),
                        Expression::identifier(parameter.name().clone()),
                    )
                })
                .collect(),
        }
    }

    pub fn handle_parameters(&self) -> Vec<CParameter> {
        let name = self.span().clone();
        let parameter = match &self.kind {
            UpcallKind::Scalar(jni_type) => CParameter::new(name, jni_type.as_type_fragment()),
            UpcallKind::Bytes { array, .. } => {
                CParameter::new(array.clone(), TypeFragment::new("jbyteArray"))
            }
            UpcallKind::Vector { array, vector, .. } => {
                CParameter::new(array.clone(), vector.jni_type().as_array_type_fragment())
            }
            UpcallKind::Record { .. } => CParameter::new(name, TypeFragment::new("jbyteArray")),
            UpcallKind::Option { option, .. } => CParameter::new(name, option.jni_type()),
            UpcallKind::Closure { parameter, .. } => {
                CParameter::new(parameter.clone(), TypeFragment::new("jlong"))
            }
            UpcallKind::Callback { .. } | UpcallKind::Completion(_) => return Vec::new(),
        };
        vec![parameter]
    }

    pub fn rust_arguments(&self) -> Vec<Expression> {
        let name = Expression::identifier(self.span().clone());
        vec![match &self.kind {
            UpcallKind::Scalar(_) => Expression::cast(self.parameters[0].ty().clone(), name),
            UpcallKind::Bytes { buffer, .. } => {
                let buffer = Expression::identifier(buffer.clone());
                Expression::span(
                    Expression::member(buffer.clone(), "ptr"),
                    Expression::member(buffer, "len"),
                )
            }
            UpcallKind::Vector {
                vector,
                pointer,
                length,
                ..
            } => Expression::span(
                Expression::cast(
                    TypeFragment::new("const uint8_t *"),
                    Expression::identifier(pointer.clone()),
                ),
                vector.count_in(Expression::cast(
                    TypeFragment::new("uintptr_t"),
                    Expression::identifier(length.clone()),
                )),
            ),
            UpcallKind::Record { value, .. } => Expression::identifier(value.clone()),
            UpcallKind::Option { option, .. } => option.received(name),
            UpcallKind::Closure {
                parameter,
                call,
                free,
                ..
            } => Expression::closure(
                self.parameters[0].ty(),
                Expression::identifier(call.clone()),
                Expression::cast(
                    TypeFragment::new("void *"),
                    Expression::identifier(parameter.clone()),
                ),
                Expression::identifier(free.clone()),
            ),
            UpcallKind::Callback { .. } | UpcallKind::Completion(_) => return Vec::new(),
        }]
    }

    pub fn in_phase_order(arguments: &[Self]) -> Vec<&Self> {
        let mut ordered = arguments.iter().collect::<Vec<_>>();
        ordered.sort_by_key(|argument| argument.phase());
        ordered
    }

    pub fn c_parameters(arguments: &[Self]) -> impl Iterator<Item = &CParameter> {
        arguments.iter().flat_map(|argument| argument.parameters())
    }

    pub fn signature(arguments: &[Self]) -> String {
        arguments.iter().map(Self::jni_signature).collect()
    }

    pub fn rust_list(arguments: &[Self]) -> ArgumentList {
        ArgumentList::from_iter(arguments.iter().flat_map(Self::rust_arguments))
    }
}
