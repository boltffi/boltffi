use super::*;
use crate::bridge::jni::CallbackCompletionPayloadValue;

impl CallReturn {
    pub fn completion_statements(
        &self,
        value: Option<Expression>,
        payload: Option<CallbackCompletionPayloadValue>,
        version: JavaVersion,
        context: &RenderContext<Native>,
    ) -> Result<Vec<Statement>> {
        let required = || {
            value.clone().ok_or(JavaHost::broken_bridge_contract(
                "callback handle completion has its result parameter",
            ))
        };
        match (&self.conversion, payload) {
            (ReturnConversion::Void, None) => Ok(vec![Self::complete(Expression::null(), version)]),
            (ReturnConversion::Direct, Some(CallbackCompletionPayloadValue::Scalar(_))) => {
                Ok(vec![Self::complete(required()?, version)])
            }
            (
                ReturnConversion::DirectRecord(record),
                Some(CallbackCompletionPayloadValue::Record),
            ) => Ok(vec![Self::complete(
                Expression::static_call(
                    record.clone(),
                    Identifier::known("fromByteArray"),
                    [required()?].into_iter().collect(),
                ),
                version,
            )]),
            (
                ReturnConversion::DirectEnum(enumeration),
                Some(CallbackCompletionPayloadValue::Scalar(_)),
            ) => Ok(vec![Self::complete(
                Expression::static_call(
                    enumeration.clone(),
                    Identifier::known("fromValue"),
                    [required()?].into_iter().collect(),
                ),
                version,
            )]),
            (ReturnConversion::Encoded(codec), Some(CallbackCompletionPayloadValue::Bytes)) => {
                let reader = Identifier::known("__boltffi_reader");
                let decoded = codec
                    .render_with(&mut Reader::new(reader.clone(), version, context))?
                    .into_expression();
                Ok(vec![
                    Statement::value(
                        TypeName::named(TypeIdentifier::known("WireReader", version)),
                        reader,
                        Expression::construct(
                            TypeName::named(TypeIdentifier::known("WireReader", version)),
                            [required()?].into_iter().collect(),
                        ),
                    ),
                    Self::complete(decoded, version),
                ])
            }
            (
                ReturnConversion::ScalarOption(option),
                Some(CallbackCompletionPayloadValue::Option(_)),
            ) => {
                let payload = Identifier::known("__boltffi_payload");
                Ok(vec![
                    Statement::value(option.carrier(), payload.clone(), required()?),
                    Self::complete(option.value(payload), version),
                ])
            }
            (
                ReturnConversion::DirectVector(vector),
                Some(CallbackCompletionPayloadValue::Bytes),
            ) => Ok(vec![Self::complete(
                vector.returned_expression(required()?),
                version,
            )]),
            (
                ReturnConversion::ClassHandle(handle),
                Some(CallbackCompletionPayloadValue::Scalar(_)),
            ) => Ok(vec![Self::complete(
                handle.value_expression(required()?)?,
                version,
            )]),
            (
                ReturnConversion::CallbackHandle(handle),
                Some(CallbackCompletionPayloadValue::CallbackHandle),
            ) => Ok(vec![Self::complete(
                handle.value_expression(required()?)?,
                version,
            )]),
            _ => Err(JavaHost::broken_bridge_contract(
                "callback handle return matches its completion payload",
            )),
        }
    }

    fn complete(value: Expression, version: JavaVersion) -> Statement {
        Statement::expression(Expression::static_call(
            TypeName::named(TypeIdentifier::known("BoltFfiCallbackFutures", version)),
            Identifier::known("success"),
            [
                Expression::identifier(Identifier::known("callbackData")),
                value,
            ]
            .into_iter()
            .collect(),
        ))
    }
}
