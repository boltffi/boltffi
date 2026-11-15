use boltffi_binding::{
    CallableDecl, ClosureParameter as BindingClosureParameter,
    ClosureReturn as BindingClosureReturn, CustomTypeId, DirectValueType, DirectVectorElementType,
    Direction, ErrorChannel, ForeignBody, HandlePresence, HandleTarget, IntoRust, Native,
    OutOfRust, ParamDecl, ParamPlan, ParamPlanRender, Primitive, ReturnPlan as BindingReturnPlan,
    ReturnPlanRender, Surface, TypeRef, native,
};

use crate::{
    bridge::c::{CBridgeContract, Type as CType},
    core::{Error, RenderContext, Result},
    target::swift::{
        SwiftHost,
        c_abi::{CopiedVector, DirectValue, DirectVector},
        codec::{ArgumentBuffer, Reader, WriteStatement, Writer},
        name_style::{GeneratedLocal, Name},
        render::{
            SwiftType,
            callback::{CallbackHandle, failed, succeeded},
        },
        syntax::{ArgumentList, Expression, Identifier, Statement, TypeName},
    },
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClosureArgument {
    source: Identifier,
    ty: TypeName,
    carrier: TypeName,
    presence: HandlePresence,
    box_binding: Identifier,
    context: Identifier,
    call: Identifier,
    release: Identifier,
    parameters: Vec<ClosureParameter>,
    returns: ClosureReturn,
    error: ClosureError,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ClosureParameter {
    bindings: Vec<ClosureParameterBinding>,
    public_ty: TypeName,
    setup: Vec<Statement>,
    argument: Expression,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ClosureParameterBinding {
    name: Identifier,
    ty: TypeName,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ClosureReturn {
    c_ty: TypeName,
    public_ty: Option<TypeName>,
    conversion: ClosureReturnConversion,
    outcome: Option<TypeName>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum ClosureReturnConversion {
    Void,
    Direct(DirectValue),
    Encoded(EncodedClosureReturn),
    DirectVector(CopiedVector),
    CallbackHandle(CallbackHandle),
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct EncodedClosureReturn {
    result: Identifier,
    buffer: ArgumentBuffer,
    copy: Identifier,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum ClosureError {
    None,
    Encoded(Box<EncodedClosureError>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct EncodedClosureError {
    public_ty: TypeName,
    outcome: TypeName,
    success: Identifier,
    value: Identifier,
    buffer: ArgumentBuffer,
    copy: Identifier,
}

struct ClosureParameterType<'context> {
    binding: Identifier,
    bridge: &'context CBridgeContract,
    context: &'context RenderContext<'context, Native>,
}

struct ClosureReturnType<'context> {
    bridge: &'context CBridgeContract,
    context: &'context RenderContext<'context, Native>,
    outcome: Option<TypeName>,
}

impl ClosureArgument {
    pub fn new(
        source_name: &Name,
        source: Identifier,
        closure: &BindingClosureParameter<Native, IntoRust>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        if !matches!(
            closure.presence(),
            HandlePresence::Required | HandlePresence::Nullable
        ) {
            return Err(SwiftHost::unsupported("closure parameter presence"));
        }
        let callable = closure.invoke();
        let call = bridge
            .closure(closure.signature())
            .ok_or(Error::BrokenBridgeContract {
                bridge: SwiftHost::TARGET,
                invariant: "closure parameter has no C closure group",
            })?;
        let outcome = match call.returns() {
            outcome @ CType::Fallible(_) => Some(SwiftType::c_type(outcome)?),
            _ => None,
        };
        let error = ClosureError::from_channel(
            callable.error().channel(),
            outcome.clone(),
            bridge,
            context,
        )?;
        let parameters = callable
            .params()
            .iter()
            .enumerate()
            .map(|(index, parameter)| {
                ClosureParameter::from_declaration(index, parameter, bridge, context)
            })
            .collect::<Result<Vec<_>>>()?;
        let returns = ClosureReturn::from_callable(callable, outcome, bridge, context)?;
        let ty = Self::closure_type(&parameters, &returns, &error);
        Ok(Self {
            source,
            ty,
            carrier: SwiftType::c_type(call.carrier())?,
            presence: closure.presence(),
            box_binding: source_name.generated("box")?,
            context: source_name.generated("context")?,
            call: source_name.generated("call")?,
            release: source_name.generated("release")?,
            parameters,
            returns,
            error,
        })
    }

    pub fn parameter_ty(&self) -> TypeName {
        match self.presence {
            HandlePresence::Nullable => self.ty.clone().optional_function_pointer(),
            _ => self.ty.clone().escaping(),
        }
    }

    pub fn arguments(&self) -> Vec<Expression> {
        let call = Expression::identifier(self.call.clone());
        let release = Expression::identifier(self.release.clone());
        let (call, release) = match self.presence {
            HandlePresence::Nullable => {
                let present = Expression::not_equal(&self.context, Expression::nil());
                (
                    Expression::conditional(&present, call, Expression::nil()),
                    Expression::conditional(present, release, Expression::nil()),
                )
            }
            _ => (call, release),
        };
        vec![Expression::call(
            &self.carrier,
            [
                Expression::labeled("call", call),
                Expression::labeled("context", Expression::identifier(self.context.clone())),
                Expression::labeled("release", release),
            ]
            .into_iter()
            .collect(),
        )]
    }

    pub fn wrap(&self, body: String, indent: &str) -> String {
        let implementation = match self.presence {
            HandlePresence::Nullable => Expression::new("implementation"),
            _ => Expression::identifier(self.source.clone()),
        };
        let box_value = Expression::call(self.box_type(), [implementation].into_iter().collect());
        let box_value = match self.presence {
            HandlePresence::Nullable => Expression::trailing_closure(
                Expression::member(&self.source, "map"),
                ArgumentList::default(),
                "implementation",
                box_value,
            ),
            _ => box_value,
        };
        let retained_box = match self.presence {
            HandlePresence::Nullable => Expression::new("closureBox"),
            _ => Expression::identifier(self.box_binding.clone()),
        };
        let retained_context = Expression::call(
            Expression::member(
                Expression::call(
                    Expression::member("Unmanaged", "passRetained"),
                    [retained_box].into_iter().collect(),
                ),
                "toOpaque",
            ),
            ArgumentList::default(),
        );
        let retained_context = match self.presence {
            HandlePresence::Nullable => Expression::trailing_closure(
                Expression::member(&self.box_binding, "map"),
                ArgumentList::default(),
                "closureBox",
                retained_context,
            ),
            _ => retained_context,
        };
        [
            Statement::let_value(&self.box_binding, box_value).indented(indent),
            Statement::let_value(&self.context, retained_context).indented(indent),
            self.call_statement(indent),
            self.release_statement(indent),
            body,
        ]
        .join("\n")
    }

    fn box_type(&self) -> TypeName {
        TypeName::new(format!("BoltFFIClosureBox<{}>", self.ty))
    }

    fn closure_type(
        parameters: &[ClosureParameter],
        returns: &ClosureReturn,
        error: &ClosureError,
    ) -> TypeName {
        match error.public_type() {
            Some(error) => TypeName::closure(
                parameters.iter().map(ClosureParameter::public_ty),
                Some(TypeName::result(returns.public_ty(), error.clone())),
            ),
            None => TypeName::closure(
                parameters.iter().map(ClosureParameter::public_ty),
                returns.public_ty.clone(),
            ),
        }
    }

    fn call_statement(&self, indent: &str) -> String {
        let bindings = std::iter::once("context".to_owned())
            .chain(
                self.parameters
                    .iter()
                    .flat_map(ClosureParameter::bindings)
                    .map(ToString::to_string),
            )
            .collect::<Vec<_>>()
            .join(", ");
        [
            format!(
                "{indent}let {}: @convention(c) ({}) -> {} = {{ {} in",
                self.call,
                self.c_parameter_types(),
                self.returns.c_ty,
                bindings
            ),
            self.call_body().indented(&format!("{indent}    ")),
            format!("{indent}}}"),
        ]
        .join("\n")
    }

    fn c_parameter_types(&self) -> String {
        std::iter::once(TypeName::new("UnsafeMutableRawPointer?"))
            .chain(self.parameters.iter().flat_map(ClosureParameter::c_types))
            .map(|ty| ty.to_string())
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn call_body(&self) -> Statement {
        let implementation = Expression::member(
            Expression::call(
                Expression::member(
                    Expression::call(
                        Expression::member(
                            Expression::new(format!("Unmanaged<{}>", self.box_type())),
                            "fromOpaque",
                        ),
                        [Expression::forced("context")].into_iter().collect(),
                    ),
                    "takeUnretainedValue",
                ),
                ArgumentList::default(),
            ),
            "invoke",
        );
        let call = Expression::call(
            implementation,
            self.parameters
                .iter()
                .map(ClosureParameter::argument)
                .collect(),
        );
        Statement::new(
            self.parameters
                .iter()
                .flat_map(ClosureParameter::setup)
                .chain(std::iter::once(self.error.statement(call, &self.returns)))
                .map(|statement| statement.to_string())
                .collect::<Vec<_>>()
                .join("\n"),
        )
    }

    fn release_statement(&self, indent: &str) -> String {
        [
            format!(
                "{indent}let {}: @convention(c) (UnsafeMutableRawPointer?) -> Void = {{ context in",
                self.release
            ),
            format!("{indent}    guard let context = context else {{ return }}"),
            format!(
                "{indent}    Unmanaged<{}>.fromOpaque(context).release()",
                self.box_type()
            ),
            format!("{indent}}}"),
        ]
        .join("\n")
    }
}

impl ClosureParameter {
    fn from_declaration(
        index: usize,
        declaration: &ParamDecl<Native, OutOfRust>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        declaration
            .payload()
            .as_value()
            .ok_or(SwiftHost::unsupported("closure nested closure parameter"))?
            .render_with(&mut ClosureParameterType {
                binding: Identifier::parse(format!("arg{index}"))?,
                bridge,
                context,
            })
    }

    fn public_ty(&self) -> TypeName {
        self.public_ty.clone()
    }

    fn bindings(&self) -> impl Iterator<Item = &Identifier> {
        self.bindings.iter().map(|binding| &binding.name)
    }

    fn c_types(&self) -> impl Iterator<Item = TypeName> + '_ {
        self.bindings.iter().map(|binding| binding.ty.clone())
    }

    fn setup(&self) -> Vec<Statement> {
        self.setup.clone()
    }

    fn argument(&self) -> Expression {
        self.argument.clone()
    }
}

impl ClosureParameterBinding {
    fn new(name: Identifier, ty: TypeName) -> Self {
        Self { name, ty }
    }
}

impl ClosureReturn {
    fn from_callable(
        callable: &CallableDecl<Native, ForeignBody>,
        outcome: Option<TypeName>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        callable
            .returns()
            .plan()
            .render_with(&mut ClosureReturnType {
                bridge,
                context,
                outcome,
            })
    }

    fn statement(&self, call: Expression) -> Statement {
        self.returning_statement(call, |value| value)
    }

    fn returning_statement(
        &self,
        call: Expression,
        wrap: impl FnOnce(Expression) -> Expression,
    ) -> Statement {
        match &self.conversion {
            ClosureReturnConversion::Void => Statement::expression(call),
            ClosureReturnConversion::Direct(direct) => {
                Statement::returns(wrap(direct.c_value(call)))
            }
            ClosureReturnConversion::Encoded(encoded) => encoded.returning_statement(call, wrap),
            ClosureReturnConversion::DirectVector(vector) => vector.returning_statement(call, wrap),
            ClosureReturnConversion::CallbackHandle(handle) => {
                Statement::returns(wrap(handle.c_handle(call)))
            }
        }
    }

    fn success_statement(&self, call: Expression, outcome: &TypeName) -> Statement {
        match &self.conversion {
            ClosureReturnConversion::Void => Statement::new(
                [
                    Statement::expression(call).to_string(),
                    Statement::returns(succeeded(outcome, None)).to_string(),
                ]
                .join("\n"),
            ),
            _ => self.returning_statement(call, |value| succeeded(outcome, Some(value))),
        }
    }

    fn public_ty(&self) -> TypeName {
        self.public_ty.clone().unwrap_or_else(TypeName::void)
    }
}

impl ClosureError {
    fn from_channel(
        channel: ErrorChannel<'_, Native, IntoRust>,
        outcome: Option<TypeName>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        match (channel, outcome) {
            (ErrorChannel::None, None) => Ok(Self::None),
            (
                ErrorChannel::Encoded {
                    ty,
                    codec,
                    shape: native::BufferShape::Buffer,
                },
                Some(outcome),
            ) => EncodedClosureError::new(ty, codec, outcome, bridge, context)
                .map(Box::new)
                .map(Self::Encoded),
            (ErrorChannel::None, Some(_)) | (ErrorChannel::Encoded { .. }, None) => {
                Err(Error::BrokenBridgeContract {
                    bridge: SwiftHost::TARGET,
                    invariant: "closure error channel does not match its C outcome",
                })
            }
            (ErrorChannel::Encoded { .. }, _) => {
                Err(SwiftHost::unsupported("closure encoded error channel"))
            }
        }
    }

    fn public_type(&self) -> Option<&TypeName> {
        match self {
            Self::None => None,
            Self::Encoded(error) => Some(error.public_type()),
        }
    }

    fn statement(&self, call: Expression, returns: &ClosureReturn) -> Statement {
        match self {
            Self::None => returns.statement(call),
            Self::Encoded(error) => error.statement(call, returns),
        }
    }
}

impl EncodedClosureError {
    fn new(
        ty: &TypeRef,
        codec: &<IntoRust as Direction>::Codec,
        outcome: TypeName,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let buffer = ArgumentBuffer::from_parts(
            Identifier::parse("boltffiClosureErrorBytes")?,
            Identifier::parse("boltffiClosureErrorBuffer")?,
            Identifier::parse("boltffiClosureErrorWriter")?,
        );
        let value = Identifier::parse("boltffiClosureError")?;
        let write = codec
            .render_with(&mut Writer::new(
                buffer.writer().clone(),
                Self::error_value(ty, &value)?,
                context,
            ))
            .into_iter()
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .map(WriteStatement::into_statement)
            .collect::<Vec<_>>();
        Ok(Self {
            public_ty: SwiftType::type_ref(ty, context)?,
            outcome,
            success: Identifier::parse("boltffiClosureSuccess")?,
            value,
            buffer: buffer.with_statements(write),
            copy: Identifier::parse(bridge.support().buffer_from_bytes()?.name())?,
        })
    }

    fn public_type(&self) -> &TypeName {
        &self.public_ty
    }

    fn statement(&self, call: Expression, returns: &ClosureReturn) -> Statement {
        Statement::new(format!(
            "switch {call} {{\ncase .success(let {}):\n{}\ncase .failure(let {}):\n{}\n}}",
            self.success_binding(returns),
            returns
                .success_statement(self.success_expression(returns), &self.outcome)
                .indented("    "),
            self.value,
            self.failure_statement().indented("    ")
        ))
    }

    fn failure_statement(&self) -> Statement {
        Statement::new(
            [
                self.buffer.bytes_statement().to_string(),
                self.buffer.returning_scope(
                    Statement::new(
                        Statement::expression(failed(&self.outcome, self.copy_expression()))
                            .indented("    "),
                    ),
                    "",
                    false,
                ),
            ]
            .join("\n"),
        )
    }

    fn success_binding(&self, returns: &ClosureReturn) -> String {
        match returns.public_ty.is_some() {
            true => self.success.to_string(),
            false => "_".to_owned(),
        }
    }

    fn success_expression(&self, returns: &ClosureReturn) -> Expression {
        match returns.public_ty.is_some() {
            true => Expression::identifier(self.success.clone()),
            false => Expression::new("()"),
        }
    }

    fn copy_expression(&self) -> Expression {
        self.buffer.copy_expression(&self.copy)
    }

    fn error_value(ty: &TypeRef, value: &Identifier) -> Result<Expression> {
        match ty {
            TypeRef::String => Ok(Expression::member(value, "message")),
            TypeRef::Record(_) | TypeRef::Enum(_) => Ok(Expression::identifier(value.clone())),
            _ => Err(SwiftHost::unsupported("closure encoded error type")),
        }
    }
}

impl<'plan> ParamPlanRender<'plan, Native, OutOfRust> for ClosureParameterType<'_> {
    type Output = Result<ClosureParameter>;

    fn direct(&mut self, ty: &'plan DirectValueType, _: ()) -> Self::Output {
        self.direct_value(DirectValue::new(ty, self.bridge, self.context)?)
    }

    fn encoded(
        &mut self,
        ty: &'plan TypeRef,
        codec: &'plan <OutOfRust as Direction>::Codec,
        shape: <Native as Surface>::BufferShape,
        _: (),
    ) -> Self::Output {
        if shape != native::BufferShape::Span {
            return Err(SwiftHost::unsupported("encoded closure parameter shape"));
        }
        let span = self.suffixed("span")?;
        let mut reader = Reader::new(self.suffixed("reader")?, self.context);
        let open = reader.over_span(&span);
        let decode = codec.render_with(&mut reader)?.into_expression();
        Ok(ClosureParameter {
            bindings: vec![ClosureParameterBinding::new(span, TypeName::new("FfiSpan"))],
            public_ty: SwiftType::type_ref(ty, self.context)?,
            setup: vec![open],
            argument: decode,
        })
    }

    fn handle(
        &mut self,
        _: &'plan HandleTarget,
        _: <Native as Surface>::HandleCarrier,
        _: HandlePresence,
        _: (),
    ) -> Self::Output {
        Err(SwiftHost::unsupported("handle closure parameter"))
    }

    fn scalar_option(&mut self, primitive: Primitive) -> Self::Output {
        self.direct_value(DirectValue::scalar_option(primitive)?)
    }

    fn direct_vector(
        &mut self,
        element: &'plan DirectVectorElementType,
        _: <Native as Surface>::BufferShape,
        _: (),
    ) -> Self::Output {
        let vector = DirectVector::from_element(element, self.bridge, self.context)?;
        let span = self.suffixed("span")?;
        let received = vector.received_with(
            span.clone(),
            self.suffixed("count")?,
            self.suffixed("value")?,
            self.suffixed("raw")?,
        )?;
        Ok(ClosureParameter {
            bindings: vec![ClosureParameterBinding::new(span, TypeName::new("FfiSpan"))],
            public_ty: vector.ty().clone(),
            setup: received.setup(),
            argument: received.value(),
        })
    }

    fn custom(
        &mut self,
        id: CustomTypeId,
        representation: &'plan ParamPlan<Native, OutOfRust>,
    ) -> Self::Output {
        let parameter = representation.render_with(self)?;
        Ok(ClosureParameter {
            public_ty: SwiftType::type_ref(&TypeRef::Custom(id), self.context)?,
            ..parameter
        })
    }
}

impl ClosureParameterType<'_> {
    fn direct_value(&self, direct: DirectValue) -> Result<ClosureParameter> {
        Ok(ClosureParameter {
            bindings: vec![ClosureParameterBinding::new(
                self.binding.clone(),
                direct.storage_type().clone(),
            )],
            public_ty: direct.api_type().clone(),
            setup: Vec::new(),
            argument: direct.swift_value(Expression::identifier(self.binding.clone())),
        })
    }

    fn suffixed(&self, suffix: &str) -> Result<Identifier> {
        Identifier::parse(format!("{}_{}", self.binding.as_str(), suffix))
    }
}

impl<'plan> ReturnPlanRender<'plan, Native, IntoRust> for ClosureReturnType<'_> {
    type Output = Result<ClosureReturn>;

    fn void(&mut self) -> Self::Output {
        Ok(ClosureReturn {
            c_ty: self.c_return_type(TypeName::void()),
            public_ty: None,
            conversion: ClosureReturnConversion::Void,
            outcome: self.outcome.clone(),
        })
    }

    fn direct(&mut self, ty: &'plan DirectValueType) -> Self::Output {
        self.direct_value(DirectValue::new(ty, self.bridge, self.context)?)
    }

    fn encoded(
        &mut self,
        ty: &'plan TypeRef,
        codec: &'plan <IntoRust as Direction>::Codec,
        shape: <Native as Surface>::BufferShape,
    ) -> Self::Output {
        if shape != native::BufferShape::Buffer {
            return Err(SwiftHost::unsupported("encoded closure return shape"));
        }
        Ok(ClosureReturn {
            c_ty: self.c_return_type(TypeName::new("FfiBuf_u8")),
            public_ty: Some(SwiftType::type_ref(ty, self.context)?),
            conversion: ClosureReturnConversion::Encoded(EncodedClosureReturn::new(
                codec,
                self.bridge,
                self.context,
            )?),
            outcome: self.outcome.clone(),
        })
    }

    fn handle(
        &mut self,
        target: &'plan HandleTarget,
        carrier: <Native as Surface>::HandleCarrier,
        presence: HandlePresence,
    ) -> Self::Output {
        match target {
            HandleTarget::Callback(callback)
                if carrier == native::HandleCarrier::CallbackHandle =>
            {
                let handle = CallbackHandle::new(*callback, presence, self.context)?;
                Ok(ClosureReturn {
                    c_ty: self.c_return_type(TypeName::new("BoltFFICallbackHandle")),
                    public_ty: Some(handle.api_type()),
                    conversion: ClosureReturnConversion::CallbackHandle(handle),
                    outcome: self.outcome.clone(),
                })
            }
            HandleTarget::Callback(_) => {
                Err(SwiftHost::unsupported("callback closure return carrier"))
            }
            _ => Err(SwiftHost::unsupported("handle closure return")),
        }
    }

    fn scalar_option(&mut self, primitive: Primitive) -> Self::Output {
        self.direct_value(DirectValue::scalar_option(primitive)?)
    }

    fn direct_vector(&mut self, element: &'plan DirectVectorElementType) -> Self::Output {
        let vector = DirectVector::from_element(element, self.bridge, self.context)?;
        Ok(ClosureReturn {
            c_ty: self.c_return_type(TypeName::new("FfiBuf_u8")),
            public_ty: Some(vector.ty().clone()),
            conversion: ClosureReturnConversion::DirectVector(vector.copied(
                GeneratedLocal::ReturnBuffer.identifier()?,
                Identifier::parse(self.bridge.support().buffer_from_bytes()?.name())?,
            )?),
            outcome: self.outcome.clone(),
        })
    }

    fn closure(&mut self, _: &'plan BindingClosureReturn<Native, IntoRust>) -> Self::Output {
        Err(SwiftHost::unsupported("closure return from closure"))
    }

    fn custom(
        &mut self,
        id: CustomTypeId,
        representation: &'plan BindingReturnPlan<Native, IntoRust>,
    ) -> Self::Output {
        let returned = representation.render_with(self)?;
        Ok(ClosureReturn {
            public_ty: Some(SwiftType::type_ref(&TypeRef::Custom(id), self.context)?),
            ..returned
        })
    }
}

impl EncodedClosureReturn {
    fn new(
        codec: &<IntoRust as Direction>::Codec,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let result = Identifier::parse("boltffiClosureResult")?;
        let buffer = ArgumentBuffer::from_parts(
            Identifier::parse("boltffiClosureResultBytes")?,
            Identifier::parse("boltffiClosureResultBuffer")?,
            Identifier::parse("boltffiClosureResultWriter")?,
        );
        let write = codec
            .render_with(&mut Writer::new(
                buffer.writer().clone(),
                Expression::identifier(result.clone()),
                context,
            ))
            .into_iter()
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .map(WriteStatement::into_statement)
            .collect::<Vec<_>>();
        Ok(Self {
            result,
            buffer: buffer.with_statements(write),
            copy: Identifier::parse(bridge.support().buffer_from_bytes()?.name())?,
        })
    }

    fn returning_statement(
        &self,
        call: Expression,
        wrap: impl FnOnce(Expression) -> Expression,
    ) -> Statement {
        Statement::new(
            [
                Statement::let_value(&self.result, call).to_string(),
                self.buffer.bytes_statement().to_string(),
                self.buffer.returning_scope(
                    Statement::new(
                        Statement::expression(wrap(self.copy_expression())).indented("    "),
                    ),
                    "",
                    false,
                ),
            ]
            .join("\n"),
        )
    }

    fn copy_expression(&self) -> Expression {
        self.buffer.copy_expression(&self.copy)
    }
}

impl ClosureReturnType<'_> {
    fn direct_value(&self, direct: DirectValue) -> Result<ClosureReturn> {
        Ok(ClosureReturn {
            c_ty: self.c_return_type(direct.storage_type().clone()),
            public_ty: Some(direct.api_type().clone()),
            outcome: self.outcome.clone(),
            conversion: ClosureReturnConversion::Direct(direct),
        })
    }

    fn c_return_type(&self, success: TypeName) -> TypeName {
        self.outcome.clone().unwrap_or(success)
    }
}
