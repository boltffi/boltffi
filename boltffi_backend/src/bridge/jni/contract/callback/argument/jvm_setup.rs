//! Local JVM setup required before invoking a callback method.
//!
//! Some callback arguments can be passed to Java as a direct expression. Others
//! need local JNI work first: creating byte arrays, copying direct vectors,
//! wrapping callback handles, retaining closure handles, or building async
//! completion tokens.
//!
//! This module exposes those prepared setup views from `CallbackArgument`. The
//! callback template receives named groups of work instead of matching the
//! argument enum and reconstructing setup rules itself.

use crate::bridge::{
    c::{ArgumentList, Expression, Literal, TypeFragment},
    jni::{
        CallbackBytesArgument, CallbackClosureArgument, CallbackCompletionArgument,
        CallbackDirectVectorArgument, CallbackHandleArgument, CallbackOptionArgument,
        CallbackRecordArgument,
    },
};

use super::{CallbackArgument, CallbackArgumentKind};

impl CallbackArgument {
    /// Returns byte-array setup data when this argument carries borrowed bytes.
    pub fn bytes(&self) -> Option<CallbackBytesArgument<'_>> {
        match &self.kind {
            CallbackArgumentKind::Value { .. }
            | CallbackArgumentKind::Option { .. }
            | CallbackArgumentKind::DirectVector { .. } => None,
            CallbackArgumentKind::Bytes { name, span } => {
                Some(CallbackBytesArgument::new(name, span.name()))
            }
            CallbackArgumentKind::Record { .. } | CallbackArgumentKind::CallbackHandle { .. } => {
                None
            }
            CallbackArgumentKind::Closure { .. } => None,
            CallbackArgumentKind::Completion { .. } => None,
        }
    }

    /// Returns direct-vector setup data when this argument carries a Java array.
    pub fn direct_vector(&self) -> Option<CallbackDirectVectorArgument<'_>> {
        match &self.kind {
            CallbackArgumentKind::Value { .. }
            | CallbackArgumentKind::Option { .. }
            | CallbackArgumentKind::Bytes { .. }
            | CallbackArgumentKind::Record { .. }
            | CallbackArgumentKind::CallbackHandle { .. }
            | CallbackArgumentKind::Closure { .. }
            | CallbackArgumentKind::Completion { .. } => None,
            CallbackArgumentKind::DirectVector { name, span, array } => {
                Some(CallbackDirectVectorArgument::new(name, span.name(), array))
            }
        }
    }

    /// Returns record-array setup data when this argument carries a direct record.
    pub fn record(&self) -> Option<CallbackRecordArgument<'_>> {
        match &self.kind {
            CallbackArgumentKind::Value { .. }
            | CallbackArgumentKind::Option { .. }
            | CallbackArgumentKind::Bytes { .. }
            | CallbackArgumentKind::DirectVector { .. } => None,
            CallbackArgumentKind::CallbackHandle { .. } => None,
            CallbackArgumentKind::Closure { .. } => None,
            CallbackArgumentKind::Completion { .. } => None,
            CallbackArgumentKind::Record { array, parameter } => {
                Some(CallbackRecordArgument::new(array, parameter.name()))
            }
        }
    }

    /// Returns optional-scalar setup data when this argument carries an option.
    pub fn option(&self) -> Option<CallbackOptionArgument<'_>> {
        match &self.kind {
            CallbackArgumentKind::Option {
                array,
                parameter,
                value,
            } => Some(CallbackOptionArgument::new(array, parameter.name(), value)),
            CallbackArgumentKind::Value { .. }
            | CallbackArgumentKind::Bytes { .. }
            | CallbackArgumentKind::DirectVector { .. }
            | CallbackArgumentKind::Record { .. }
            | CallbackArgumentKind::CallbackHandle { .. }
            | CallbackArgumentKind::Closure { .. }
            | CallbackArgumentKind::Completion { .. } => None,
        }
    }

    /// Returns callback-handle setup data when this argument carries a callback handle.
    pub fn callback_handle(&self) -> Option<CallbackHandleArgument<'_>> {
        match &self.kind {
            CallbackArgumentKind::Value { .. }
            | CallbackArgumentKind::Option { .. }
            | CallbackArgumentKind::Bytes { .. }
            | CallbackArgumentKind::DirectVector { .. }
            | CallbackArgumentKind::Record { .. }
            | CallbackArgumentKind::Closure { .. }
            | CallbackArgumentKind::Completion { .. } => None,
            CallbackArgumentKind::CallbackHandle { handle, parameter } => {
                Some(CallbackHandleArgument::new(handle, parameter.name()))
            }
        }
    }

    /// Returns closure-handle setup data when this argument carries a Rust-owned closure.
    pub fn closure_handle(&self) -> Option<CallbackClosureArgument<'_>> {
        match &self.kind {
            CallbackArgumentKind::Value { .. }
            | CallbackArgumentKind::Option { .. }
            | CallbackArgumentKind::Bytes { .. }
            | CallbackArgumentKind::DirectVector { .. }
            | CallbackArgumentKind::Record { .. }
            | CallbackArgumentKind::CallbackHandle { .. }
            | CallbackArgumentKind::Completion { .. } => None,
            CallbackArgumentKind::Closure {
                handle,
                closure,
                handle_new,
                handle_release,
            } => Some(CallbackClosureArgument::new(
                handle,
                closure.name(),
                handle_new,
                handle_release,
            )),
        }
    }

    /// Returns completion callback details for async callback methods.
    pub fn completion(&self) -> Option<CallbackCompletionArgument<'_>> {
        match &self.kind {
            CallbackArgumentKind::Value { .. }
            | CallbackArgumentKind::Option { .. }
            | CallbackArgumentKind::Bytes { .. }
            | CallbackArgumentKind::DirectVector { .. }
            | CallbackArgumentKind::Record { .. }
            | CallbackArgumentKind::CallbackHandle { .. } => None,
            CallbackArgumentKind::Closure { .. } => None,
            CallbackArgumentKind::Completion {
                callback,
                context,
                payload,
                fallible: Some(fallible),
            } => Some(CallbackCompletionArgument::new(
                callback.name(),
                ArgumentList::from_iter([
                    Expression::identifier(context.name().clone()),
                    Expression::cast(
                        TypeFragment::new("FfiStatus"),
                        Expression::literal(Literal::status_success()),
                    ),
                    Expression::new(format!(
                        "({fallible}){{ .outcome = 1, .error = boltffi_callback_error(NULL, 0) }}"
                    )),
                ]),
                payload.clone(),
                Some(fallible.clone()),
            )),
            CallbackArgumentKind::Completion {
                callback,
                context,
                payload,
                fallible: None,
            } => Some(CallbackCompletionArgument::new(
                callback.name(),
                ArgumentList::from_iter(
                    [
                        Expression::identifier(context.name().clone()),
                        Expression::cast(
                            TypeFragment::new("FfiStatus"),
                            Expression::literal(Literal::status_failure()),
                        ),
                    ]
                    .into_iter()
                    .chain(payload.iter().map(|payload| payload.failure_value())),
                ),
                payload.clone(),
                None,
            )),
        }
    }
}
