use crate::expansion::error::{Error, FLOAT_MAP_KEY};
use boltffi_binding::{CodecNode, Primitive};

const MAX_TUPLE_ARITY: usize = 12;

pub fn require_runtime_wire(codec: &CodecNode) -> Result<(), Error> {
    match codec {
        CodecNode::Primitive(_)
        | CodecNode::String
        | CodecNode::Utf8String
        | CodecNode::InternedString { .. }
        | CodecNode::Bytes
        | CodecNode::RawBytes
        | CodecNode::DirectRecord(_)
        | CodecNode::EncodedRecord(_)
        | CodecNode::CStyleEnum(_)
        | CodecNode::DataEnum(_)
        | CodecNode::Custom { .. }
        | CodecNode::Builtin(_) => Ok(()),
        CodecNode::Optional(inner) | CodecNode::Sequence { element: inner, .. } => {
            require_runtime_wire(inner)
        }
        CodecNode::Result { ok, err } => {
            require_runtime_wire(ok)?;
            require_runtime_wire(err)
        }
        CodecNode::Tuple(elements) if elements.len() <= MAX_TUPLE_ARITY => {
            elements.iter().try_for_each(require_runtime_wire)
        }
        CodecNode::Tuple(_) => Err(Error::UnsupportedExpansion("encoded tuple arity")),
        CodecNode::Map { key, value, .. } => {
            require_map_key(key)?;
            require_runtime_wire(value)
        }
        CodecNode::ClassHandle(_) | CodecNode::CallbackHandle(_) => Err(Error::message(
            "a class or callback trait object crosses only on its own, not in a field or \
             inside a `Vec`, tuple, or map",
        )),
    }
}

fn require_map_key(codec: &CodecNode) -> Result<(), Error> {
    match codec {
        CodecNode::Primitive(Primitive::F32 | Primitive::F64) => Err(Error::message(FLOAT_MAP_KEY)),
        CodecNode::Custom { .. } => Err(Error::UnsupportedExpansion("custom encoded map key")),
        CodecNode::Map { .. } => Err(Error::UnsupportedExpansion("nested encoded map key")),
        CodecNode::Optional(inner) | CodecNode::Sequence { element: inner, .. } => {
            require_map_key(inner)
        }
        CodecNode::Result { ok, err } => {
            require_map_key(ok)?;
            require_map_key(err)
        }
        CodecNode::Tuple(elements) if elements.len() <= MAX_TUPLE_ARITY => {
            elements.iter().try_for_each(require_map_key)
        }
        CodecNode::Tuple(_) => Err(Error::UnsupportedExpansion("encoded tuple arity")),
        CodecNode::Primitive(_)
        | CodecNode::String
        | CodecNode::Utf8String
        | CodecNode::RawBytes
        | CodecNode::InternedString { .. }
        | CodecNode::Bytes
        | CodecNode::DirectRecord(_)
        | CodecNode::EncodedRecord(_)
        | CodecNode::CStyleEnum(_)
        | CodecNode::DataEnum(_)
        | CodecNode::ClassHandle(_)
        | CodecNode::CallbackHandle(_)
        | CodecNode::Builtin(_) => require_runtime_wire(codec),
    }
}
