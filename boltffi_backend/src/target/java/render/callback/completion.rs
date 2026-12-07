use crate::{
    bridge::jni::{
        CallbackCompletionInvoker, CallbackCompletionPayloadValue,
        CallbackMethod as JniCallbackMethod, JniBridgeContract,
    },
    core::{Error, Result},
    target::java::{
        JavaVersion,
        syntax::{ArgumentList, Expression, Identifier, Statement, TypeIdentifier, TypeName},
    },
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Completion {
    callback: Identifier,
    context: Identifier,
    success: Identifier,
    failure: Identifier,
    payload: Option<CallbackCompletionPayloadValue>,
}

impl Completion {
    pub fn from_method(
        method: &JniCallbackMethod,
        bridge: &JniBridgeContract,
        version: JavaVersion,
    ) -> Result<Self> {
        let completions = method.completions();
        let completion = match completions.as_slice() {
            [completion] => *completion,
            [] => {
                return Err(Error::BrokenBridgeContract {
                    bridge: "jni",
                    invariant: "async callback method has a completion argument",
                });
            }
            _ => {
                return Err(Error::BrokenBridgeContract {
                    bridge: "jni",
                    invariant: "async callback method has one completion argument",
                });
            }
        };
        Self::from_invoker(bridge.callback_completion(completion)?, version)
    }

    pub fn parameters(&self) -> [super::Parameter<super::ValueType>; 2] {
        [
            super::Parameter::new(
                self.callback.clone(),
                super::ValueType::Primitive(super::Primitive::Long),
            ),
            super::Parameter::new(
                self.context.clone(),
                super::ValueType::Primitive(super::Primitive::Long),
            ),
        ]
    }

    pub fn payload(&self) -> Option<CallbackCompletionPayloadValue> {
        self.payload
    }

    pub fn success(&self, payload: Option<Expression>) -> Statement {
        self.invoke(&self.success, payload)
    }

    pub fn failure(&self, exception: Expression) -> Statement {
        self.invoke(&self.failure, Some(exception))
    }

    fn from_invoker(invoker: &CallbackCompletionInvoker, version: JavaVersion) -> Result<Self> {
        Ok(Self {
            callback: Identifier::known("callbackToken"),
            context: Identifier::known("callbackContext"),
            success: Identifier::parse_for(invoker.success_method().as_str(), version)?,
            failure: Identifier::parse_for(invoker.failure_method().as_str(), version)?,
            payload: invoker.payload().map(|payload| payload.value()),
        })
    }

    fn invoke(&self, method: &Identifier, payload: Option<Expression>) -> Statement {
        Statement::expression(Expression::static_call(
            TypeName::named(TypeIdentifier::known("Native", JavaVersion::JAVA_8)),
            method.clone(),
            [
                Expression::identifier(self.callback.clone()),
                Expression::identifier(self.context.clone()),
            ]
            .into_iter()
            .chain(payload)
            .collect::<ArgumentList>(),
        ))
    }
}
