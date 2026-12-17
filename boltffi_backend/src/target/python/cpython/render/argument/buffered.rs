use crate::{
    bridge::c::{ArgumentList, Expression, Identifier, TypeFragment},
    core::{Error, Result},
    target::python::cpython::{
        codec,
        render::{direct_vector, result},
    },
};

#[derive(Clone)]
pub enum BufferedArgument {
    RegisteredObject(RegisteredObject),
    RawWire,
    Utf8Text,
    Bytes,
    DirectVector(direct_vector::Element),
    Native(codec::NativeCodec),
}

impl BufferedArgument {
    pub fn parser(&self) -> Result<Identifier> {
        match self {
            Self::RegisteredObject(registered) => Ok(registered.parser.clone()),
            Self::RawWire => Identifier::parse("boltffi_python_wire_raw"),
            Self::Utf8Text => Identifier::parse("boltffi_python_wire_string"),
            Self::Bytes => Identifier::parse("boltffi_python_wire_bytes"),
            Self::DirectVector(element) => Ok(element.vector_parser().clone()),
            Self::Native(codec) => Ok(codec.encoder().clone()),
        }
    }

    pub fn span_arg(&self, pointer: &Identifier, length: &Identifier) -> Expression {
        Expression::span(
            Expression::identifier(pointer.clone()),
            Expression::identifier(length.clone()),
        )
    }

    pub fn span_mut_arg(&self, pointer: &Identifier, length: &Identifier) -> Expression {
        Expression::span_mut(
            Expression::cast(
                TypeFragment::new("uint8_t *"),
                Expression::identifier(pointer.clone()),
            ),
            Expression::identifier(length.clone()),
        )
    }

    pub fn mutation_output(
        &self,
        name: &Identifier,
        pointer: &Identifier,
        length: &Identifier,
    ) -> Result<Option<MutationOutput>> {
        match self {
            Self::RegisteredObject(registered) => Ok(Some(MutationOutput::replaced(
                Identifier::parse(format!("{name}_writeback"))?,
                registered.owned_decoder.clone(),
                None,
            ))),
            Self::RawWire => Ok(Some(MutationOutput::replaced(
                Identifier::parse(format!("{name}_writeback"))?,
                result::OwnedBuffer::RawWire.converter()?,
                Some(result::OwnedBuffer::RawWire),
            ))),
            Self::DirectVector(element) if element.runtime_primitive().is_some() => Ok(Some(
                MutationOutput::direct_vector(pointer.clone(), length.clone(), element),
            )),
            Self::Utf8Text | Self::Bytes | Self::DirectVector(_) | Self::Native(_) => {
                Err(Error::UnsupportedTarget {
                    target: "python",
                    shape: "mutable encoded parameter",
                })
            }
        }
    }

    pub fn direct_vector_element(&self) -> Option<direct_vector::Element> {
        match self {
            Self::DirectVector(element) => Some(element.clone()),
            Self::RegisteredObject(_)
            | Self::RawWire
            | Self::Utf8Text
            | Self::Bytes
            | Self::Native(_) => None,
        }
    }

    pub fn native_sequence(&self) -> Option<codec::NativeSequence> {
        match self {
            Self::Native(codec) => codec.sequence().cloned(),
            Self::RegisteredObject(_)
            | Self::RawWire
            | Self::Utf8Text
            | Self::Bytes
            | Self::DirectVector(_) => None,
        }
    }

    pub fn is_raw_wire(&self) -> bool {
        matches!(self, Self::RawWire)
    }

    pub fn is_utf8_text(&self) -> bool {
        matches!(self, Self::Utf8Text)
    }

    pub fn is_bytes(&self) -> bool {
        matches!(self, Self::Bytes)
    }
}

#[derive(Clone)]
pub struct RegisteredObject {
    parser: Identifier,
    owned_decoder: Identifier,
}

impl RegisteredObject {
    pub fn new(parser: Identifier, owned_decoder: Identifier) -> Self {
        Self {
            parser,
            owned_decoder,
        }
    }
}

/// The value a mutating call hands back to Python: either decoded from
/// the bytes Rust wrote into an `FfiWriteback`, or boxed from a value Rust
/// wrote in place.
#[derive(Clone)]
pub struct MutationOutput {
    writeback: Option<Identifier>,
    conversion: Expression,
    owned_buffer: Option<result::OwnedBuffer>,
}

impl MutationOutput {
    fn replaced(
        writeback: Identifier,
        decoder: Identifier,
        owned_buffer: Option<result::OwnedBuffer>,
    ) -> Self {
        Self {
            conversion: Expression::call(
                decoder,
                ArgumentList::from_iter([Expression::member(
                    Expression::identifier(writeback.clone()),
                    "output",
                )]),
            ),
            writeback: Some(writeback),
            owned_buffer,
        }
    }

    pub(super) fn in_place(value: Identifier, boxer: Identifier) -> Self {
        Self {
            writeback: None,
            conversion: Expression::call(
                boxer,
                ArgumentList::from_iter([Expression::identifier(value)]),
            ),
            owned_buffer: None,
        }
    }

    fn direct_vector(
        pointer: Identifier,
        length: Identifier,
        element: &direct_vector::Element,
    ) -> Self {
        Self {
            writeback: None,
            conversion: Expression::call(
                element.vector_boxer().clone(),
                ArgumentList::from_iter([
                    Expression::cast(
                        TypeFragment::new(format!("const {} *", element.c_type())),
                        Expression::identifier(pointer),
                    ),
                    Expression::identifier(length),
                ]),
            ),
            owned_buffer: None,
        }
    }

    pub fn writeback(&self) -> Option<&Identifier> {
        self.writeback.as_ref()
    }

    pub fn conversion(&self) -> &Expression {
        &self.conversion
    }

    pub fn owned_buffer(&self) -> Option<result::OwnedBuffer> {
        self.owned_buffer.clone()
    }
}
