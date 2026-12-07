mod closure;

use boltffi_binding::HandlePresence;

use crate::core::Result;

use super::{Identifier, Type};

pub use closure::ClosureCall;

/// One logical parameter of a C function. Its kind decides how it crosses and which C slots it occupies.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Parameter {
    name: Identifier,
    kind: ParameterKind,
}

/// How a parameter crosses the C boundary. Every kind but the async ones occupies one C slot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ParameterKind {
    /// A primitive, C-style enum, integer handle or raw pointer passed as is, or a mutable pointer to a primitive or enum the callee writes through.
    Scalar(Type),
    /// A `#[repr(C)]` record, passed by value or through a const or mutable pointer.
    Record(Type),
    /// A wire buffer: a borrowed span, a mutable span, or a pointer the callee writes the result back through.
    Encoded(Type),
    /// An optional primitive packed with its presence tag in an `FfiOption` value.
    Option(Type),
    /// A handle to a Rust class instance.
    Class {
        /// The integer or pointer type the handle travels as.
        ty: Type,
        /// The function that frees the object, present when the callee takes ownership of the handle.
        release: Option<Identifier>,
    },
    /// A handle to a foreign object implementing a callback trait.
    Callback(Type),
    /// Elements passed in their native layout through a span.
    DirectVector {
        /// `FfiSpan` when the callee reads the elements, `FfiSpanMut` when it may write them.
        span: Type,
        /// The C type of one element.
        element: Type,
    },
    /// A closure passed as one `FfiClosure` value: invoke function, context and release function.
    Closure {
        /// Whether the closure may be absent, as with an `Option<impl Fn(..)>` parameter.
        presence: HandlePresence,
        /// The closure's invoke signature and carrier type.
        call: Box<ClosureCall>,
    },
    /// The out-pointer a completed async call writes its `FfiStatus` through.
    StatusOut,
    /// Two slots, `name` then `name_context`: the function an async callback method completes through, and the context to hand back to it.
    CallbackCompletion {
        /// The value the completion passes after the status, absent for methods that return nothing.
        payload: Option<Type>,
    },
    /// Two slots, `name_data` then `name`: the word a poll hands back, and the continuation it calls when the future can make progress.
    Continuation {
        /// The poll result the continuation receives.
        result: Type,
    },
}

/// One C-level argument of a function: a name and a C type.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Slot {
    name: Identifier,
    ty: Type,
}

impl Parameter {
    /// A parameter named `name`, escaped when it collides with a C keyword.
    pub fn new(name: impl Into<String>, kind: ParameterKind) -> Result<Self> {
        Ok(Self {
            name: Identifier::escape(name)?,
            kind,
        })
    }

    /// The escaped C name.
    pub fn name(&self) -> &str {
        self.name.as_str()
    }

    /// How the parameter crosses the C boundary.
    pub fn kind(&self) -> &ParameterKind {
        &self.kind
    }

    /// The C arguments the parameter expands to, in declaration order.
    pub fn slots(&self) -> Vec<Slot> {
        let slot = |name: Identifier, ty: Type| Slot { name, ty };
        match &self.kind {
            ParameterKind::Scalar(ty)
            | ParameterKind::Record(ty)
            | ParameterKind::Encoded(ty)
            | ParameterKind::Option(ty)
            | ParameterKind::Class { ty, .. }
            | ParameterKind::Callback(ty)
            | ParameterKind::DirectVector { span: ty, .. } => {
                vec![slot(self.name.clone(), ty.clone())]
            }
            ParameterKind::Closure { call, .. } => {
                vec![slot(self.name.clone(), call.carrier().clone())]
            }
            ParameterKind::StatusOut => vec![slot(
                self.name.clone(),
                Type::MutPointer(Box::new(Type::Status)),
            )],
            ParameterKind::CallbackCompletion { payload } => vec![
                slot(
                    self.name.clone(),
                    Type::FunctionPointer {
                        returns: Box::new(Type::Void),
                        params: [Type::MutPointer(Box::new(Type::Void)), Type::Status]
                            .into_iter()
                            .chain(payload.clone())
                            .collect(),
                    },
                ),
                slot(
                    self.name.suffixed("_context"),
                    Type::MutPointer(Box::new(Type::Void)),
                ),
            ],
            ParameterKind::Continuation { result } => vec![
                slot(self.name.suffixed("_data"), Type::Uint64),
                slot(
                    self.name.clone(),
                    Type::FunctionPointer {
                        returns: Box::new(Type::Void),
                        params: vec![Type::Uint64, result.clone()],
                    },
                ),
            ],
        }
    }

    /// The function that frees an owned class handle, if the parameter passes one.
    pub fn class_release(&self) -> Option<&Identifier> {
        match &self.kind {
            ParameterKind::Class { release, .. } => release.as_ref(),
            _ => None,
        }
    }
}

impl Slot {
    /// The C argument name.
    pub fn name(&self) -> &str {
        self.name.as_str()
    }

    /// The C argument type.
    pub fn ty(&self) -> &Type {
        &self.ty
    }
}

/// The C arguments `parameters` expand to, in declaration order.
pub fn slots(parameters: &[Parameter]) -> Vec<Slot> {
    parameters.iter().flat_map(Parameter::slots).collect()
}
