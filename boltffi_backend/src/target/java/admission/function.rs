use boltffi_binding::{
    Crossing, DirectValueType, FunctionDecl, HandlePresence, HandleTarget, Native, Receive,
    Signature, native,
};

use crate::{
    core::{Error, Result},
    target::{
        java::{JavaHost, primitive::Primitive},
        jvm::method::{Parameter as JvmParameter, Parameters as JvmParameters, SlotWidth},
    },
};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum FunctionShape {
    Supported,
    Receiver,
    AsyncProtocol,
    ParameterSlots,
    PrimitiveParameter,
    EncodedParameter,
    MutableDirectParameter,
    MutableEncodedParameter,
    HandleParameter,
    PrimitiveReturn,
    HandleReturn,
    ScalarOptionReturn,
    ClosureReturn,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ReceiverSupport {
    Forbidden,
    Direct,
    Encoded,
    Handle(native::HandleCarrier),
}

#[derive(Clone, Copy)]
struct CarrierWidth(SlotWidth);

impl JvmParameter for CarrierWidth {
    fn slot_width(&self) -> SlotWidth {
        self.0
    }
}

impl FunctionShape {
    pub fn classify(declaration: &FunctionDecl<Native>) -> Self {
        let callable = declaration.callable();
        Self::classify_callable(callable, ReceiverSupport::Forbidden)
    }

    pub fn classify_callable(
        callable: &Signature<Native>,
        receiver_support: ReceiverSupport,
    ) -> Self {
        let receiver = callable.receiver();
        let parameter = receiver
            .filter(|_| !matches!(receiver_support, ReceiverSupport::Forbidden))
            .map(|_| {
                Ok(match receiver_support {
                    ReceiverSupport::Direct => vec![CarrierWidth(SlotWidth::Single)],
                    ReceiverSupport::Encoded => vec![
                        CarrierWidth(SlotWidth::Single),
                        CarrierWidth(SlotWidth::Single),
                    ],
                    ReceiverSupport::Handle(carrier) => {
                        return Primitive::from_handle_carrier(carrier)
                            .map(|primitive| vec![CarrierWidth(primitive.slot_width())])
                            .map_err(|_| Self::HandleParameter);
                    }
                    ReceiverSupport::Forbidden => Vec::new(),
                })
            })
            .into_iter()
            .chain(
                callable
                    .params()
                    .iter()
                    .map(|parameter| parameter_widths(parameter.crossing(), parameter.receive())),
            )
            .collect::<std::result::Result<Vec<_>, _>>()
            .and_then(|parameters| {
                JvmParameters::for_static(parameters.into_iter().flatten().collect())
                    .map_err(|_| Self::ParameterSlots)
            })
            .err();
        let returns = return_shape(callable.returns());
        [
            (receiver.is_some() && matches!(receiver_support, ReceiverSupport::Forbidden))
                .then_some(Self::Receiver),
            matches!(
                callable.execution(),
                Some(protocol) if !matches!(protocol, native::AsyncProtocol::PollHandle { .. })
            )
            .then_some(Self::AsyncProtocol),
            parameter,
            (!returns.is_supported()).then_some(returns),
        ]
        .into_iter()
        .flatten()
        .next()
        .unwrap_or(Self::Supported)
    }

    pub fn require_supported(self) -> Result<()> {
        self.unsupported_reason().map_or(Ok(()), |shape| {
            Err(Error::UnsupportedTarget {
                target: match self {
                    Self::ParameterSlots => "jvm",
                    _ => "java",
                },
                shape,
            })
        })
    }

    pub fn unexpected_shape() -> Error {
        JavaHost::broken_bridge_contract(
            "Java function shape is admitted before signature rendering",
        )
    }

    pub const fn unsupported_reason(self) -> Option<&'static str> {
        match self {
            Self::Supported => None,
            Self::Receiver => Some("free function receiver"),
            Self::AsyncProtocol => Some("asynchronous function protocol"),
            Self::ParameterSlots => Some("method parameter slots exceed 255 units"),
            Self::PrimitiveParameter => Some("primitive Java representation"),
            Self::EncodedParameter => Some("encoded function parameter"),
            Self::MutableDirectParameter => Some("mutable direct function parameter"),
            Self::MutableEncodedParameter => Some("mutable encoded function parameter"),
            Self::HandleParameter => Some("handle function parameter"),
            Self::PrimitiveReturn => Some("primitive Java representation"),
            Self::HandleReturn => Some("handle function return"),
            Self::ScalarOptionReturn => Some("scalar option function return"),
            Self::ClosureReturn => Some("closure function return"),
        }
    }

    const fn is_supported(self) -> bool {
        matches!(self, Self::Supported)
    }
}

fn parameter_widths(
    crossing: &Crossing<Native>,
    receive: Receive,
) -> std::result::Result<Vec<CarrierWidth>, FunctionShape> {
    match crossing {
        Crossing::Direct(_) if receive == Receive::ByMutRef => {
            Err(FunctionShape::MutableDirectParameter)
        }
        Crossing::Direct(DirectValueType::Primitive(primitive)) => Primitive::try_from(*primitive)
            .map(|primitive| vec![CarrierWidth(primitive.slot_width())])
            .map_err(|_| FunctionShape::PrimitiveParameter),
        Crossing::Direct(DirectValueType::Record(_) | DirectValueType::Enum(_)) => {
            Ok(vec![CarrierWidth(SlotWidth::Single)])
        }
        Crossing::Encoded(_) if receive == Receive::ByMutRef => {
            Err(FunctionShape::MutableEncodedParameter)
        }
        Crossing::Encoded(encoded) => match encoded.shape() {
            native::BufferShape::Span => Ok(vec![
                CarrierWidth(SlotWidth::Single),
                CarrierWidth(SlotWidth::Single),
            ]),
            _ => Err(FunctionShape::EncodedParameter),
        },
        Crossing::Handle {
            target: HandleTarget::Class(_) | HandleTarget::Callback(_),
            carrier,
            presence: HandlePresence::Required | HandlePresence::Nullable,
        } => Primitive::from_handle_carrier(*carrier)
            .map(|primitive| vec![CarrierWidth(primitive.slot_width())])
            .map_err(|_| FunctionShape::HandleParameter),
        Crossing::Handle { .. } => Err(FunctionShape::HandleParameter),
        Crossing::ScalarOption { .. } | Crossing::DirectVec { .. } => {
            Ok(vec![CarrierWidth(SlotWidth::Single)])
        }
        Crossing::Closure(_) => Ok(vec![CarrierWidth(SlotWidth::Double)]),
        Crossing::Custom { representation, .. } => parameter_widths(representation, receive),
    }
}

fn return_shape(returns: Option<&Crossing<Native>>) -> FunctionShape {
    returns.map_or(FunctionShape::Supported, |crossing| match crossing {
        Crossing::Direct(DirectValueType::Primitive(primitive))
            if Primitive::try_from(*primitive).is_err() =>
        {
            FunctionShape::PrimitiveReturn
        }
        Crossing::Direct(_) | Crossing::Encoded(_) | Crossing::DirectVec { .. } => {
            FunctionShape::Supported
        }
        Crossing::Handle {
            target: HandleTarget::Class(_) | HandleTarget::Callback(_),
            carrier,
            presence: HandlePresence::Required | HandlePresence::Nullable,
        } if Primitive::from_handle_carrier(*carrier).is_ok() => FunctionShape::Supported,
        Crossing::Handle { .. } => FunctionShape::HandleReturn,
        Crossing::ScalarOption { primitive, .. } => match Primitive::try_from(*primitive).is_ok() {
            true => FunctionShape::Supported,
            false => FunctionShape::ScalarOptionReturn,
        },
        Crossing::Closure(_) => FunctionShape::ClosureReturn,
        Crossing::Custom { representation, .. } => return_shape(Some(representation)),
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use boltffi_ast::PackageInfo;
    use boltffi_binding::{DeclarationRef, Native, lower};

    use super::FunctionShape;

    #[test]
    fn classifies_the_complete_primitive_function_boundary() {
        let file = syn::parse_str(
            r#"
            #[repr(C)]
            #[data]
            pub struct Point {
                pub value: i32,
            }

            #[repr(u8)]
            #[data]
            pub enum Mode {
                Fast = 1,
                Slow = 2,
            }

            #[export]
            pub struct Engine {
                value: i32,
            }

            #[export]
            impl Engine {
                pub fn new(value: i32) -> Self {
                    Self { value }
                }
            }

            #[export]
            pub fn primitive(value: i32) -> i32 { value }

            #[export]
            pub fn encoded_parameter(value: String) {}

            #[export]
            pub fn record_parameter(value: Point) {}

            #[export]
            pub fn enum_parameter(value: Mode) {}

            #[export]
            pub fn handle_parameter(value: Engine) {}

            #[export]
            pub fn option_parameter(value: Option<i32>) {}

            #[export]
            pub fn vector_parameter(value: Vec<i32>) {}

            #[export]
            pub fn encoded_return() -> String { unimplemented!() }

            #[export]
            pub fn record_return() -> Point { unimplemented!() }

            #[export]
            pub fn enum_return() -> Mode { unimplemented!() }

            #[export]
            pub fn handle_return() -> Engine { unimplemented!() }

            #[export]
            pub fn option_return() -> Option<i32> { None }

            #[export]
            pub fn vector_return() -> Vec<i32> { Vec::new() }
            "#,
        )
        .expect("valid Java function boundary fixture");
        let source = boltffi_test_source::scan_file(file, PackageInfo::new("demo", None))
            .expect("Java function boundary fixture scans");
        let bindings = lower::<Native>(&boltffi_testing::compiled(source))
            .expect("Java function boundary fixture lowers");
        let shapes = bindings
            .decls()
            .iter()
            .filter_map(|declaration| match DeclarationRef::from(declaration) {
                DeclarationRef::Function(function) => Some((
                    function
                        .name()
                        .source_spelling()
                        .expect("function source spelling"),
                    FunctionShape::classify(function).unsupported_reason(),
                )),
                _ => None,
            })
            .collect::<BTreeMap<_, _>>();

        assert_eq!(
            shapes,
            BTreeMap::from([
                ("encoded_parameter", None),
                ("encoded_return", None),
                ("enum_parameter", None),
                ("enum_return", None),
                ("handle_parameter", None),
                ("handle_return", None),
                ("option_parameter", None),
                ("option_return", None),
                ("primitive", None),
                ("record_parameter", None),
                ("record_return", None),
                ("vector_parameter", None),
                ("vector_return", None),
            ])
        );
    }
}
