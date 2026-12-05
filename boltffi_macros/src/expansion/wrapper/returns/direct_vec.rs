use proc_macro2::TokenStream;
use quote::quote;
use syn::Type;

use crate::expansion::wrapper::projection::TypeCrossing;

pub struct IncomingInput {
    rust_element: Type,
    value: TokenStream,
}

impl IncomingInput {
    pub fn new(rust_element: Type, value: TokenStream) -> Self {
        Self {
            rust_element,
            value,
        }
    }

    pub fn render(self) -> TokenStream {
        let value = self.value;
        let received = Self::received(&self.rust_element, quote! { __boltffi_bytes });
        quote! {
            {
                let __boltffi_returned = #value;
                let __boltffi_bytes = ::boltffi::__private::FfiSpan {
                    ptr: __boltffi_returned.as_ptr(),
                    len: __boltffi_returned.len(),
                };
                #received
            }
        }
    }

    pub fn from_bytes(rust_element: &Type, bytes: TokenStream) -> TokenStream {
        let received = Self::received(
            rust_element,
            quote! { ::boltffi::__private::FfiSpan::of(#bytes) },
        );
        quote! { { #received } }
    }

    fn received(rust_element: &Type, bytes: TokenStream) -> TokenStream {
        TypeCrossing::received_or(
            quote! {
                unsafe {
                    ::boltffi::__private::crossing::DirectVec::<#rust_element>::receive_bytes(#bytes)
                }
            },
            quote! { "returned vector" },
            &quote! { panic!("boltffi: a foreign function returned a vector Rust rejected") },
        )
    }
}
