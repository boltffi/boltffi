use boltffi_binding::{Crossing, DirectValueType, HandlePresence, HandleTarget, Native, native};

use crate::{
    bridge::{c::Identifier, python_cext::PythonCExtBridgeContract},
    core::{Error, RenderContext, Result},
    target::python::{
        codec::EncodedCrossing,
        cpython::{
            codec as native_codec,
            render::{direct, direct_vector, primitive},
        },
    },
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Conversion {
    pub void: bool,
    converter: Option<Identifier>,
    primitive: Option<primitive::Runtime>,
    owned_buffer: Option<OwnedBuffer>,
}

impl Conversion {
    pub fn from_plan(
        plan: Option<&Crossing<Native>>,
        bridge: &PythonCExtBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        Renderer { bridge, context }.crossing(plan)
    }

    pub fn primitive(&self) -> Option<primitive::Runtime> {
        self.primitive
    }

    pub fn owned_buffer(&self) -> Option<OwnedBuffer> {
        self.owned_buffer.clone()
    }

    pub fn direct_vector_element(&self) -> Option<direct_vector::Element> {
        match &self.owned_buffer {
            Some(OwnedBuffer::DirectVector(element)) => Some((**element).clone()),
            Some(
                OwnedBuffer::RawWire
                | OwnedBuffer::Utf8Text
                | OwnedBuffer::Bytes
                | OwnedBuffer::Native(_),
            )
            | None => None,
        }
    }

    pub fn native_sequence(&self) -> Option<native_codec::NativeSequence> {
        self.owned_buffer
            .as_ref()
            .and_then(OwnedBuffer::native_sequence)
    }

    pub fn is_void(&self) -> bool {
        self.void
    }

    pub fn converter(&self) -> &Identifier {
        self.converter
            .as_ref()
            .expect("non-void return conversion has a converter")
    }

    pub fn from_owned_buffer(buffer: OwnedBuffer) -> Result<Self> {
        Ok(Self {
            void: false,
            converter: Some(buffer.converter()?),
            primitive: None,
            owned_buffer: Some(buffer),
        })
    }
}

struct Renderer<'render> {
    bridge: &'render PythonCExtBridgeContract,
    context: &'render RenderContext<'render, Native>,
}

impl<'render> Renderer<'render> {
    fn direct_type(&self, ty: &DirectValueType) -> Result<Conversion> {
        Self::direct_slot(direct::NativeSlot::from_direct_value(
            ty,
            self.bridge,
            self.context,
        )?)
    }

    fn direct_slot(direct: direct::NativeSlot) -> Result<Conversion> {
        Ok(Conversion {
            void: false,
            converter: Some(direct.boxer().clone()),
            primitive: direct.primitive(),
            owned_buffer: None,
        })
    }

    fn handle_type(
        &self,
        target: &HandleTarget,
        carrier: native::HandleCarrier,
        presence: HandlePresence,
    ) -> Result<Conversion> {
        match (target, presence) {
            (HandleTarget::Class(_), HandlePresence::Required) => {
                let carrier = primitive::Runtime::native_handle(carrier)?;
                Ok(Conversion {
                    void: false,
                    converter: Some(carrier.boxer()?),
                    primitive: Some(carrier),
                    owned_buffer: None,
                })
            }
            (HandleTarget::Callback(_), _) => Ok(Conversion {
                void: false,
                converter: Some(Identifier::parse("boltffi_python_box_callback_handle")?),
                primitive: None,
                owned_buffer: None,
            }),
            (HandleTarget::Class(_), HandlePresence::Nullable) => Err(Error::UnsupportedTarget {
                target: "python",
                shape: "nullable class handle return",
            }),
            (HandleTarget::Stream(_), _) => Err(Error::UnsupportedTarget {
                target: "python",
                shape: "stream handle return",
            }),
        }
    }
}

impl<'render> Renderer<'render> {
    fn crossing(&self, crossing: Option<&Crossing<Native>>) -> Result<Conversion> {
        let Some(crossing) = crossing else {
            return Ok(Conversion {
                void: true,
                converter: None,
                primitive: None,
                owned_buffer: None,
            });
        };
        match crossing {
            Crossing::Direct(ty) => self.direct_type(ty),
            Crossing::Encoded(encoded) => match encoded.shape() {
                native::BufferShape::Buffer => {
                    let codec = encoded.read();
                    Conversion::from_owned_buffer(
                        match native_codec::NativeCodec::from_node(codec.root(), self.context)? {
                            Some(native) => OwnedBuffer::Native(Box::new(native)),
                            None => match EncodedCrossing::of(codec.root()) {
                                EncodedCrossing::Utf8Text => OwnedBuffer::Utf8Text,
                                EncodedCrossing::Bytes => OwnedBuffer::Bytes,
                                EncodedCrossing::WireBytes => OwnedBuffer::RawWire,
                            },
                        },
                    )
                }
                _ => Err(Error::UnsupportedTarget {
                    target: "python",
                    shape: "non-primitive return",
                }),
            },
            Crossing::Handle {
                target,
                carrier,
                presence,
            } => self.handle_type(target, *carrier, *presence),
            Crossing::ScalarOption { primitive, .. } => {
                Self::direct_slot(direct::NativeSlot::from_option(*primitive)?)
            }
            Crossing::DirectVec { element, .. } => {
                Conversion::from_owned_buffer(OwnedBuffer::DirectVector(Box::new(
                    direct_vector::Element::from_element(element, self.bridge, self.context)?,
                )))
            }
            Crossing::Closure(_) => Err(Error::UnsupportedTarget {
                target: "python",
                shape: "closure return",
            }),
            Crossing::Custom { representation, .. } => self.crossing(Some(representation)),
        }
    }
}

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum OwnedBuffer {
    RawWire,
    Utf8Text,
    Bytes,
    DirectVector(Box<direct_vector::Element>),
    Native(Box<native_codec::NativeCodec>),
}

impl OwnedBuffer {
    pub fn converter(&self) -> Result<Identifier> {
        match self {
            Self::RawWire => Identifier::parse("boltffi_python_decode_owned_raw_wire"),
            Self::Utf8Text => Identifier::parse("boltffi_python_decode_owned_utf8"),
            Self::Bytes => Identifier::parse("boltffi_python_decode_owned_bytes"),
            Self::DirectVector(element) => Ok(element.vector_decoder().clone()),
            Self::Native(codec) => Ok(codec.decoder().clone()),
        }
    }

    pub fn native_sequence(&self) -> Option<native_codec::NativeSequence> {
        match self {
            Self::Native(codec) => codec.sequence().cloned(),
            Self::RawWire | Self::Utf8Text | Self::Bytes | Self::DirectVector(_) => None,
        }
    }
}
