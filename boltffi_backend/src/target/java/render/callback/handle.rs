use super::*;
use crate::target::java::render::call::{
    CallReturn, CallScope, ParameterReceive, PreparedCall, Receiver,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HandleMethod {
    name: Identifier,
    parameters: Vec<Parameter<ValueType>>,
    returns: ReturnType,
    body: Vec<Statement>,
    asynchronous: Option<AsyncHandleMethod>,
    wire_runtime: bool,
    direct_vector_runtime: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AsyncHandleMethod {
    success: Identifier,
    failure: Identifier,
    result: Option<Parameter<ValueType>>,
    completion: Vec<Statement>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CallbackHandle {
    ty: TypeName,
    bridge: TypeName,
    carrier: Primitive,
    presence: HandlePresence,
    version: JavaVersion,
}

impl HandleMethod {
    pub fn from_declaration(
        source: &MethodDecl<Native, VTableSlot>,
        method: &JniCallbackHandleMethod,
        bridge: &JniBridgeContract,
        version: JavaVersion,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        if source.target().as_str() != method.slot().as_str() {
            return Err(JavaHost::broken_bridge_contract(
                "callback handle method matches the callback declaration",
            ));
        }
        let completion = match source.callable().execution() {
            None if method.completion().is_none() => None,
            Some(native::AsyncProtocol::CallbackCompletion) => {
                Some(method.completion().ok_or(JavaHost::broken_bridge_contract(
                    "asynchronous callback handle method has a JNI completion",
                ))?)
            }
            None => {
                return Err(JavaHost::broken_bridge_contract(
                    "synchronous callback handle method has no JNI completion",
                ));
            }
            Some(_) => {
                return Err(JavaHost::unsupported(
                    "asynchronous callback handle protocol",
                ));
            }
        };
        if source.callable().error().is_some() {
            return Err(JavaHost::unsupported("fallible callback handle method"));
        }
        if source
            .callable()
            .params()
            .iter()
            .any(|parameter| parameter.crossing().as_closure().is_some())
        {
            return Err(JavaHost::unsupported("callback handle closure parameter"));
        }
        let native_owner = TypeIdentifier::known("Native", version);
        let callback_data = completion
            .map(|completion| Identifier::parse_for(completion.context().as_str(), version))
            .transpose()?;
        let prepared = PreparedCall::new(
            source.callable(),
            NativeMethod::from_callback_handle_method(method, version)?,
            Some(Receiver::callback_handle()),
            callback_data.clone().map(Expression::identifier),
            ParameterReceive::Owned,
            CallScope::api(bridge, &native_owner, version, context, None),
        )?;
        let invocation = match completion {
            Some(_) => vec![Statement::expression(prepared.call().clone())],
            None => {
                prepared
                    .returned()
                    .statements(prepared.call().clone(), version, context, None)?
            }
        };
        let (acquire, protected) = prepared.guard(invocation, &native_owner)?;
        let asynchronous = completion
            .map(|completion| {
                AsyncHandleMethod::new(completion, prepared.returned(), version, context)
            })
            .transpose()?;
        let (returns, body) = match (&asynchronous, callback_data) {
            (Some(_), Some(callback_data)) => {
                let future = Identifier::known("__boltffi_future");
                let failure = Identifier::known("__boltffi_failure");
                let returns = prepared.returned().ty().future(version);
                let ReturnType::Value(ValueType::Reference(future_type)) = returns.clone() else {
                    return Err(JavaHost::broken_bridge_contract(
                        "asynchronous callback handle return is a future",
                    ));
                };
                let body = acquire
                    .into_iter()
                    .chain([
                        Statement::value(
                            future_type.clone(),
                            future.clone(),
                            Expression::construct(future_type, ArgumentList::default()),
                        ),
                        Statement::value(
                            TypeName::primitive(Primitive::Long),
                            callback_data.clone(),
                            Expression::static_call(
                                TypeName::named(TypeIdentifier::known(
                                    "BoltFfiCallbackFutures",
                                    version,
                                )),
                                Identifier::known("insert"),
                                [Expression::identifier(future.clone())]
                                    .into_iter()
                                    .collect(),
                            ),
                        ),
                        Statement::try_catch(
                            protected,
                            TypeName::named(TypeIdentifier::known("Throwable", version)),
                            failure.clone(),
                            vec![Self::failure_statement(
                                Expression::identifier(callback_data),
                                Expression::identifier(failure),
                                version,
                            )],
                        ),
                        Statement::return_value(Expression::identifier(future)),
                    ])
                    .collect();
                (returns, body)
            }
            (None, None) => (
                prepared.returned().ty().clone(),
                acquire.into_iter().chain(protected).collect(),
            ),
            _ => {
                return Err(JavaHost::broken_bridge_contract(
                    "callback handle completion and context agree",
                ));
            }
        };
        Ok(Self {
            name: Name::new(source.name()).function(version)?,
            parameters: prepared.parameter_signatures(),
            returns,
            body,
            asynchronous,
            wire_runtime: prepared.requires_wire_runtime(),
            direct_vector_runtime: prepared.requires_direct_vector_runtime(),
        })
    }

    pub fn name(&self) -> &Identifier {
        &self.name
    }

    pub fn parameters(&self) -> &[Parameter<ValueType>] {
        &self.parameters
    }

    pub fn returns(&self) -> &ReturnType {
        &self.returns
    }

    pub fn body(&self) -> &[Statement] {
        &self.body
    }

    pub fn asynchronous(&self) -> Option<&AsyncHandleMethod> {
        self.asynchronous.as_ref()
    }

    pub fn is_asynchronous(&self) -> bool {
        self.asynchronous.is_some()
    }

    pub fn requires_wire_runtime(&self) -> bool {
        self.wire_runtime
    }

    pub fn requires_direct_vector_runtime(&self) -> bool {
        self.direct_vector_runtime
    }

    fn failure_statement(
        callback_data: Expression,
        failure: Expression,
        version: JavaVersion,
    ) -> Statement {
        Statement::expression(Expression::static_call(
            TypeName::named(TypeIdentifier::known("BoltFfiCallbackFutures", version)),
            Identifier::known("failure"),
            [callback_data, failure].into_iter().collect(),
        ))
    }
}

impl AsyncHandleMethod {
    pub fn success(&self) -> &Identifier {
        &self.success
    }

    pub fn failure(&self) -> &Identifier {
        &self.failure
    }

    pub fn result(&self) -> Option<&Parameter<ValueType>> {
        self.result.as_ref()
    }

    pub fn completion(&self) -> &[Statement] {
        &self.completion
    }

    fn new(
        completion: &CallbackHandleCompletion,
        returned: &CallReturn,
        version: JavaVersion,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let result = completion.payload().map(|payload| {
            Parameter::new(
                Identifier::known("result"),
                Self::payload_type(payload.value()),
            )
        });
        Ok(Self {
            success: Identifier::parse_for(completion.success_method().as_str(), version)?,
            failure: Identifier::parse_for(completion.failure_method().as_str(), version)?,
            completion: returned.completion_statements(
                result
                    .as_ref()
                    .map(|result| Expression::identifier(result.name().clone())),
                completion.payload().map(|payload| payload.value()),
                version,
                context,
            )?,
            result,
        })
    }

    fn payload_type(payload: CallbackCompletionPayloadValue) -> ValueType {
        match payload {
            CallbackCompletionPayloadValue::Scalar(ty) => ValueType::Primitive(Primitive::from(ty)),
            CallbackCompletionPayloadValue::Option(element) => ValueType::Reference(
                TypeName::array(TypeName::primitive(Primitive::from(element))),
            ),
            CallbackCompletionPayloadValue::Bytes | CallbackCompletionPayloadValue::Record => {
                ValueType::Reference(TypeName::array(TypeName::primitive(Primitive::Byte)))
            }
            CallbackCompletionPayloadValue::CallbackHandle => ValueType::Primitive(Primitive::Long),
        }
    }
}

impl CallbackHandle {
    pub fn new(
        id: CallbackId,
        carrier: native::HandleCarrier,
        presence: HandlePresence,
        version: JavaVersion,
        context: &RenderContext<Native>,
        package: Option<&JavaPackage>,
    ) -> Result<Self> {
        let name = Callback::type_name_for(id, context, version)?;
        let callback = match package {
            Some(package) => package.type_name(name.clone()),
            None => TypeName::named(name.clone()),
        };
        let ty = match presence {
            HandlePresence::Required => callback,
            HandlePresence::Nullable => JavaType::optional(callback, version),
        };
        let bridge_name = TypeIdentifier::parse(format!("{name}Bridge"), version)?;
        let bridge = match package {
            Some(package) => package.type_name(bridge_name),
            None => TypeName::named(bridge_name),
        };
        Ok(Self {
            ty,
            bridge,
            carrier: Primitive::from_handle_carrier(carrier)?,
            presence,
            version,
        })
    }

    pub fn ty(&self) -> &TypeName {
        &self.ty
    }

    pub const fn carrier(&self) -> Primitive {
        self.carrier
    }

    pub fn native_argument(&self, value: Expression) -> Result<Expression> {
        let create = Identifier::known("create");
        let required = Expression::static_call(
            self.bridge.clone(),
            create.clone(),
            [value.clone()].into_iter().collect(),
        );
        match self.presence {
            HandlePresence::Required => Ok(required),
            HandlePresence::Nullable => Ok(value
                .clone()
                .call(Identifier::known("isPresent"), ArgumentList::default())
                .conditional(
                    Expression::static_call(
                        self.bridge.clone(),
                        create,
                        [value.call(Identifier::known("get"), ArgumentList::default())]
                            .into_iter()
                            .collect(),
                    ),
                    Expression::long(0),
                )),
        }
    }

    pub fn value_statements(&self, value: Expression) -> Result<Vec<Statement>> {
        let wrap = |value| {
            Expression::static_call(
                self.bridge.clone(),
                Identifier::known("wrap"),
                [value].into_iter().collect::<ArgumentList>(),
            )
        };
        match self.presence {
            HandlePresence::Required => Ok(vec![Statement::return_value(wrap(value))]),
            HandlePresence::Nullable => {
                let handle = Identifier::known("__boltffi_handle");
                Ok(vec![
                    Statement::value(TypeName::primitive(self.carrier), handle.clone(), value),
                    Statement::return_value(
                        Expression::identifier(handle.clone())
                            .equal(Expression::long(0))
                            .conditional(
                                self.empty(),
                                self.present(wrap(Expression::identifier(handle))),
                            ),
                    ),
                ])
            }
        }
    }

    pub fn value_expression(&self, value: Expression) -> Result<Expression> {
        let wrapped = Expression::static_call(
            self.bridge.clone(),
            Identifier::known("wrap"),
            [value.clone()].into_iter().collect(),
        );
        match self.presence {
            HandlePresence::Required => Ok(wrapped),
            HandlePresence::Nullable => Ok(value
                .equal(Expression::long(0))
                .conditional(self.empty(), self.present(wrapped))),
        }
    }

    fn empty(&self) -> Expression {
        Expression::static_call(
            JavaType::optional_type(self.version),
            Identifier::known("empty"),
            ArgumentList::default(),
        )
    }

    fn present(&self, value: Expression) -> Expression {
        Expression::static_call(
            JavaType::optional_type(self.version),
            Identifier::known("of"),
            [value].into_iter().collect(),
        )
    }
}
