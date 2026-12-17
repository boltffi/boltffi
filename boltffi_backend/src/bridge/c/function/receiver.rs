use boltffi_binding::{Native, Receive, SurfaceLower, native};

use crate::core::{Error, Result};

use super::{C_BRIDGE_LAYER, Parameter, ParameterKind, Type};

/// The C parameter a method's receiver crosses as, chosen per receive mode.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ReceiverParameter {
    /// A class handle, the same for every receive mode.
    Handle(Parameter),
    /// A direct record: the value itself, or one pointer to it when the
    /// method borrows it mutably.
    Record(Type),
    /// A C-style enum: the value itself, or one pointer to it when the
    /// method borrows it mutably.
    Scalar(Type),
    /// An encoded record or data enum, in the shape lowering gives an encoded
    /// receiver.
    Encoded,
}

impl ReceiverParameter {
    pub fn parameters(&self, receive: Receive) -> Result<Vec<Parameter>> {
        let by_pointer = |value: &Type| match receive {
            Receive::ByMutRef => Type::MutPointer(Box::new(value.clone())),
            _ => value.clone(),
        };
        let receiver = match self {
            Self::Handle(handle) => return Ok(vec![handle.clone()]),
            Self::Record(value) => ParameterKind::Record(by_pointer(value)),
            Self::Scalar(value) => ParameterKind::Scalar(by_pointer(value)),
            Self::Encoded => ParameterKind::Encoded(
                match <Native as SurfaceLower>::received_encoded_shape(receive) {
                    native::BufferShape::Span => Type::Span,
                    native::BufferShape::Writeback => Type::MutPointer(Box::new(Type::Writeback)),
                    _ => {
                        return Err(Error::UnexpectedBindingShape {
                            layer: C_BRIDGE_LAYER,
                            shape: "encoded receiver shape",
                        });
                    }
                },
            ),
        };
        Ok(vec![Parameter::new("receiver", receiver)?])
    }
}
