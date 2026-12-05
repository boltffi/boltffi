use boltffi_ast::TypeExpr;
use boltffi_binding::CodecNode;
use proc_macro2::TokenStream;
use quote::quote;
use syn::Type;

use crate::expansion::{error::Error, rust_api};

pub struct Value<'lowered> {
    codec: &'lowered CodecNode,
}

pub struct Bytes {
    rust_type: Type,
    source: TypeExpr,
    bytes: TokenStream,
    failure: TokenStream,
}

impl<'lowered> Value<'lowered> {
    pub const fn new(codec: &'lowered CodecNode) -> Self {
        Self { codec }
    }

    pub fn expression(&self, bytes: Bytes) -> Result<TokenStream, Error> {
        super::require_runtime_wire(self.codec)?;
        rust_api::IncomingEncodedType::new(&bytes.source).require_supported()?;
        let rust_type = &bytes.rust_type;
        let bytes_expr = bytes.bytes;
        let failure = bytes.failure;
        Ok(quote! {
            match ::boltffi::__private::wire::decode::<#rust_type, _>(#bytes_expr) {
                Ok(value) => value,
                Err(error) => {
                    #failure
                }
            }
        })
    }
}

impl Bytes {
    pub fn new(
        rust_type: &Type,
        source: &TypeExpr,
        bytes: TokenStream,
        failure: TokenStream,
    ) -> Self {
        Self {
            rust_type: rust_type.clone(),
            source: source.clone(),
            bytes,
            failure,
        }
    }
}
