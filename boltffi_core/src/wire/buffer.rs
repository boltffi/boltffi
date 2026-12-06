use crate::wire::decode::{DecodeError, WireDecode};
use crate::wire::encode::WireEncode;

/// Encodes one value into owned wire bytes.
pub fn encode<T: WireEncode<Home> + ?Sized, Home>(value: &T) -> Vec<u8> {
    let mut data = vec![0u8; value.wire_size()];
    value.encode_to(&mut data);
    data
}

/// Decodes one value from wire bytes. Trailing bytes are ignored.
pub fn decode<T: WireDecode<Home>, Home>(data: &[u8]) -> Result<T, DecodeError> {
    T::decode_from(data).map(|(value, _)| value)
}

/// Owned bytes of one wire-encoded value.
pub struct WireBuffer {
    data: Vec<u8>,
}

impl WireBuffer {
    /// Encodes `value` into a new buffer.
    pub fn new<T: WireEncode<Home> + ?Sized, Home>(value: &T) -> Self {
        Self {
            data: encode(value),
        }
    }

    /// Wraps bytes received from the boundary.
    pub fn from_bytes(data: Vec<u8>) -> Self {
        Self { data }
    }

    /// Decodes the buffer back into a value.
    pub fn decode<T: WireDecode<Home>, Home>(&self) -> Result<T, DecodeError> {
        decode(&self.data)
    }

    /// The encoded bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.data
    }

    /// Takes the encoded bytes.
    pub fn into_bytes(self) -> Vec<u8> {
        self.data
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_decode_helpers() {
        let original = vec!["hello".to_string(), "world".to_string()];
        let bytes = encode(&original);
        let decoded: Vec<String> = decode(&bytes).unwrap();
        assert_eq!(decoded, original);
    }

    #[test]
    fn primitive_roundtrip() {
        let bytes = encode(&42i32);
        assert_eq!(bytes.len(), 4);
        assert_eq!(decode::<i32, ()>(&bytes).unwrap(), 42);
    }
}
