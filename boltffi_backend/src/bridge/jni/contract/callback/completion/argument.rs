use crate::{
    bridge::{
        c::{self, ArgumentList, Expression, Identifier, Literal, TypeFragment},
        jni::CallbackCompletionPayload,
    },
    core::{Error, Result},
};

use crate::bridge::jni::JNI_BRIDGE;
use crate::bridge::jni::contract::CParameter;

/// Completion callback invoked when async JVM callback dispatch fails.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct CallbackCompletionArgument {
    callback: Identifier,
    failure_arguments: ArgumentList,
    payload: Option<CallbackCompletionPayload>,
    fallible: Option<TypeFragment>,
}

impl CallbackCompletionArgument {
    /// Reads the completion function and its context from the slot's `parameter`. `payload`
    /// is the C type the function receives on success; a `Result` payload is split into its
    /// `FfiFallible_T` wrapper and the success value.
    pub fn new(
        parameter: &c::Parameter,
        payload: Option<&c::Type>,
        callbacks: &[c::Callback],
    ) -> Result<Self> {
        let (fallible, payload) = CallbackCompletionPayload::from_completion(payload, callbacks)?;
        let [callback, context] = <[CParameter; 2]>::try_from(CParameter::slots_of(parameter)?)
            .map_err(|_| Error::BrokenBridgeContract {
                bridge: JNI_BRIDGE,
                invariant: "callback completion parameter is not a function and a context",
            })?;
        let status = |status| Expression::cast(TypeFragment::new("FfiStatus"), status);
        let context = Expression::identifier(context.name().clone());
        let failure_arguments = match &fallible {
            Some(fallible) => ArgumentList::from_iter([
                context,
                status(Expression::literal(Literal::status_success())),
                Expression::new(format!(
                    "({fallible}){{ .outcome = 1, .error = boltffi_callback_error(NULL, 0) }}"
                )),
            ]),
            None => ArgumentList::from_iter(
                [
                    context,
                    status(Expression::literal(Literal::status_failure())),
                ]
                .into_iter()
                .chain(payload.iter().map(CallbackCompletionPayload::failure_value)),
            ),
        };
        Ok(Self {
            callback: callback.name().clone(),
            failure_arguments,
            payload,
            fallible,
        })
    }

    /// Returns the C completion callback parameter.
    pub fn callback(&self) -> &Identifier {
        &self.callback
    }

    /// Returns arguments that complete the async callback with failure.
    pub fn failure_arguments(&self) -> &ArgumentList {
        &self.failure_arguments
    }

    /// Returns the payload carried by successful callback completion.
    pub fn payload(&self) -> Option<&CallbackCompletionPayload> {
        self.payload.as_ref()
    }

    /// Returns the C `FfiFallible_T` payload when the method returns a `Result`.
    pub fn fallible(&self) -> Option<&TypeFragment> {
        self.fallible.as_ref()
    }
}
