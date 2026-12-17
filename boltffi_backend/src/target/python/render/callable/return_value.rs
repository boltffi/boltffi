use boltffi_binding::{
    CodecNode, Crossing, HandlePresence, HandleTarget, Native, Param, ReadPlan, Receive, Signature,
    native,
};

use crate::{
    core::{Error, Result},
    target::python::{
        codec::{EncodedCrossing, Expression as CodecExpression},
        syntax::{CallExpression, Expression, Identifier, Statement, TypeAnnotation},
    },
};

use super::super::{Package, type_hint::TypeHint};

pub struct ReturnStub {
    annotation: TypeAnnotation,
    value: ReturnedValue,
}

impl ReturnStub {
    pub fn native(annotation: TypeAnnotation) -> Self {
        Self {
            annotation,
            value: ReturnedValue::Native,
        }
    }

    pub fn from_callable(callable: &Signature<Native>, package: &Package) -> Result<Self> {
        if let Some(returned) = Self::from_mutable_parameter(callable, package)? {
            return Ok(returned);
        }
        match callable.error() {
            None => Self::from_plan(callable.returns(), package),
            Some(encoded) if encoded.shape() == native::BufferShape::Buffer => {
                Self::from_plan(callable.returns(), package)
            }
            Some(_) => Err(Error::UnsupportedTarget {
                target: "python",
                shape: "fallible error buffer shape",
            }),
        }
    }

    pub fn from_plan(plan: Option<&Crossing<Native>>, package: &Package) -> Result<Self> {
        Ok(Self {
            annotation: TypeHint::from_return(plan, package)?.into_annotation(),
            value: ReturnedValue::from_plan(plan, package)?,
        })
    }
}

impl ReturnStub {
    pub fn expression(&self, native_call: Expression) -> Result<Expression> {
        self.value.expression(native_call)
    }

    pub fn into_annotation(self) -> TypeAnnotation {
        self.annotation
    }

    pub fn returned_value(&self) -> &ReturnedValue {
        &self.value
    }

    pub fn uses_wire_helpers(&self) -> bool {
        self.value.uses_wire_helpers()
    }

    fn from_mutable_parameter(
        callable: &Signature<Native>,
        package: &Package,
    ) -> Result<Option<Self>> {
        if callable.error().is_some() || callable.returns().is_some() {
            return Ok(None);
        }
        callable
            .params()
            .iter()
            .map(|parameter| Self::mutable_parameter(parameter, package))
            .collect::<Result<Vec<_>>>()
            .map(|returned| returned.into_iter().flatten().next())
    }

    fn mutable_parameter(parameter: &Param<Native>, package: &Package) -> Result<Option<Self>> {
        Self::mutable_crossing(parameter.crossing(), parameter.receive(), package)
    }

    fn mutable_crossing(
        crossing: &Crossing<Native>,
        receive: Receive,
        package: &Package,
    ) -> Result<Option<Self>> {
        match crossing {
            Crossing::Encoded(encoded) => {
                if receive != Receive::ByMutRef {
                    return Ok(None);
                }
                match encoded.shape() {
                    native::BufferShape::Writeback => Ok(Some(Self {
                        annotation: TypeHint::from_type_ref(encoded.ty(), package)?
                            .into_annotation(),
                        value: ReturnedValue::from_encoded_codec(encoded.write().root(), package)?,
                    })),
                    _ => Err(Error::UnsupportedTarget {
                        target: "python",
                        shape: "mutable encoded parameter",
                    }),
                }
            }
            Crossing::DirectVec { element, .. } => match receive {
                Receive::ByMutRef => Ok(Some(Self {
                    annotation: TypeHint::from_direct_vector_parameter(element, package)?
                        .into_annotation(),
                    value: ReturnedValue::Native,
                })),
                _ => Ok(None),
            },
            Crossing::Custom { representation, .. } => {
                Self::mutable_crossing(representation, receive, package)
            }
            Crossing::Direct(_)
            | Crossing::Handle { .. }
            | Crossing::ScalarOption { .. }
            | Crossing::Closure(_) => Ok(None),
        }
    }
}

pub enum ReturnedValue {
    Void,
    Native,
    ClassHandle(Identifier),
    Wire(Expression),
}

impl ReturnedValue {
    pub fn class_handle(class_name: Identifier) -> Self {
        Self::ClassHandle(class_name)
    }

    pub fn from_plan(plan: Option<&Crossing<Native>>, package: &Package) -> Result<Self> {
        let Some(crossing) = plan else {
            return Ok(Self::Void);
        };
        match crossing {
            Crossing::Direct(_) | Crossing::ScalarOption { .. } | Crossing::DirectVec { .. } => {
                Ok(Self::Native)
            }
            Crossing::Encoded(encoded) => match encoded.shape() {
                native::BufferShape::Buffer => {
                    let codec = encoded.read();
                    if package.has_native_encoded_crossing(codec.root())? {
                        Ok(Self::Native)
                    } else {
                        match EncodedCrossing::of(codec.root()) {
                            EncodedCrossing::Utf8Text | EncodedCrossing::Bytes => Ok(Self::Native),
                            EncodedCrossing::WireBytes => Self::from_encoded_plan(codec, package),
                        }
                    }
                }
                _ => Err(Error::UnsupportedTarget {
                    target: "python",
                    shape: "unknown return stub",
                }),
            },
            Crossing::Handle {
                target, presence, ..
            } => match (target, presence) {
                (HandleTarget::Class(class_id), HandlePresence::Required) => {
                    Ok(Self::class_handle(package.class_name(class_id)?))
                }
                _ => Ok(Self::Native),
            },
            Crossing::Closure(_) => Err(Error::UnsupportedTarget {
                target: "python",
                shape: "closure return",
            }),
            Crossing::Custom { representation, .. } => {
                Self::from_plan(Some(representation), package)
            }
        }
    }

    pub fn statement(&self, native_call: Expression) -> Result<Statement> {
        match self {
            Self::Void => Ok(Statement::expression(native_call)),
            Self::Native | Self::ClassHandle(_) | Self::Wire(_) => {
                self.expression(native_call).map(Statement::return_value)
            }
        }
    }

    pub fn expression(&self, native_call: Expression) -> Result<Expression> {
        match self {
            Self::Void | Self::Native => Ok(native_call),
            Self::ClassHandle(class_name) => Ok(Expression::call(
                CallExpression::new(Expression::attribute(
                    Expression::identifier(class_name.clone()),
                    Identifier::parse("_from_handle")?,
                ))
                .positional(native_call),
            )),
            Self::Wire(decode) => Ok(Expression::call(
                CallExpression::new(Expression::identifier(Identifier::parse(
                    "_boltffi_read_wire",
                )?))
                .positional(native_call)
                .positional(Expression::lambda(
                    Identifier::parse("reader")?,
                    decode.clone(),
                )),
            )),
        }
    }

    pub fn uses_wire_helpers(&self) -> bool {
        matches!(self, Self::Wire(_))
    }

    pub fn awaited_statement(&self, wait_call: Expression) -> Result<Vec<Statement>> {
        let value = Identifier::parse("__boltffi_value")?;
        let awaited = Expression::await_value(wait_call);
        match self {
            Self::Void => Ok(vec![Statement::expression(awaited)]),
            Self::Native => Ok(vec![Statement::return_value(awaited)]),
            Self::ClassHandle(_) | Self::Wire(_) => Ok(vec![
                Statement::assign(value.clone(), awaited),
                Statement::return_value(self.expression(Expression::identifier(value))?),
            ]),
        }
    }

    fn from_encoded_plan(codec: &ReadPlan, package: &Package) -> Result<Self> {
        CodecExpression::read_return(codec, package)
            .map(|decode| Self::Wire(decode.into_expression()))
    }

    fn from_encoded_codec(codec: &CodecNode, package: &Package) -> Result<Self> {
        CodecExpression::read_codec(codec, package)
            .map(|decode| Self::Wire(decode.into_expression()))
    }
}
