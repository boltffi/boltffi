use boltffi_binding::{CodecNode, OwnedWireEncoding};
use proc_macro2::TokenStream;
use quote::quote;

use crate::expansion::error::Error;

pub struct Value<'lowered> {
    codec: &'lowered CodecNode,
}

impl<'lowered> Value<'lowered> {
    pub const fn new(codec: &'lowered CodecNode) -> Self {
        Self { codec }
    }

    pub fn buffer(&self, value: TokenStream) -> Result<TokenStream, Error> {
        super::require_runtime_wire(self.codec)?;
        Ok(Self::owned_buffer(self.codec.owned_wire_encoding(), value))
    }

    fn owned_buffer(encoding: OwnedWireEncoding, value: TokenStream) -> TokenStream {
        match encoding {
            OwnedWireEncoding::String => {
                quote! { ::boltffi::__private::FfiBuf::wire_encode_owned_string(#value) }
            }
            OwnedWireEncoding::Utf8String => {
                quote! { ::boltffi::__private::FfiBuf::from_vec(#value.into_bytes()) }
            }
            OwnedWireEncoding::Bytes => {
                quote! { ::boltffi::__private::FfiBuf::wire_encode_owned_bytes(#value) }
            }
            OwnedWireEncoding::RawBytes => {
                quote! { ::boltffi::__private::FfiBuf::from_vec(#value) }
            }
            OwnedWireEncoding::Generic => quote! {
                ::boltffi::__private::FfiBuf::from_vec(
                    ::boltffi::__private::wire::WireEncode::<_>::into_wire_bytes(#value)
                )
            },
        }
    }
}
