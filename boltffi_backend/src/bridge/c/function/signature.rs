use boltffi_binding::{
    Body, Closure, Crossing, DeclarationId, DirectValueType, HandleTarget, Native, NativeSymbol,
    Param, Receive, Signature as BindingSignature, native,
};

use crate::core::{Error, Result};

use super::{Function, poll::PollHandleSymbols};
use crate::bridge::c::{
    C_BRIDGE_LAYER, ClosureCall, Parameter, ParameterKind, Type, name, names::Names,
};

#[derive(Clone, Debug)]
pub struct Signature {
    names: Names,
    receiver: Vec<Parameter>,
}

fn takes_ownership(body: Body, receive: Receive) -> bool {
    body == Body::Foreign || receive == Receive::ByValue
}

fn class_parameter_name(body: Body, name: &str) -> String {
    match body {
        Body::Rust => name.to_owned(),
        Body::Foreign => format!("__boltffi_class_{name}"),
    }
}

fn direct_param_type(body: Body, receive: Receive, ty: &DirectValueType, value: Type) -> Type {
    match (body, ty, receive) {
        (Body::Foreign, _, _) => value,
        (Body::Rust, DirectValueType::Record(_), Receive::ByRef) => {
            Type::ConstPointer(Box::new(value))
        }
        (Body::Rust, _, Receive::ByMutRef) => Type::MutPointer(Box::new(value)),
        _ => value,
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
        callable: &BindingSignature<Native>,
    ) -> Result<Vec<Function>> {
        match callable.execution() {
            None => self
                .synchronous(declaration, symbol, callable)
                .map(|function| vec![function]),
            Some(native::AsyncProtocol::PollHandle {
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
            Some(
                native::AsyncProtocol::NativeFuture | native::AsyncProtocol::Continuation { .. },
            ) => Err(Error::UnsupportedCAbi {
                shape: "native async protocol",
            }),
            Some(native::AsyncProtocol::CallbackCompletion) => Err(Error::UnexpectedBindingShape {
                layer: C_BRIDGE_LAYER,
                shape: "callback completion protocol on exported callable",
            }),
        }
    }

    fn synchronous(
        &self,
        declaration: DeclarationId,
        symbol: &NativeSymbol,
        callable: &BindingSignature<Native>,
    ) -> Result<Function> {
        let params: Vec<Parameter> = self
            .receiver
            .clone()
            .into_iter()
            .chain(self.params(callable)?)
            .collect();
        let returns = match (callable.returns(), callable.error(), params.is_empty()) {
            (None, None, true) => Type::Void,
            (None, None, false) => Type::Status,
            _ => self.return_type(callable)?,
        };
        Ok(Function::exported(declaration, symbol, params, returns)?
            .returning(self.returned_closure(callable)?))
    }

    fn async_poll_handle(
        &self,
        declaration: DeclarationId,
        callable: &BindingSignature<Native>,
        symbols: PollHandleSymbols,
    ) -> Result<Vec<Function>> {
        let start = Function::exported(
            declaration,
            &symbols.start,
            self.receiver
                .clone()
                .into_iter()
                .chain(self.params(callable)?)
                .collect(),
            Type::FutureHandle,
        )?;
        let handle = || Parameter::new("handle", ParameterKind::Scalar(Type::FutureHandle));
        let complete_params = vec![
            handle()?,
            Parameter::new("out_status", ParameterKind::StatusOut)?,
        ];
        Ok(vec![
            start,
            Function::exported(
                declaration,
                &symbols.poll,
                vec![
                    handle()?,
                    Parameter::new(
                        "callback",
                        ParameterKind::Continuation { result: Type::Int8 },
                    )?,
                ],
                Type::Int8,
            )?,
            Function::exported(
                declaration,
                &symbols.complete,
                complete_params,
                self.return_type(callable)?,
            )?
            .returning(self.returned_closure(callable)?),
            Function::exported(
                declaration,
                &symbols.panic_message,
                vec![handle()?],
                Type::Buffer,
            )?,
            Function::exported(declaration, &symbols.cancel, vec![handle()?], Type::Void)?,
            Function::exported(declaration, &symbols.free, vec![handle()?], Type::Void)?,
        ])
    }

    /// Returns the C ABI parameters of a callable's source parameters.
    pub fn params(&self, signature: &BindingSignature<Native>) -> Result<Vec<Parameter>> {
        signature
            .params()
            .iter()
            .map(|param| self.param(signature.body(), param))
            .collect::<Result<Vec<_>>>()
            .map(Vec::into_iter)
            .map(|parameters| parameters.flatten().collect())
    }

    fn param(&self, body: Body, param: &Param<Native>) -> Result<Vec<Parameter>> {
        let name = name::Spelling::new(param.name()).parameter();
        self.crossing_param(&name, body, param.receive(), param.crossing())
    }

    fn crossing_param(
        &self,
        name: &str,
        body: Body,
        receive: Receive,
        crossing: &Crossing<Native>,
    ) -> Result<Vec<Parameter>> {
        let parameter = |kind| Parameter::new(name, kind);
        let crossing = match crossing {
            Crossing::Direct(ty) => {
                let value = direct_param_type(body, receive, ty, self.names.direct_value(ty)?);
                match ty {
                    DirectValueType::Record(_) => ParameterKind::Record(value),
                    DirectValueType::Primitive(_) | DirectValueType::Enum(_) => {
                        ParameterKind::Scalar(value)
                    }
                }
            }
            Crossing::Encoded(encoded) => ParameterKind::Encoded(match encoded.shape() {
                native::BufferShape::Span => Type::Span,
                native::BufferShape::SpanMut => Type::SpanMut,
                native::BufferShape::Writeback => Type::MutPointer(Box::new(Type::Writeback)),
                native::BufferShape::Buffer => {
                    return Err(Error::UnexpectedBindingShape {
                        layer: C_BRIDGE_LAYER,
                        shape: "native encoded parameter shape",
                    });
                }
            }),
            Crossing::Handle {
                target, carrier, ..
            } => {
                let ty = Type::handle_target(target, *carrier)?;
                match target {
                    HandleTarget::Class(class) if takes_ownership(body, receive) => {
                        return Ok(vec![Parameter::new(
                            class_parameter_name(body, name),
                            ParameterKind::Class {
                                ty,
                                release: Some(self.names.class_release(*class)?),
                            },
                        )?]);
                    }
                    HandleTarget::Class(_) => ParameterKind::Class { ty, release: None },
                    HandleTarget::Callback(_) => ParameterKind::Callback(ty),
                    HandleTarget::Stream(_) => ParameterKind::Scalar(ty),
                }
            }
            Crossing::ScalarOption { primitive, .. } => {
                ParameterKind::Option(Type::option(*primitive)?)
            }
            Crossing::DirectVec { element, shape } => ParameterKind::DirectVector {
                span: match shape {
                    native::BufferShape::Span => Type::Span,
                    native::BufferShape::SpanMut => Type::SpanMut,
                    _ => {
                        return Err(Error::UnexpectedBindingShape {
                            layer: C_BRIDGE_LAYER,
                            shape: "native direct-vector parameter shape",
                        });
                    }
                },
                element: self.names.direct_value(&element.value())?,
            },
            Crossing::Closure(closure) => ParameterKind::Closure {
                presence: closure.presence(),
                call: Box::new(self.closure_call(closure)?),
            },
            Crossing::Custom { representation, .. } => {
                return self.crossing_param(name, body, receive, representation);
            }
        };
        Ok(vec![parameter(crossing)?])
    }

    pub fn returned_closure(
        &self,
        signature: &BindingSignature<Native>,
    ) -> Result<Option<ClosureCall>> {
        match signature.returns() {
            Some(Crossing::Closure(closure)) => self.closure_call(closure).map(Some),
            _ => Ok(None),
        }
    }

    fn closure_call(&self, closure: &Closure<Native>) -> Result<ClosureCall> {
        let invoke = closure.invoke();
        ClosureCall::new(
            closure.signature(),
            self.params(invoke)?,
            self.return_type(invoke)?,
        )
    }

    pub fn return_type(&self, signature: &BindingSignature<Native>) -> Result<Type> {
        match signature.error() {
            None => self.return_slot_type(signature.returns()),
            Some(error) => {
                self.encoded_return(error.shape())?;
                Ok(Type::Fallible(Box::new(
                    self.return_slot_type(signature.returns())?,
                )))
            }
        }
    }

    fn return_slot_type(&self, returns: Option<&Crossing<Native>>) -> Result<Type> {
        match returns {
            None => Ok(Type::Void),
            Some(Crossing::Direct(ty)) => self.names.direct_value(ty),
            Some(Crossing::Encoded(encoded)) => self.encoded_return(encoded.shape()),
            Some(Crossing::Handle {
                target, carrier, ..
            }) => Type::handle_target(target, *carrier),
            Some(Crossing::ScalarOption { primitive, .. }) => Type::option(*primitive),
            Some(Crossing::DirectVec { .. }) => Ok(Type::Buffer),
            Some(Crossing::Closure(closure)) => Ok(self.closure_call(closure)?.carrier().clone()),
            Some(Crossing::Custom { representation, .. }) => {
                self.return_slot_type(Some(representation))
            }
        }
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

    pub fn completion_payload(&self, signature: &BindingSignature<Native>) -> Result<Option<Type>> {
        self.return_type(signature)
            .map(|payload| (payload != Type::Void).then_some(payload))
    }
}
