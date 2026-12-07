use boltffi_binding::{native, wasm32};
use proc_macro2::TokenStream;
use quote::quote;

pub struct CarrierTokens {
    ty: TokenStream,
    zero: TokenStream,
}

impl CarrierTokens {
    pub fn native(carrier: native::HandleCarrier) -> Self {
        match carrier {
            native::HandleCarrier::U64 => Self {
                ty: quote! { u64 },
                zero: quote! { 0 },
            },
            native::HandleCarrier::USize => Self {
                ty: quote! { usize },
                zero: quote! { 0 },
            },
            native::HandleCarrier::CallbackHandle => Self {
                ty: quote! { ::boltffi::__private::CallbackHandle },
                zero: quote! { ::boltffi::__private::CallbackHandle::NULL },
            },
        }
    }

    pub fn wasm32(carrier: wasm32::HandleCarrier) -> Self {
        match carrier {
            wasm32::HandleCarrier::U32 => Self {
                ty: quote! { u32 },
                zero: quote! { 0 },
            },
        }
    }

    pub fn ty(&self) -> &TokenStream {
        &self.ty
    }

    pub fn zero(&self) -> &TokenStream {
        &self.zero
    }
}
