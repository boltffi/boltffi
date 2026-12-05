use boltffi_binding::{
    CallableScope, ClosureParameter as BindingClosureParameter, ClosureReturn, ClosureSignature,
    CustomTypeId, DeclarationId, DirectValueType, DirectVectorElementType, Direction, ErrorDecl,
    ExecutionDecl, ExportedCallable, ForeignBody, HandlePresence, HandleTarget, IncomingParam,
    IntoRust, Native, NativeSymbol, OutOfRust, OutgoingParam, ParamDecl, ParamDirection, ParamPlan,
    ParamPlanRender, Primitive, Receive, ReturnPlan, ReturnPlanRender, RustBody, TypeRef, native,
};

use crate::core::{Error, Result};

use super::{Function, poll::PollHandleSymbols};
use crate::bridge::c::{C_BRIDGE_LAYER, ClosureCall, Parameter, Type, name, names::Names};

#[derive(Clone, Debug)]
pub struct Signature {
    names: Names,
    receiver: Vec<Parameter>,
}

struct ValueParameter {
    signature: Signature,
    name: String,
}

struct CallableReturnType {
    signature: Signature,
}

trait ReceiveParameter {
    fn takes_ownership(self) -> bool;
    fn class_parameter_name(self, name: &str) -> String;
    fn direct_param_type(self, ty: &DirectValueType, value: Type) -> Type;
}

/// C ABI projection for the callable body behind a closure handle.
pub trait ClosureInvokeScope: CallableScope
where
    Self::ParamDirection: ParamDirection<Native>,
{
    fn parameters(
        signature: &Signature,
        params: &[ParamDecl<Native, Self::ParamDirection>],
    ) -> Result<Vec<Parameter>>;
}

impl ReceiveParameter for Receive {
    fn class_parameter_name(self, name: &str) -> String {
        name.to_owned()
    }

    fn takes_ownership(self) -> bool {
        self == Receive::ByValue
    }

    fn direct_param_type(self, ty: &DirectValueType, value: Type) -> Type {
        match (ty, self) {
            (DirectValueType::Record(_), Receive::ByRef) => Type::ConstPointer(Box::new(value)),
            (_, Receive::ByMutRef) => Type::MutPointer(Box::new(value)),
            _ => value,
        }
    }
}

impl ReceiveParameter for () {
    fn class_parameter_name(self, name: &str) -> String {
        format!("__boltffi_class_{name}")
    }

    fn takes_ownership(self) -> bool {
        true
    }

    fn direct_param_type(self, _: &DirectValueType, value: Type) -> Type {
        value
    }
}

impl ClosureInvokeScope for ForeignBody {
    fn parameters(
        signature: &Signature,
        params: &[ParamDecl<Native, Self::ParamDirection>],
    ) -> Result<Vec<Parameter>> {
        signature.imported_params(params)
    }
}

impl ClosureInvokeScope for RustBody {
    fn parameters(
        signature: &Signature,
        params: &[ParamDecl<Native, Self::ParamDirection>],
    ) -> Result<Vec<Parameter>> {
        signature.exported_params(params)
    }
}

impl<'plan, D> ParamPlanRender<'plan, Native, D> for ValueParameter
where
    D: Direction,
    D::Receive: ReceiveParameter,
{
    type Output = Result<Vec<Parameter>>;

    fn direct(&mut self, ty: &'plan DirectValueType, receive: D::Receive) -> Self::Output {
        let value = self.signature.names.direct_value(ty)?;
        Ok(vec![Parameter::new(
            self.name.as_str(),
            receive.direct_param_type(ty, value),
        )?])
    }

    fn encoded(
        &mut self,
        _: &'plan TypeRef,
        _: &'plan D::Codec,
        shape: native::BufferShape,
        _: D::Receive,
    ) -> Self::Output {
        match shape {
            native::BufferShape::Span => Ok(vec![Parameter::new(self.name.as_str(), Type::Span)?]),
            native::BufferShape::SpanMut => {
                Ok(vec![Parameter::new(self.name.as_str(), Type::SpanMut)?])
            }
            native::BufferShape::Writeback => Ok(vec![Parameter::new(
                self.name.as_str(),
                Type::MutPointer(Box::new(Type::Writeback)),
            )?]),
            native::BufferShape::Buffer => Err(Error::UnexpectedBindingShape {
                layer: C_BRIDGE_LAYER,
                shape: "native encoded parameter shape",
            }),
        }
    }

    fn handle(
        &mut self,
        target: &'plan HandleTarget,
        carrier: native::HandleCarrier,
        _: HandlePresence,
        receive: D::Receive,
    ) -> Self::Output {
        let ty = Type::handle_target(target, carrier)?;
        let parameter = match target {
            HandleTarget::Class(class) if receive.takes_ownership() => Parameter::owned_class(
                receive.class_parameter_name(&self.name),
                ty,
                self.signature.names.class_release(*class)?,
            )?,
            _ => Parameter::new(self.name.as_str(), ty)?,
        };
        Ok(vec![parameter])
    }

    fn scalar_option(&mut self, primitive: Primitive) -> Self::Output {
        Ok(vec![Parameter::new(
            self.name.as_str(),
            Type::option(primitive)?,
        )?])
    }

    fn direct_vector(
        &mut self,
        element: &'plan DirectVectorElementType,
        shape: native::BufferShape,
        _: D::Receive,
    ) -> Self::Output {
        let span = match shape {
            native::BufferShape::Span => Type::Span,
            native::BufferShape::SpanMut => Type::SpanMut,
            _ => {
                return Err(Error::UnexpectedBindingShape {
                    layer: C_BRIDGE_LAYER,
                    shape: "native direct-vector parameter shape",
                });
            }
        };
        let element = self.signature.names.direct_value(&element.value())?;
        Ok(vec![Parameter::direct_vector_span(
            &self.name, span, element,
        )?])
    }

    fn custom(
        &mut self,
        _: CustomTypeId,
        representation: &'plan ParamPlan<Native, D>,
    ) -> Self::Output {
        representation.render_with(self)
    }
}

impl<'plan, D> ReturnPlanRender<'plan, Native, D> for CallableReturnType
where
    D: Direction,
    D::Opposite: ParamDirection<Native>,
    D::InvokeScope: ClosureInvokeScope,
{
    type Output = Result<Type>;

    fn void(&mut self) -> Self::Output {
        Ok(Type::Void)
    }

    fn direct(&mut self, ty: &'plan DirectValueType) -> Self::Output {
        self.signature.names.direct_value(ty)
    }

    fn encoded(
        &mut self,
        _: &'plan TypeRef,
        _: &'plan D::Codec,
        shape: native::BufferShape,
    ) -> Self::Output {
        self.signature.encoded_return(shape)
    }

    fn handle(
        &mut self,
        target: &'plan HandleTarget,
        carrier: native::HandleCarrier,
        _: HandlePresence,
    ) -> Self::Output {
        Type::handle_target(target, carrier)
    }

    fn scalar_option(&mut self, primitive: Primitive) -> Self::Output {
        Type::option(primitive)
    }

    fn direct_vector(&mut self, _: &'plan DirectVectorElementType) -> Self::Output {
        Ok(Type::Buffer)
    }

    fn closure(&mut self, closure: &'plan ClosureReturn<Native, D>) -> Self::Output {
        Ok(self.signature.closure_call(closure)?.carrier().clone())
    }

    fn custom(
        &mut self,
        _: CustomTypeId,
        representation: &'plan ReturnPlan<Native, D>,
    ) -> Self::Output {
        representation.render_with(self)
    }
}

impl Signature {
    pub fn new(names: &Names, receiver: impl IntoIterator<Item = Parameter>) -> Self {
        Self {
            names: names.clone(),
            receiver: receiver.into_iter().collect(),
        }
    }

    pub fn exported(
        self,
        declaration: DeclarationId,
        symbol: &NativeSymbol,
        callable: &ExportedCallable<Native>,
    ) -> Result<Vec<Function>> {
        match callable.execution() {
            ExecutionDecl::Synchronous(_) => self
                .synchronous(declaration, symbol, callable)
                .map(|function| vec![function]),
            ExecutionDecl::Asynchronous(native::AsyncProtocol::PollHandle {
                poll,
                complete,
                cancel,
                free,
                panic_message,
                ..
            }) => self.async_poll_handle(
                declaration,
                callable,
                PollHandleSymbols::new(symbol, poll, complete, cancel, free, panic_message),
            ),
            ExecutionDecl::Asynchronous(
                native::AsyncProtocol::NativeFuture | native::AsyncProtocol::Continuation { .. },
            ) => Err(Error::UnsupportedCAbi {
                shape: "native async protocol",
            }),
            ExecutionDecl::Asynchronous(native::AsyncProtocol::CallbackCompletion) => {
                Err(Error::UnexpectedBindingShape {
                    layer: C_BRIDGE_LAYER,
                    shape: "callback completion protocol on exported callable",
                })
            }
        }
    }

    fn synchronous(
        &self,
        declaration: DeclarationId,
        symbol: &NativeSymbol,
        callable: &ExportedCallable<Native>,
    ) -> Result<Function> {
        let params: Vec<Parameter> = self
            .receiver
            .clone()
            .into_iter()
            .chain(self.exported_params(callable.params())?)
            .collect();
        let returns = match (
            callable.returns().plan(),
            callable.error(),
            params.is_empty(),
        ) {
            (ReturnPlan::Void, ErrorDecl::None(_), true) => Type::Void,
            (ReturnPlan::Void, ErrorDecl::None(_), false) => Type::Status,
            (plan, error, _) => self.return_type(plan, error)?,
        };
        Ok(Function::exported(declaration, symbol, params, returns)?
            .returning(self.returned_closure(callable.returns().plan())?))
    }

    fn async_poll_handle(
        &self,
        declaration: DeclarationId,
        callable: &ExportedCallable<Native>,
        symbols: PollHandleSymbols,
    ) -> Result<Vec<Function>> {
        let start = Function::exported(
            declaration,
            &symbols.start,
            self.receiver
                .clone()
                .into_iter()
                .chain(self.exported_params(callable.params())?)
                .collect(),
            Type::FutureHandle,
        )?;
        let complete_params = std::iter::once(Parameter::new("handle", Type::FutureHandle)?)
            .chain([Parameter::completion_status_out("out_status")?])
            .collect();
        Ok(vec![
            start,
            Function::exported(
                declaration,
                &symbols.poll,
                vec![
                    Parameter::new("handle", Type::FutureHandle)?,
                    Parameter::continuation_data("callback")?,
                    Parameter::continuation_callback("callback", Type::Int8)?,
                ],
                Type::Int8,
            )?,
            Function::exported(
                declaration,
                &symbols.complete,
                complete_params,
                self.return_type(callable.returns().plan(), callable.error())?,
            )?
            .returning(self.returned_closure(callable.returns().plan())?),
            Function::exported(
                declaration,
                &symbols.panic_message,
                vec![Parameter::new("handle", Type::FutureHandle)?],
                Type::Buffer,
            )?,
            Function::exported(
                declaration,
                &symbols.cancel,
                vec![Parameter::new("handle", Type::FutureHandle)?],
                Type::Void,
            )?,
            Function::exported(
                declaration,
                &symbols.free,
                vec![Parameter::new("handle", Type::FutureHandle)?],
                Type::Void,
            )?,
        ])
    }

    fn exported_params(&self, params: &[ParamDecl<Native, IntoRust>]) -> Result<Vec<Parameter>> {
        params
            .iter()
            .map(|param| {
                let name = name::Spelling::new(param.name()).parameter();
                match param.payload() {
                    IncomingParam::Value(plan) => self.value_param(&name, plan),
                    IncomingParam::Closure(closure) => self.incoming_closure_param(&name, closure),
                }
            })
            .collect::<Result<Vec<_>>>()
            .map(Vec::into_iter)
            .map(|parameters| parameters.flatten().collect())
    }

    pub fn imported_params(
        &self,
        params: &[ParamDecl<Native, OutOfRust>],
    ) -> Result<Vec<Parameter>> {
        params
            .iter()
            .map(|param| {
                let name = name::Spelling::new(param.name()).parameter();
                match param.payload() {
                    OutgoingParam::Value(plan) => self.value_param(&name, plan),
                    OutgoingParam::Closure(closure) => self.outgoing_closure_param(&name, closure),
                }
            })
            .collect::<Result<Vec<_>>>()
            .map(Vec::into_iter)
            .map(|parameters| parameters.flatten().collect())
    }

    fn value_param<D>(&self, name: &str, plan: &ParamPlan<Native, D>) -> Result<Vec<Parameter>>
    where
        D: Direction,
        D::Receive: ReceiveParameter,
    {
        plan.render_with(&mut ValueParameter {
            signature: self.clone(),
            name: name.to_owned(),
        })
    }

    fn incoming_closure_param(
        &self,
        name: &str,
        closure: &BindingClosureParameter<Native, IntoRust>,
    ) -> Result<Vec<Parameter>> {
        let invoke = closure.invoke();
        self.closure_param(
            name,
            closure.signature(),
            closure.presence(),
            self.imported_params(invoke.params())?,
            invoke.returns().plan(),
            invoke.error(),
        )
    }

    fn outgoing_closure_param(
        &self,
        name: &str,
        closure: &BindingClosureParameter<Native, OutOfRust>,
    ) -> Result<Vec<Parameter>> {
        let invoke = closure.invoke();
        self.closure_param(
            name,
            closure.signature(),
            closure.presence(),
            self.exported_params(invoke.params())?,
            invoke.returns().plan(),
            invoke.error(),
        )
    }

    fn closure_param<D>(
        &self,
        name: &str,
        signature: &ClosureSignature,
        presence: HandlePresence,
        params: Vec<Parameter>,
        returns: &ReturnPlan<Native, D>,
        error: &ErrorDecl<Native, D>,
    ) -> Result<Vec<Parameter>>
    where
        D: Direction,
        D::Opposite: ParamDirection<Native>,
        D::InvokeScope: ClosureInvokeScope,
    {
        Ok(vec![Parameter::closure(
            name,
            presence,
            ClosureCall::new(signature, params, self.return_type(returns, error)?)?,
        )?])
    }

    /// Returns the call shape of the closure a callable returns.
    pub fn returned_closure<D>(&self, plan: &ReturnPlan<Native, D>) -> Result<Option<ClosureCall>>
    where
        D: Direction,
        D::Opposite: ParamDirection<Native>,
        D::InvokeScope: ClosureInvokeScope,
    {
        match plan {
            ReturnPlan::ClosureViaReturnSlot(closure) => self.closure_call(closure).map(Some),
            _ => Ok(None),
        }
    }

    fn closure_call<D>(&self, closure: &ClosureReturn<Native, D>) -> Result<ClosureCall>
    where
        D: Direction,
        D::Opposite: ParamDirection<Native>,
        D::InvokeScope: ClosureInvokeScope,
    {
        let invoke = closure.invoke();
        ClosureCall::new(
            closure.signature(),
            D::InvokeScope::parameters(self, invoke.params())?,
            self.return_type(invoke.returns().plan(), invoke.error())?,
        )
    }

    pub fn return_type<D>(
        &self,
        plan: &ReturnPlan<Native, D>,
        error: &ErrorDecl<Native, D>,
    ) -> Result<Type>
    where
        D: Direction,
        D::Opposite: ParamDirection<Native>,
        D::InvokeScope: ClosureInvokeScope,
    {
        match error {
            ErrorDecl::None(_) => self.return_slot_type(plan),
            ErrorDecl::EncodedViaReturnSlot { shape, .. } => {
                self.encoded_return(*shape)?;
                Ok(Type::Fallible(Box::new(self.return_slot_type(plan)?)))
            }
        }
    }

    fn return_slot_type<D>(&self, plan: &ReturnPlan<Native, D>) -> Result<Type>
    where
        D: Direction,
        D::Opposite: ParamDirection<Native>,
        D::InvokeScope: ClosureInvokeScope,
    {
        plan.render_with(&mut CallableReturnType {
            signature: self.clone(),
        })
    }

    pub fn encoded_return(&self, shape: native::BufferShape) -> Result<Type> {
        match shape {
            native::BufferShape::Buffer => Ok(Type::Buffer),
            native::BufferShape::Span
            | native::BufferShape::SpanMut
            | native::BufferShape::Writeback => Err(Error::UnexpectedBindingShape {
                layer: C_BRIDGE_LAYER,
                shape: "native encoded return shape",
            }),
        }
    }

    pub fn async_completion<D>(
        &self,
        plan: &ReturnPlan<Native, D>,
        error: &ErrorDecl<Native, D>,
    ) -> Result<Type>
    where
        D: Direction,
        D::Opposite: ParamDirection<Native>,
        D::InvokeScope: ClosureInvokeScope,
    {
        let result = self.async_callback_payload_type(plan, error)?;
        Ok(Type::FunctionPointer {
            returns: Box::new(Type::Void),
            params: std::iter::once(Type::MutPointer(Box::new(Type::Void)))
                .chain([Type::Status])
                .chain(result)
                .collect(),
        })
    }

    fn async_callback_payload_type<D>(
        &self,
        plan: &ReturnPlan<Native, D>,
        error: &ErrorDecl<Native, D>,
    ) -> Result<Option<Type>>
    where
        D: Direction,
        D::Opposite: ParamDirection<Native>,
        D::InvokeScope: ClosureInvokeScope,
    {
        self.return_type(plan, error)
            .map(|payload| (payload != Type::Void).then_some(payload))
    }
}
