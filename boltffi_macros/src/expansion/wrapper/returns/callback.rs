use boltffi_binding::{CallbackId, HandlePresence, Native, SurfaceLower, Wasm32};
use proc_macro2::TokenStream;
use quote::quote;
use syn::Ident;

use crate::expansion::{contract::Expansion, error::Error, rust_api, wrapper};

pub struct Input<'expansion, 'lowered, S: SurfaceLower> {
    expansion: &'expansion Expansion<'lowered, S>,
    callback: CallbackId,
    carrier: S::HandleCarrier,
    value: Ident,
    callback_return: rust_api::CallbackReturn,
}

impl<'expansion, 'lowered, S: SurfaceLower> Input<'expansion, 'lowered, S> {
    pub fn new(
        expansion: &'expansion Expansion<'lowered, S>,
        callback: CallbackId,
        carrier: S::HandleCarrier,
        value: Ident,
        callback_return: rust_api::CallbackReturn,
    ) -> Self {
        Self {
            expansion,
            callback,
            carrier,
            value,
            callback_return,
        }
    }

    fn local_callback(&self) -> Result<&rust_api::CallbackReturn, Error> {
        match self.expansion.has_local_callback(self.callback) {
            true => Ok(&self.callback_return),
            false => Err(Error::UnsupportedExpansion(
                "callback return without local callback protocol",
            )),
        }
    }

    fn handed_out(
        &self,
        zero: &TokenStream,
        into_carrier: impl Fn(TokenStream) -> TokenStream,
    ) -> Result<TokenStream, Error> {
        let callback = self.local_callback()?;
        let local_handle = callback.local_handle();
        let value = &self.value;
        let handle = |shared: TokenStream| into_carrier(quote! { #local_handle(#shared) });
        let required = |callback_value: TokenStream| match callback.form() {
            rust_api::CallbackCarrier::BoxedDyn => {
                handle(quote! { ::std::sync::Arc::from(#callback_value) })
            }
            rust_api::CallbackCarrier::ArcDyn => handle(callback_value),
            rust_api::CallbackCarrier::ImplTrait => {
                handle(quote! { ::std::sync::Arc::new(#callback_value) })
            }
        };
        Ok(match callback.presence() {
            HandlePresence::Required => required(quote! { #value }),
            HandlePresence::Nullable => {
                let handed_out = required(quote! { __boltffi_callback });
                quote! {
                    match #value {
                        ::core::option::Option::Some(__boltffi_callback) => #handed_out,
                        ::core::option::Option::None => #zero,
                    }
                }
            }
        })
    }
}

impl Input<'_, '_, Native> {
    pub fn render(self) -> Result<TokenStream, Error> {
        let carrier = wrapper::handle::CarrierTokens::native(self.carrier)?;
        self.handed_out(carrier.zero(), |handle| handle)
    }
}

impl Input<'_, '_, Wasm32> {
    pub fn render(self) -> Result<TokenStream, Error> {
        let carrier = wrapper::handle::CarrierTokens::wasm32(self.carrier)?;
        self.handed_out(carrier.zero(), |handle| quote! { #handle.handle() as u32 })
    }
}
