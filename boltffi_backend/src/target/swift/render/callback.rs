use std::collections::BTreeSet;

use askama::Template;
use boltffi_binding::{
    Bindings, Body, CallbackDecl, CallbackId, CallbackLocalMethodDecl, CallbackProtocolIntrospect,
    Crossing, DirectValueType, DirectVectorElementType, Encoded, HandlePresence, HandleTarget,
    MethodDecl, Native, Param, Primitive, Signature, TypeRef, VTableSlot, WritePlan, native,
};

use crate::{
    bridge::c::{self as c, CBridgeContract, CallbackSlot, ParameterKind, Type as CType},
    core::{Emitted, Error, RenderContext, Result},
    target::swift::{
        SwiftHost,
        c_abi::{CopiedVector, DirectValue, DirectVector, ReturnedVector},
        codec::{ArgumentBuffer, ReadExpression, Reader, WriteStatement, Writer},
        name_style::{GeneratedLocal, Name},
        render::{
            Documentation, SwiftType,
            class::ClassHandle,
            function::{self, AssociatedFunction},
        },
        syntax::{ArgumentList, Expression, Identifier, ParameterList, Statement, TypeName},
    },
};

#[derive(Template)]
#[template(path = "target/swift/callback.swift", escape = "none")]
struct CallbackTemplate<'callback> {
    callback: &'callback Callback,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Callback {
    documentation: Documentation,
    name: TypeName,
    wrapper: TypeName,
    proxy: TypeName,
    bridge: TypeName,
    bridgeable: TypeName,
    vtable: Identifier,
    vtable_type: TypeName,
    register: Identifier,
    create_handle: Identifier,
    methods: Vec<Method>,
    requires_wire_runtime: bool,
    proxy_required: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CallbackHandle {
    ty: TypeName,
    bridge: TypeName,
    presence: CallbackPresence,
    optional_callback: Identifier,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CallbackPresence {
    Required,
    Nullable,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Method {
    name: Identifier,
    slot: Identifier,
    wrapper: TypeName,
    vtable: TypeName,
    execution: MethodExecution,
    parameters: Vec<Parameter>,
    returns: Return,
    error: CallbackError,
    requires_wire_runtime: bool,
    proxy_body: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum MethodExecution {
    Synchronous,
    Asynchronous(AsyncCompletion),
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct AsyncCompletion {
    callback: Identifier,
    context: Identifier,
    payload: Option<CType>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Parameter {
    owns_class: bool,
    name: Identifier,
    ty: TypeName,
    bindings: Vec<ParameterBinding>,
    setup: Vec<Statement>,
    argument: Expression,
    requires_wire_runtime: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParameterBinding {
    name: Identifier,
    ty: TypeName,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Return {
    ty: Option<TypeName>,
    conversion: ReturnConversion,
    result: Identifier,
    fallible: Option<TypeName>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum ReturnConversion {
    Void,
    Direct(DirectReturn),
    Encoded(EncodedReturn),
    DirectVector(DirectVectorReturn),
    CallbackHandle(CallbackHandle),
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct DirectReturn {
    value: DirectValue,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct DirectVectorReturn {
    copied: CopiedVector,
    returned: ReturnedVector,
    free: Identifier,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct EncodedReturn {
    result: Identifier,
    buffer: ArgumentBuffer,
    copy: Identifier,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ErrorDelivery {
    Throws,
    Result,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CallbackError {
    None,
    Encoded(Box<EncodedCallbackError>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EncodedCallbackError {
    buffer: ArgumentBuffer,
    copy: Identifier,
    catching: Catching,
    outcome: TypeName,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Catching {
    Throws {
        typed_error: Option<TypeName>,
    },
    Result {
        error_ty: TypeName,
        success: Identifier,
        value: Identifier,
    },
}

pub enum ParameterSource<'context> {
    Slot(&'context c::Parameter),
    Indexed(usize),
}

struct ParameterPlan<'context, 'bindings> {
    source_name: Name,
    name: Identifier,
    source: ParameterSource<'context>,
    bridge: &'context CBridgeContract,
    context: &'context RenderContext<'bindings, Native>,
}

struct ReturnPlan<'context, 'bindings> {
    bridge: &'context CBridgeContract,
    fallible: Option<TypeName>,
    delivery: ErrorDelivery,
    context: &'context RenderContext<'bindings, Native>,
}

struct ProxySupport<'context, 'bindings> {
    context: &'context RenderContext<'bindings, Native>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct ProxyRequirements {
    callbacks: BTreeSet<CallbackId>,
}

impl Callback {
    pub fn from_declaration(
        declaration: &CallbackDecl<Native>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let c_callback =
            bridge
                .source_callback(declaration.id())
                .ok_or(Error::BrokenBridgeContract {
                    bridge: SwiftHost::TARGET,
                    invariant: "missing C callback protocol for Swift callback",
                })?;
        let source_methods = declaration.protocol().vtable().methods();
        if source_methods.len() != c_callback.methods().len() {
            return Err(Error::BrokenBridgeContract {
                bridge: SwiftHost::TARGET,
                invariant: "callback method count does not match C callback protocol",
            });
        }
        let name = Name::new(declaration.name());
        let type_name = name.type_name();
        let wrapper = TypeName::new(format!("{type_name}Wrapper"));
        let vtable_type = TypeName::new(c_callback.vtable().name());
        let proxy_required = ProxyRequirements::from_context(context).contains(declaration.id());
        let local_methods = declaration
            .local_protocol()
            .map_or(&[][..], |protocol| protocol.methods());
        let methods = source_methods
            .iter()
            .zip(c_callback.methods())
            .map(|(source, slot)| {
                let proxied = proxy_required
                    .then(|| local_methods.iter().find(|local| local.id() == source.id()))
                    .map(|local| {
                        local.ok_or(SwiftHost::unsupported(
                            "callback proxy without a Rust implementation",
                        ))
                    })
                    .transpose()?;
                Method::from_declaration(
                    source,
                    slot,
                    wrapper.clone(),
                    vtable_type.clone(),
                    bridge,
                    context,
                    proxied,
                )
            })
            .collect::<Result<Vec<_>>>()?;
        let requires_wire_runtime = methods.iter().any(Method::requires_wire_runtime);
        Ok(Self {
            documentation: Documentation::new(declaration.meta().doc(), ""),
            wrapper: wrapper.clone(),
            proxy: TypeName::new(format!("{type_name}Proxy")),
            bridge: TypeName::new(format!("{type_name}Bridge")),
            bridgeable: TypeName::new(format!("{type_name}Bridgeable")),
            vtable: name.generated("vtable")?,
            vtable_type,
            register: Identifier::parse(c_callback.register().name())?,
            create_handle: Identifier::parse(c_callback.create_handle().name())?,
            methods,
            requires_wire_runtime,
            proxy_required,
            name: type_name,
        })
    }

    pub fn render(&self) -> Result<Emitted> {
        let mut source = CallbackTemplate { callback: self }.render()?;
        source.push_str("\n\n");
        let emitted = Emitted::primary(source);
        let emitted = match self.requires_wire_runtime {
            true => emitted.with_aux(AssociatedFunction::wire_helper()?),
            false => emitted,
        };
        Ok(emitted)
    }

    fn documentation(&self) -> &Documentation {
        &self.documentation
    }

    fn name(&self) -> &TypeName {
        &self.name
    }

    fn wrapper(&self) -> &TypeName {
        &self.wrapper
    }

    fn proxy(&self) -> &TypeName {
        &self.proxy
    }

    fn bridge(&self) -> &TypeName {
        &self.bridge
    }

    fn bridgeable(&self) -> &TypeName {
        &self.bridgeable
    }

    fn vtable(&self) -> &Identifier {
        &self.vtable
    }

    fn vtable_type(&self) -> &TypeName {
        &self.vtable_type
    }

    fn register(&self) -> &Identifier {
        &self.register
    }

    fn create_handle(&self) -> &Identifier {
        &self.create_handle
    }

    fn methods(&self) -> &[Method] {
        &self.methods
    }

    fn proxy_required(&self) -> bool {
        self.proxy_required
    }
}

impl CallbackHandle {
    pub fn new(
        callback: CallbackId,
        presence: HandlePresence,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let ty = SwiftType::callback(callback, context)?;
        let presence = CallbackPresence::new(presence)?;
        Ok(Self {
            bridge: TypeName::new(format!("{ty}Bridge")),
            ty,
            presence,
            optional_callback: Identifier::parse("boltffiCallback")?,
        })
    }

    pub fn from_rust_handle(
        callback: CallbackId,
        presence: HandlePresence,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        Self::validate_proxy(callback, context)?;
        Self::new(callback, presence, context)
    }

    pub fn api_type(&self) -> TypeName {
        match self.presence {
            CallbackPresence::Required => self.ty.clone(),
            CallbackPresence::Nullable => self.ty.clone().optional(),
        }
    }

    pub fn c_handle(&self, value: Expression) -> Expression {
        match self.presence {
            CallbackPresence::Required | CallbackPresence::Nullable => self.create(value),
        }
    }

    pub fn wrap(&self, handle: Expression) -> Expression {
        let wrapped = Expression::call(
            Expression::member(&self.bridge, "wrap"),
            [handle.clone()].into_iter().collect::<ArgumentList>(),
        );
        match self.presence {
            CallbackPresence::Required => wrapped,
            CallbackPresence::Nullable => Expression::conditional(
                Expression::equal(Expression::member(&handle, "handle"), "0"),
                Expression::nil(),
                wrapped,
            ),
        }
    }

    pub fn body(&self, handle: Expression, indent: &str) -> Result<String> {
        match self.presence {
            CallbackPresence::Required => {
                Ok(Statement::returns(self.wrap(handle)).indented(indent))
            }
            CallbackPresence::Nullable => {
                let binding = GeneratedLocal::ReturnHandle.identifier()?;
                let value = Expression::identifier(binding.clone());
                Ok([
                    Statement::let_value(&binding, handle).indented(indent),
                    Statement::returns(self.wrap(value)).indented(indent),
                ]
                .join("\n"))
            }
        }
    }

    fn create(&self, value: Expression) -> Expression {
        match self.presence {
            CallbackPresence::Required => Expression::call(
                Expression::member(&self.bridge, "create"),
                [value].into_iter().collect::<ArgumentList>(),
            ),
            CallbackPresence::Nullable => {
                let callback = self.optional_callback.clone();
                Expression::nil_coalescing(
                    Expression::map(
                        value,
                        callback.clone(),
                        Expression::call(
                            Expression::member(&self.bridge, "create"),
                            [Expression::identifier(callback)]
                                .into_iter()
                                .collect::<ArgumentList>(),
                        ),
                    ),
                    Self::empty(),
                )
            }
        }
    }

    fn empty() -> Expression {
        Expression::call(
            "BoltFFICallbackHandle",
            [
                Expression::labeled("handle", "0"),
                Expression::labeled("vtable", Expression::nil()),
            ]
            .into_iter()
            .collect::<ArgumentList>(),
        )
    }

    fn validate_proxy(callback: CallbackId, context: &RenderContext<Native>) -> Result<()> {
        let declaration = context
            .callback(callback)
            .ok_or(Error::BrokenBridgeContract {
                bridge: SwiftHost::TARGET,
                invariant: "missing callback type for Swift callback handle",
            })?;
        declaration
            .protocol()
            .vtable()
            .methods()
            .iter()
            .try_for_each(|method| Method::validate_proxy(method, context))
    }
}

impl CallbackPresence {
    fn new(presence: HandlePresence) -> Result<Self> {
        match presence {
            HandlePresence::Required => Ok(Self::Required),
            HandlePresence::Nullable => Ok(Self::Nullable),
        }
    }
}

impl ProxyRequirements {
    fn from_context(context: &RenderContext<Native>) -> Self {
        let mut requirements = Self::default();
        requirements.collect(context.bindings());
        requirements.collect_required_proxy_returns(context);
        requirements
    }

    fn contains(&self, callback: CallbackId) -> bool {
        self.callbacks.contains(&callback)
    }

    fn collect(&mut self, bindings: &Bindings<Native>) {
        bindings.decls().iter().for_each(|declaration| {
            declaration
                .exported_callables()
                .for_each(|callable| self.collect_signature(callable));
            declaration
                .imported_callables()
                .for_each(|callable| self.collect_params(callable));
        });
    }

    fn collect_required_proxy_returns(&mut self, context: &RenderContext<Native>) {
        let mut collected = None;
        while collected != Some(self.callbacks.len()) {
            collected = Some(self.callbacks.len());
            self.callbacks
                .iter()
                .copied()
                .collect::<Vec<_>>()
                .into_iter()
                .filter_map(|callback| context.callback(callback))
                .flat_map(|callback| callback.protocol().method_callables())
                .for_each(|callable| self.collect_returns(callable));
        }
    }

    fn collect_signature(&mut self, signature: &Signature<Native>) {
        self.collect_params(signature);
        self.collect_returns(signature);
    }

    fn collect_params(&mut self, signature: &Signature<Native>) {
        signature
            .params()
            .iter()
            .map(Param::crossing)
            .filter(|crossing| signature.body() == Body::Foreign || crossing.as_closure().is_some())
            .for_each(|crossing| self.collect_crossing(crossing));
    }

    fn collect_returns(&mut self, signature: &Signature<Native>) {
        signature
            .returns()
            .into_iter()
            .for_each(|crossing| self.collect_crossing(crossing));
    }

    fn collect_crossing(&mut self, crossing: &Crossing<Native>) {
        match crossing {
            Crossing::Handle {
                target: HandleTarget::Callback(callback),
                ..
            } => {
                self.callbacks.insert(*callback);
            }
            Crossing::Closure(closure) => self.collect_signature(closure.invoke()),
            Crossing::Custom { representation, .. } => self.collect_crossing(representation),
            _ => {}
        }
    }
}

impl Method {
    fn from_declaration(
        source: &MethodDecl<Native, VTableSlot>,
        slot: &CallbackSlot,
        wrapper: TypeName,
        vtable: TypeName,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
        proxied: Option<&CallbackLocalMethodDecl<Native>>,
    ) -> Result<Self> {
        let execution = MethodExecution::from_declaration(source, slot)?;
        let outcome = execution.outcome(slot)?;
        let error = CallbackError::from_error(
            source.callable().error(),
            outcome.clone(),
            ErrorDelivery::Throws,
            bridge,
            context,
        )?;
        let parameters = source
            .callable()
            .params()
            .iter()
            .zip(slot.params())
            .map(|(parameter, c_parameter)| {
                Parameter::from_declaration(
                    parameter,
                    ParameterSource::Slot(c_parameter),
                    bridge,
                    context,
                )
            })
            .collect::<Result<Vec<_>>>()?;
        let returns = Return::lowered(
            source.callable().returns(),
            outcome,
            ErrorDelivery::Throws,
            bridge,
            context,
        )?;
        let requires_wire_runtime = parameters.iter().any(Parameter::requires_wire_runtime)
            || returns.requires_wire_runtime()
            || error.requires_wire_runtime();
        let proxy_body = proxied
            .map(|local| {
                Self::validate_proxy(source, context)?;
                let guard = format!(
                    "        guard let vtable = self.handle.vtable?.assumingMemoryBound(to: {vtable}.self),\n              let invoke = vtable.pointee.{slot} else {{\n            fatalError(\"missing callback vtable entry\")\n        }}",
                    slot = slot.name(),
                );
                function::Invocation::proxy(local.callable(), bridge, context)
                    .map(|body| format!("{guard}\n{body}"))
            })
            .transpose()?
            .unwrap_or_default();
        Ok(Self {
            name: Name::new(source.name()).function()?,
            slot: Identifier::parse(slot.name().as_str())?,
            wrapper,
            vtable,
            execution,
            parameters,
            returns,
            error,
            requires_wire_runtime,
            proxy_body,
        })
    }

    fn name(&self) -> &Identifier {
        &self.name
    }

    fn slot(&self) -> &Identifier {
        &self.slot
    }

    fn parameters(&self) -> &[Parameter] {
        &self.parameters
    }

    fn parameter_list(&self) -> String {
        ParameterList::new(self.parameters.iter().map(Parameter::signature))
            .render("        ", "    ")
    }

    fn completion_bindings(&self) -> Vec<Identifier> {
        self.execution.bindings()
    }

    fn return_signature(&self) -> String {
        self.returns
            .signature(self.error.fallible(), self.execution.asynchronous())
    }

    fn requires_wire_runtime(&self) -> bool {
        self.requires_wire_runtime
    }

    fn proxy_body(&self) -> &str {
        &self.proxy_body
    }

    fn validate_proxy(
        source: &MethodDecl<Native, VTableSlot>,
        context: &RenderContext<Native>,
    ) -> Result<()> {
        if source.callable().is_async() {
            return Err(SwiftHost::unsupported("async callback proxy method"));
        }
        if source.callable().error().is_some() {
            return Err(SwiftHost::unsupported("fallible callback proxy method"));
        }
        let support = ProxySupport { context };
        source
            .callable()
            .params()
            .iter()
            .try_for_each(|parameter| support.parameter(parameter.crossing()))?;
        support.returns(source.callable().returns())
    }

    fn body(&self) -> String {
        let call = Expression::call(
            Expression::member("wrapper.impl", &self.name),
            self.parameters
                .iter()
                .map(Parameter::call_argument)
                .collect::<ArgumentList>(),
        );
        let invalid_handle = self.execution.invalid_handle_statement(&self.returns);
        let body = [
            self.parameters
                .iter()
                .filter(|parameter| parameter.owns_class)
                .flat_map(Parameter::setup)
                .map(|statement| statement.indented("            "))
                .collect::<Vec<_>>()
                .join("\n"),
            format!("            guard handle != 0 else {{ {invalid_handle} }}"),
            format!(
                "            let wrapper = Unmanaged<{}>.fromOpaque(UnsafeRawPointer(bitPattern: UInt(handle))!).takeUnretainedValue()",
                self.wrapper
            ),
            self.parameters
                .iter()
                .filter(|parameter| !parameter.owns_class)
                .flat_map(Parameter::setup)
                .map(|statement| statement.indented("            "))
                .collect::<Vec<_>>()
                .join("\n"),
            self.execution
                .statement(call, &self.returns, &self.error)
                .indented("            "),
        ];
        body.into_iter()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

impl Parameter {
    pub fn from_declaration(
        declaration: &Param<Native>,
        source: ParameterSource,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let source_name = Name::new(declaration.name());
        let name = source_name.parameter()?;
        ParameterPlan {
            source_name,
            name,
            source,
            bridge,
            context,
        }
        .crossing(declaration.crossing())
    }

    fn signature(&self) -> String {
        format!("{}: {}", self.name, self.ty)
    }

    fn bindings(&self) -> &[ParameterBinding] {
        &self.bindings
    }

    pub fn setup(&self) -> Vec<Statement> {
        self.setup.clone()
    }

    pub fn public_type(&self) -> &TypeName {
        &self.ty
    }

    pub fn value(&self) -> Expression {
        self.argument.clone()
    }

    pub fn closure_bindings(&self) -> impl Iterator<Item = (&Identifier, &TypeName)> {
        self.bindings
            .iter()
            .map(|binding| (&binding.name, &binding.ty))
    }

    fn call_argument(&self) -> Expression {
        Expression::labeled(&self.name, &self.argument)
    }

    fn requires_wire_runtime(&self) -> bool {
        self.requires_wire_runtime
    }
}

impl MethodExecution {
    fn from_declaration(
        source: &MethodDecl<Native, VTableSlot>,
        slot: &CallbackSlot,
    ) -> Result<Self> {
        match source.callable().is_async() {
            false => Ok(Self::Synchronous),
            true => AsyncCompletion::from_slot(slot).map(Self::Asynchronous),
        }
    }

    fn asynchronous(&self) -> bool {
        matches!(self, Self::Asynchronous(_))
    }

    fn bindings(&self) -> Vec<Identifier> {
        match self {
            Self::Synchronous => Vec::new(),
            Self::Asynchronous(completion) => completion.bindings(),
        }
    }

    fn outcome(&self, slot: &CallbackSlot) -> Result<Option<TypeName>> {
        let carried = match self {
            Self::Synchronous => Some(slot.returns()),
            Self::Asynchronous(completion) => completion.payload.as_ref(),
        };
        match carried {
            Some(outcome @ CType::Fallible(_)) => SwiftType::c_type(outcome).map(Some),
            _ => Ok(None),
        }
    }

    fn invalid_handle_statement(&self, returns: &Return) -> Statement {
        match self {
            Self::Synchronous => Statement::expression("fatalError(\"invalid callback handle\")"),
            Self::Asynchronous(completion) => {
                Statement::new(format!("{}; return", completion.failure_statement(returns)))
            }
        }
    }

    fn statement(&self, call: Expression, returns: &Return, error: &CallbackError) -> Statement {
        match self {
            Self::Synchronous => error.statement(call, returns),
            Self::Asynchronous(completion) => Statement::new(format!(
                "_Concurrency.Task {{\n{}\n}}",
                error
                    .async_statement(call, returns, completion)
                    .indented("    ")
            )),
        }
    }
}

impl AsyncCompletion {
    fn from_slot(slot: &CallbackSlot) -> Result<Self> {
        let Some(ParameterKind::CallbackCompletion { payload }) =
            slot.completion().map(c::Parameter::kind)
        else {
            return Err(Error::BrokenBridgeContract {
                bridge: SwiftHost::TARGET,
                invariant: "async callback method has no completion parameter group",
            });
        };
        Ok(Self {
            callback: Identifier::parse("completion")?,
            context: Identifier::parse("completionContext")?,
            payload: payload.clone(),
        })
    }

    fn bindings(&self) -> Vec<Identifier> {
        vec![self.callback.clone(), self.context.clone()]
    }

    fn success_statement(&self, payload: Option<Expression>) -> Statement {
        Statement::expression(self.call(Self::success_status(), payload))
    }

    fn failure_statement(&self, returns: &Return) -> Statement {
        let status = match returns.fallible {
            Some(_) => Self::success_status(),
            None => Self::failure_status(),
        };
        Statement::expression(self.call(status, returns.default_payload()))
    }

    fn call(&self, status: Expression, payload: Option<Expression>) -> Expression {
        Expression::optional_call(
            &self.callback,
            std::iter::once(Expression::identifier(self.context.clone()))
                .chain(std::iter::once(status))
                .chain(payload)
                .collect::<ArgumentList>(),
        )
    }

    fn success_status() -> Expression {
        Self::status(0)
    }

    fn failure_status() -> Expression {
        Self::status(1)
    }

    fn status(code: i32) -> Expression {
        Expression::call(
            "FfiStatus",
            [Expression::labeled("code", code)]
                .into_iter()
                .collect::<ArgumentList>(),
        )
    }
}

impl ErrorDelivery {
    fn result_local(self) -> GeneratedLocal {
        match self {
            Self::Throws => GeneratedLocal::ReturnBuffer,
            Self::Result => GeneratedLocal::ClosureResult,
        }
    }

    fn error_local(self) -> GeneratedLocal {
        match self {
            Self::Throws => GeneratedLocal::ErrorBuffer,
            Self::Result => GeneratedLocal::ClosureError,
        }
    }
}

impl Return {
    pub fn lowered(
        returns: Option<&Crossing<Native>>,
        fallible: Option<TypeName>,
        delivery: ErrorDelivery,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        ReturnPlan {
            bridge,
            fallible,
            delivery,
            context,
        }
        .returns(returns)
    }

    pub fn public_type(&self) -> Option<&TypeName> {
        self.ty.as_ref()
    }

    pub fn c_type(&self) -> TypeName {
        match (&self.fallible, &self.conversion) {
            (Some(outcome), _) => outcome.clone(),
            (None, ReturnConversion::Void) => TypeName::void(),
            (None, ReturnConversion::Direct(direct)) => direct.value.storage_type().clone(),
            (None, ReturnConversion::Encoded(_) | ReturnConversion::DirectVector(_)) => {
                TypeName::new("FfiBuf_u8")
            }
            (None, ReturnConversion::CallbackHandle(_)) => TypeName::new("BoltFFICallbackHandle"),
        }
    }

    fn signature(&self, fallible: bool, asynchronous: bool) -> String {
        match (&self.ty, fallible, asynchronous) {
            (Some(ty), true, true) => format!(" async throws -> {ty}"),
            (Some(ty), false, true) => format!(" async -> {ty}"),
            (Some(ty), true, false) => format!(" throws -> {ty}"),
            (Some(ty), false, false) => format!(" -> {ty}"),
            (None, true, true) => " async throws".to_owned(),
            (None, false, true) => " async".to_owned(),
            (None, true, false) => " throws".to_owned(),
            (None, false, false) => String::new(),
        }
    }

    pub fn statement(&self, call: Expression) -> Statement {
        self.returning_statement(call, |value| value)
    }

    fn returning_statement(
        &self,
        call: Expression,
        wrap: impl FnOnce(Expression) -> Expression,
    ) -> Statement {
        match &self.conversion {
            ReturnConversion::Void => Statement::expression(call),
            ReturnConversion::Direct(direct) => Statement::returns(wrap(direct.c_value(call))),
            ReturnConversion::Encoded(encoded) => encoded.returning_statement(call, wrap),
            ReturnConversion::DirectVector(vector) => vector.returning_statement(call, wrap),
            ReturnConversion::CallbackHandle(handle) => {
                Statement::returns(wrap(handle.create(call)))
            }
        }
    }

    fn consume_statement(
        &self,
        call: Expression,
        consume: impl FnOnce(Option<Expression>) -> Statement,
    ) -> Statement {
        let result = Expression::identifier(self.result.clone());
        let value = match &self.conversion {
            ReturnConversion::Void => {
                return Statement::new(
                    [
                        Statement::expression(call).to_string(),
                        consume(None).to_string(),
                    ]
                    .join("\n"),
                );
            }
            ReturnConversion::Encoded(encoded) => {
                return encoded.consume_statement(call, |value| consume(Some(value)));
            }
            ReturnConversion::DirectVector(vector) => {
                return vector.consume_statement(call, |value| consume(Some(value)));
            }
            ReturnConversion::Direct(direct) => direct.c_value(result),
            ReturnConversion::CallbackHandle(handle) => handle.create(result),
        };
        Statement::new(
            [
                Statement::let_value(&self.result, call).to_string(),
                consume(Some(value)).to_string(),
            ]
            .join("\n"),
        )
    }

    fn requires_wire_runtime(&self) -> bool {
        matches!(self.conversion, ReturnConversion::Encoded(_))
    }

    fn success_statement(&self, call: Expression, fallible: &TypeName) -> Statement {
        match &self.conversion {
            ReturnConversion::Void => Statement::new(
                [
                    Statement::expression(call).to_string(),
                    Statement::returns(succeeded(fallible, None)).to_string(),
                ]
                .join("\n"),
            ),
            _ => self.returning_statement(call, |value| succeeded(fallible, Some(value))),
        }
    }

    fn completion_success_statement(
        &self,
        call: Expression,
        completion: &AsyncCompletion,
    ) -> Statement {
        self.consume_statement(call, |value| {
            completion.success_statement(match &self.fallible {
                Some(fallible) => Some(succeeded(fallible, value)),
                None => value,
            })
        })
    }

    fn default_payload(&self) -> Option<Expression> {
        if let Some(fallible) = &self.fallible {
            return Some(failed(
                fallible,
                Expression::new("boltffi_callback_error(nil, 0)"),
            ));
        }
        match &self.conversion {
            ReturnConversion::Void => None,
            ReturnConversion::Direct(direct) => Some(direct.default_storage_value()),
            ReturnConversion::Encoded(_) | ReturnConversion::DirectVector(_) => {
                Some(Expression::call("FfiBuf_u8", ArgumentList::default()))
            }
            ReturnConversion::CallbackHandle(_) => Some(CallbackHandle::empty()),
        }
    }
}

impl CallbackError {
    pub fn from_error(
        error: Option<&Encoded<Native>>,
        outcome: Option<TypeName>,
        delivery: ErrorDelivery,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        match (error, outcome) {
            (None, None) => Ok(Self::None),
            (None, Some(_)) => Err(Error::BrokenBridgeContract {
                bridge: SwiftHost::TARGET,
                invariant: "infallible upcall carries an outcome",
            }),
            (Some(encoded), Some(outcome)) if encoded.shape() == native::BufferShape::Buffer => {
                EncodedCallbackError::new(
                    encoded.ty(),
                    encoded.write(),
                    outcome,
                    delivery,
                    bridge,
                    context,
                )
                .map(|error| Self::Encoded(Box::new(error)))
            }
            (Some(_), None) => Err(Error::BrokenBridgeContract {
                bridge: SwiftHost::TARGET,
                invariant: "fallible upcall does not carry an outcome",
            }),
            (Some(_), _) => Err(SwiftHost::unsupported("encoded error channel")),
        }
    }

    pub fn public_type(&self) -> Option<&TypeName> {
        match self {
            Self::Encoded(error) => match &error.catching {
                Catching::Result { error_ty, .. } => Some(error_ty),
                Catching::Throws { .. } => None,
            },
            Self::None => None,
        }
    }

    fn fallible(&self) -> bool {
        !matches!(self, Self::None)
    }

    fn requires_wire_runtime(&self) -> bool {
        matches!(self, Self::Encoded(_))
    }

    pub fn statement(&self, call: Expression, returns: &Return) -> Statement {
        match self {
            Self::None => returns.statement(call),
            Self::Encoded(error) => error.statement(call, returns),
        }
    }

    fn async_statement(
        &self,
        call: Expression,
        returns: &Return,
        completion: &AsyncCompletion,
    ) -> Statement {
        match self {
            Self::None => {
                returns.completion_success_statement(Expression::awaiting(call), completion)
            }
            Self::Encoded(error) => error.async_statement(
                Expression::trying(Expression::awaiting(call)),
                returns,
                completion,
            ),
        }
    }
}

impl EncodedCallbackError {
    fn new(
        ty: &TypeRef,
        codec: &WritePlan,
        outcome: TypeName,
        delivery: ErrorDelivery,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let buffer = Self::buffer(delivery)?;
        let (error_value, catching) = Self::error_value(ty, delivery, context)?;
        let write = codec
            .render_with(&mut Writer::new(
                buffer.writer().clone(),
                error_value,
                context,
            ))
            .into_iter()
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .map(WriteStatement::into_statement)
            .collect::<Vec<_>>();
        Ok(Self {
            buffer: buffer.with_statements(write),
            copy: Identifier::parse(bridge.support().buffer_from_bytes()?.name())?,
            catching,
            outcome,
        })
    }

    fn statement(&self, call: Expression, returns: &Return) -> Statement {
        match &self.catching {
            Catching::Throws { .. } => Statement::new(format!(
                "do {{\n{}\n}} {}",
                returns
                    .success_statement(Expression::trying(call), &self.outcome)
                    .indented("    "),
                self.catch_handlers(self.catch_statement(), self.unexpected_catch_statement())
            )),
            Catching::Result { success, value, .. } => {
                let (binding, success) = match returns.public_type() {
                    Some(_) => (success.to_string(), Expression::identifier(success.clone())),
                    None => ("_".to_owned(), Expression::new("()")),
                };
                Statement::new(format!(
                    "switch {call} {{\ncase .success(let {binding}):\n{}\ncase .failure(let {value}):\n{}\n}}",
                    returns
                        .success_statement(success, &self.outcome)
                        .indented("    "),
                    self.catch_statement().indented("    ")
                ))
            }
        }
    }

    fn catch_statement(&self) -> Statement {
        self.returning_payload_statement(self.buffer.bytes_statement())
    }

    fn async_statement(
        &self,
        call: Expression,
        returns: &Return,
        completion: &AsyncCompletion,
    ) -> Statement {
        Statement::new(format!(
            "do {{\n{}\n}} {}",
            returns
                .completion_success_statement(call, completion)
                .indented("    "),
            self.catch_handlers(
                self.completion_statement(completion),
                self.unexpected_completion_statement(completion),
            )
        ))
    }

    /// Renders a typed catch before the fallback catch when the declared error is a record or enum.
    fn catch_handlers(&self, declared: Statement, unexpected: Statement) -> String {
        match &self.catching {
            Catching::Throws {
                typed_error: Some(typed_error),
            } => format!(
                "catch let error as {typed_error} {{\n{}\n}} catch {{\n{}\n}}",
                declared.indented("    "),
                unexpected.indented("    ")
            ),
            _ => format!("catch {{\n{}\n}}", declared.indented("    ")),
        }
    }

    fn unexpected_catch_statement(&self) -> Statement {
        Statement::returns(failed(&self.outcome, Self::unexpected_error()))
    }

    fn unexpected_completion_statement(&self, completion: &AsyncCompletion) -> Statement {
        completion.success_statement(Some(failed(&self.outcome, Self::unexpected_error())))
    }

    fn unexpected_error() -> Expression {
        Expression::new("boltffiEncodeUnexpectedCallbackError(error)")
    }

    /// Returns encoded callback error bytes from a synchronous callback invocation.
    fn returning_payload_statement(&self, bytes: Statement) -> Statement {
        Statement::new(
            [
                bytes.to_string(),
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

    fn completion_statement(&self, completion: &AsyncCompletion) -> Statement {
        self.completion_payload_statement(self.buffer.bytes_statement(), completion)
    }

    /// Sends encoded callback error bytes through an asynchronous completion.
    fn completion_payload_statement(
        &self,
        bytes: Statement,
        completion: &AsyncCompletion,
    ) -> Statement {
        Statement::new(
            [
                bytes.to_string(),
                self.buffer.unsafe_buffer_scope(
                    Statement::new(
                        completion
                            .success_statement(Some(failed(&self.outcome, self.copy_expression())))
                            .indented("    "),
                    ),
                    "",
                ),
            ]
            .join("\n"),
        )
    }

    fn copy_expression(&self) -> Expression {
        self.buffer.copy_expression(&self.copy)
    }

    fn buffer(delivery: ErrorDelivery) -> Result<ArgumentBuffer> {
        let local = delivery.error_local();
        Ok(ArgumentBuffer::from_parts(
            local.suffixed("bytes")?,
            local.suffixed("buffer")?,
            local.suffixed("writer")?,
        ))
    }

    /// Returns the value to encode and how the failing upcall binds that value.
    fn error_value(
        ty: &TypeRef,
        delivery: ErrorDelivery,
        context: &RenderContext<Native>,
    ) -> Result<(Expression, Catching)> {
        let declared = match ty {
            TypeRef::String | TypeRef::Record(_) | TypeRef::Enum(_) => {
                SwiftType::type_ref(ty, context)?
            }
            _ => return Err(SwiftHost::unsupported("encoded error type")),
        };
        match (delivery, ty) {
            (ErrorDelivery::Throws, TypeRef::String) => Ok((
                Expression::nil_coalescing(
                    Expression::optional_chain_member(
                        Expression::new("(error as? FfiError)"),
                        "message",
                    ),
                    Expression::call(
                        "String",
                        [Expression::labeled("describing", "error")]
                            .into_iter()
                            .collect::<ArgumentList>(),
                    ),
                ),
                Catching::Throws { typed_error: None },
            )),
            (ErrorDelivery::Throws, _) => Ok((
                Expression::new("error"),
                Catching::Throws {
                    typed_error: Some(declared),
                },
            )),
            (ErrorDelivery::Result, _) => {
                let value = GeneratedLocal::ClosureError.identifier()?;
                let written = match ty {
                    TypeRef::String => Expression::member(&value, "message"),
                    _ => Expression::identifier(value.clone()),
                };
                Ok((
                    written,
                    Catching::Result {
                        error_ty: declared,
                        success: GeneratedLocal::ClosureSuccess.identifier()?,
                        value,
                    },
                ))
            }
        }
    }
}

impl DirectReturn {
    fn new(value: DirectValue) -> Self {
        Self { value }
    }

    fn c_value(&self, value: Expression) -> Expression {
        self.value.c_value(value)
    }

    fn default_storage_value(&self) -> Expression {
        self.value.default_storage_value()
    }
}

impl EncodedReturn {
    fn new(
        encoded: &Encoded<Native>,
        delivery: ErrorDelivery,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let local = delivery.result_local();
        let result = local.identifier()?;
        let buffer = Self::buffer(local)?;
        let write = encoded
            .write()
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

    fn consume_statement(
        &self,
        call: Expression,
        consume: impl FnOnce(Expression) -> Statement,
    ) -> Statement {
        Statement::new(
            [
                Statement::let_value(&self.result, call).to_string(),
                self.buffer.bytes_statement().to_string(),
                self.buffer.unsafe_buffer_scope(
                    Statement::new(consume(self.copy_expression()).indented("    ")),
                    "",
                ),
            ]
            .join("\n"),
        )
    }

    fn copy_expression(&self) -> Expression {
        self.buffer.copy_expression(&self.copy)
    }

    fn buffer(local: GeneratedLocal) -> Result<ArgumentBuffer> {
        Ok(ArgumentBuffer::from_parts(
            local.suffixed("bytes")?,
            local.suffixed("buffer")?,
            local.suffixed("writer")?,
        ))
    }
}

impl DirectVectorReturn {
    fn new(vector: &DirectVector, bridge: &CBridgeContract) -> Result<Self> {
        Ok(Self {
            copied: vector.copied(
                GeneratedLocal::ReturnBuffer.identifier()?,
                Identifier::parse(bridge.support().buffer_from_bytes()?.name())?,
            )?,
            returned: vector.returned(),
            free: Identifier::parse(bridge.support().buffer_free()?.name())?,
        })
    }

    fn returning_statement(
        &self,
        call: Expression,
        wrap: impl FnOnce(Expression) -> Expression,
    ) -> Statement {
        self.copied.returning_statement(call, wrap)
    }

    fn consume_statement<F>(&self, call: Expression, consume: F) -> Statement
    where
        F: FnOnce(Expression) -> Statement,
    {
        self.copied.consume_statement(call, consume)
    }
}

impl ParameterPlan<'_, '_> {
    fn crossing(&self, crossing: &Crossing<Native>) -> Result<Parameter> {
        match crossing {
            Crossing::Direct(ty) => self.direct(ty),
            Crossing::Encoded(encoded) => self.encoded(encoded),
            Crossing::Handle {
                target,
                carrier,
                presence,
            } => match self.source {
                ParameterSource::Slot(_) => self.handle(target, *carrier, *presence),
                ParameterSource::Indexed(_) => {
                    Err(SwiftHost::unsupported("handle closure parameter"))
                }
            },
            Crossing::ScalarOption { primitive, .. } => self.scalar_option(*primitive),
            Crossing::DirectVec { element, .. } => self.direct_vector(element),
            Crossing::Closure(_) => Err(SwiftHost::unsupported("closure parameter")),
            Crossing::Custom { id, representation } => {
                let parameter = self.crossing(representation)?;
                Ok(Parameter {
                    ty: SwiftType::type_ref(&TypeRef::Custom(*id), self.context)?,
                    ..parameter
                })
            }
        }
    }

    fn direct(&self, ty: &DirectValueType) -> Result<Parameter> {
        let binding = self.source.value()?;
        let direct = DirectValue::new(ty, self.bridge, self.context)?;
        Ok(Parameter {
            owns_class: false,
            name: self.name.clone(),
            ty: direct.api_type().clone(),
            bindings: vec![ParameterBinding::new(
                binding.clone(),
                direct.storage_type().clone(),
            )],
            setup: Vec::new(),
            argument: direct.swift_value(Expression::identifier(binding)),
            requires_wire_runtime: false,
        })
    }

    fn encoded(&self, encoded: &Encoded<Native>) -> Result<Parameter> {
        if encoded.shape() != native::BufferShape::Span {
            return Err(SwiftHost::unsupported("encoded callback parameter shape"));
        }
        let span = self.source.span()?;
        let mut reader = Reader::new(
            self.source.local(&self.source_name, "reader")?,
            self.context,
        );
        let open = reader.over_span(&span);
        let decode = encoded
            .read()
            .render_with(&mut reader)
            .map(ReadExpression::into_expression)?;
        Ok(Parameter {
            owns_class: false,
            name: self.name.clone(),
            ty: SwiftType::type_ref(encoded.ty(), self.context)?,
            bindings: vec![ParameterBinding::span(span)],
            setup: vec![open],
            argument: decode,
            requires_wire_runtime: true,
        })
    }

    fn handle(
        &self,
        target: &HandleTarget,
        carrier: native::HandleCarrier,
        presence: HandlePresence,
    ) -> Result<Parameter> {
        let binding =
            ParameterBinding::new(self.source.value()?, SwiftType::handle_carrier(carrier)?);
        let value = Expression::identifier(binding.name.clone());
        let (ty, argument) = match target {
            HandleTarget::Class(class) => {
                let handle = ClassHandle::new(*class, presence, self.context)?;
                let wrapped = self.source_name.generated("value")?;
                return Ok(Parameter {
                    owns_class: true,
                    name: self.name.clone(),
                    ty: handle.api_type(),
                    bindings: vec![binding],
                    setup: vec![Statement::let_value(&wrapped, handle.wrap(value))],
                    argument: Expression::identifier(wrapped),
                    requires_wire_runtime: false,
                });
            }
            HandleTarget::Callback(callback) => {
                let handle = CallbackHandle::from_rust_handle(*callback, presence, self.context)?;
                (handle.api_type(), handle.wrap(value))
            }
            _ => return Err(SwiftHost::unsupported("unknown handle callback parameter")),
        };
        Ok(Parameter {
            owns_class: false,
            name: self.name.clone(),
            ty,
            bindings: vec![binding],
            setup: Vec::new(),
            argument,
            requires_wire_runtime: false,
        })
    }

    fn scalar_option(&self, primitive: Primitive) -> Result<Parameter> {
        let binding = self.source.value()?;
        let option = DirectValue::scalar_option(primitive)?;
        Ok(Parameter {
            owns_class: false,
            name: self.name.clone(),
            ty: option.api_type().clone(),
            bindings: vec![ParameterBinding::new(
                binding.clone(),
                option.storage_type().clone(),
            )],
            setup: Vec::new(),
            argument: option.swift_value(Expression::identifier(binding)),
            requires_wire_runtime: false,
        })
    }

    fn direct_vector(&self, element: &DirectVectorElementType) -> Result<Parameter> {
        let vector = DirectVector::from_element(element, self.bridge, self.context)?;
        let span = self.source.span()?;
        let received = vector.received_with(
            span.clone(),
            self.source.local(&self.source_name, "count")?,
            self.source.local(&self.source_name, "value")?,
            self.source.local(&self.source_name, "raw")?,
        )?;
        Ok(Parameter {
            owns_class: false,
            name: self.name.clone(),
            ty: vector.ty().clone(),
            bindings: vec![ParameterBinding::span(span)],
            setup: received.setup(),
            argument: received.value(),
            requires_wire_runtime: false,
        })
    }
}

impl ParameterSource<'_> {
    fn value(&self) -> Result<Identifier> {
        match self {
            Self::Slot(slot) => Identifier::escape(slot.name()),
            Self::Indexed(index) => Identifier::parse(format!("arg{index}")),
        }
    }

    fn span(&self) -> Result<Identifier> {
        match self {
            Self::Slot(slot) => Identifier::escape(slot.name()),
            Self::Indexed(index) => Identifier::parse(format!("arg{index}_span")),
        }
    }

    fn local(&self, source_name: &Name, suffix: &str) -> Result<Identifier> {
        match self {
            Self::Slot(_) => source_name.generated(suffix),
            Self::Indexed(index) => Identifier::parse(format!("arg{index}_{suffix}")),
        }
    }
}

impl ParameterBinding {
    fn new(name: Identifier, ty: TypeName) -> Self {
        Self { name, ty }
    }

    fn span(name: Identifier) -> Self {
        Self::new(name, TypeName::new("FfiSpan"))
    }

    fn name(&self) -> &Identifier {
        &self.name
    }
}

impl ReturnPlan<'_, '_> {
    fn returns(&self, returns: Option<&Crossing<Native>>) -> Result<Return> {
        returns.map_or_else(
            || {
                Ok(Return {
                    ty: None,
                    conversion: ReturnConversion::Void,
                    result: GeneratedLocal::ReturnBuffer.identifier()?,
                    fallible: self.fallible.clone(),
                })
            },
            |crossing| self.crossing(crossing),
        )
    }

    fn crossing(&self, crossing: &Crossing<Native>) -> Result<Return> {
        match crossing {
            Crossing::Direct(ty) => self.direct(ty),
            Crossing::Encoded(encoded) => self.encoded(encoded),
            Crossing::Handle {
                target,
                carrier,
                presence,
            } => self.handle(target, *carrier, *presence),
            Crossing::ScalarOption { primitive, .. } => self.scalar_option(*primitive),
            Crossing::DirectVec { element, .. } => self.direct_vector(element),
            Crossing::Closure(_) => Err(SwiftHost::unsupported("closure return")),
            Crossing::Custom { id, representation } => {
                let returned = self.crossing(representation)?;
                Ok(Return {
                    ty: Some(SwiftType::type_ref(&TypeRef::Custom(*id), self.context)?),
                    ..returned
                })
            }
        }
    }

    fn direct(&self, ty: &DirectValueType) -> Result<Return> {
        let direct = DirectValue::new(ty, self.bridge, self.context)?;
        let api_type = direct.api_type().clone();
        let result = GeneratedLocal::ReturnBuffer.identifier()?;
        let conversion = ReturnConversion::Direct(DirectReturn::new(direct));
        Ok(Return {
            ty: Some(api_type),
            conversion,
            result,
            fallible: self.fallible.clone(),
        })
    }

    fn encoded(&self, encoded: &Encoded<Native>) -> Result<Return> {
        if encoded.shape() != native::BufferShape::Buffer {
            return Err(SwiftHost::unsupported("encoded callback return shape"));
        }
        Ok(Return {
            ty: Some(SwiftType::type_ref(encoded.ty(), self.context)?),
            conversion: ReturnConversion::Encoded(EncodedReturn::new(
                encoded,
                self.delivery,
                self.bridge,
                self.context,
            )?),
            result: GeneratedLocal::ReturnBuffer.identifier()?,
            fallible: self.fallible.clone(),
        })
    }

    fn handle(
        &self,
        target: &HandleTarget,
        carrier: native::HandleCarrier,
        presence: HandlePresence,
    ) -> Result<Return> {
        match target {
            HandleTarget::Callback(callback)
                if carrier == native::HandleCarrier::CallbackHandle =>
            {
                let handle = CallbackHandle::new(*callback, presence, self.context)?;
                Ok(Return {
                    ty: Some(handle.api_type()),
                    conversion: ReturnConversion::CallbackHandle(handle),
                    result: GeneratedLocal::ReturnBuffer.identifier()?,
                    fallible: self.fallible.clone(),
                })
            }
            _ => Err(SwiftHost::unsupported("unknown callback handle return")),
        }
    }

    fn scalar_option(&self, primitive: Primitive) -> Result<Return> {
        let option = DirectValue::scalar_option(primitive)?;
        let result = GeneratedLocal::ReturnBuffer.identifier()?;
        Ok(Return {
            ty: Some(option.api_type().clone()),
            conversion: ReturnConversion::Direct(DirectReturn::new(option)),
            result,
            fallible: self.fallible.clone(),
        })
    }

    fn direct_vector(&self, element: &DirectVectorElementType) -> Result<Return> {
        let vector = DirectVector::from_element(element, self.bridge, self.context)?;
        Ok(Return {
            ty: Some(vector.ty().clone()),
            result: GeneratedLocal::ReturnBuffer.identifier()?,
            conversion: ReturnConversion::DirectVector(DirectVectorReturn::new(
                &vector,
                self.bridge,
            )?),
            fallible: self.fallible.clone(),
        })
    }
}

impl ProxySupport<'_, '_> {
    fn parameter(&self, crossing: &Crossing<Native>) -> Result<()> {
        match crossing {
            Crossing::Direct(_) | Crossing::ScalarOption { .. } | Crossing::DirectVec { .. } => {
                Ok(())
            }
            Crossing::Encoded(encoded) => match encoded.shape() {
                native::BufferShape::Span => Ok(()),
                _ => Err(SwiftHost::unsupported(
                    "callback proxy encoded parameter shape",
                )),
            },
            Crossing::Handle { target, .. } => match target {
                HandleTarget::Class(_) => Ok(()),
                HandleTarget::Callback(callback) => {
                    CallbackHandle::validate_proxy(*callback, self.context)
                }
                _ => Err(SwiftHost::unsupported("callback proxy handle parameter")),
            },
            Crossing::Closure(_) => Err(SwiftHost::unsupported("callback proxy closure parameter")),
            Crossing::Custom { representation, .. } => self.parameter(representation),
        }
    }

    fn returns(&self, returns: Option<&Crossing<Native>>) -> Result<()> {
        returns.map_or(Ok(()), |crossing| self.returned(crossing))
    }

    fn returned(&self, crossing: &Crossing<Native>) -> Result<()> {
        match crossing {
            Crossing::Direct(_) | Crossing::ScalarOption { .. } | Crossing::DirectVec { .. } => {
                Ok(())
            }
            Crossing::Encoded(encoded) => match encoded.shape() {
                native::BufferShape::Buffer => Ok(()),
                _ => Err(SwiftHost::unsupported("callback proxy encoded return")),
            },
            Crossing::Handle { target, .. } => match target {
                HandleTarget::Callback(callback) => {
                    CallbackHandle::validate_proxy(*callback, self.context)
                }
                _ => Err(SwiftHost::unsupported("callback proxy handle return")),
            },
            Crossing::Closure(_) => Err(SwiftHost::unsupported("callback proxy closure return")),
            Crossing::Custom { representation, .. } => self.returned(representation),
        }
    }
}

fn succeeded(fallible: &TypeName, value: Option<Expression>) -> Expression {
    match value {
        Some(value) => Expression::call(
            Expression::member(fallible, "succeeded"),
            [value].into_iter().collect::<ArgumentList>(),
        ),
        None => Expression::member(fallible, "succeeded"),
    }
}

fn failed(fallible: &TypeName, error: Expression) -> Expression {
    Expression::call(
        Expression::member(fallible, "failed"),
        [error].into_iter().collect::<ArgumentList>(),
    )
}
