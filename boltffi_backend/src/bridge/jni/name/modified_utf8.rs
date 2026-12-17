use crate::bridge::c::Literal;

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ModifiedUtf8 {
    bytes: Vec<u8>,
    utf8: Vec<u8>,
}

impl ModifiedUtf8 {
    pub fn new(value: &str) -> Self {
        let bytes =
            value
                .encode_utf16()
                .fold(Vec::with_capacity(value.len()), |mut bytes, code_unit| {
                    match code_unit {
                        0 => bytes.extend([0xc0, 0x80]),
                        0x0001..=0x007f => bytes.push(code_unit as u8),
                        0x0080..=0x07ff => bytes.extend([
                            0xc0 | ((code_unit >> 6) as u8),
                            0x80 | ((code_unit & 0x3f) as u8),
                        ]),
                        _ => bytes.extend([
                            0xe0 | ((code_unit >> 12) as u8),
                            0x80 | (((code_unit >> 6) & 0x3f) as u8),
                            0x80 | ((code_unit & 0x3f) as u8),
                        ]),
                    }
                    bytes
                });
        Self {
            bytes,
            utf8: value.as_bytes().to_vec(),
        }
    }

    pub fn lookup(&self) -> Literal {
        Literal::byte_string(&self.bytes)
    }

    pub fn diagnostic(&self) -> Literal {
        Literal::byte_string(&self.utf8)
    }
}

#[cfg(test)]
mod tests {
    use super::ModifiedUtf8;

    #[test]
    fn renders_jni_modified_utf8_as_unambiguous_c_bytes() {
        assert_eq!(
            ModifiedUtf8::new("A\0😀??/").lookup().to_string(),
            "\"A\\300\\200\\355\\240\\275\\355\\270\\200\\077\\077/\""
        );
    }

    #[test]
    fn separates_modified_utf8_lookups_from_utf8_diagnostics() {
        let text = ModifiedUtf8::new("class_𐐀😀");

        assert_eq!(
            text.lookup().to_string(),
            "\"class_\\355\\240\\201\\355\\260\\200\\355\\240\\275\\355\\270\\200\""
        );
        assert_eq!(
            text.diagnostic().to_string(),
            "\"class_\\360\\220\\220\\200\\360\\237\\230\\200\""
        );
    }
}
