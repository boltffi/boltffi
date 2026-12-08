use boltffi_binding::{HandlePresence, HandleTarget, native, wasm32};
use proc_macro2::TokenStream;
use quote::quote;
use syn::Ident;

use crate::expansion::{
    error::Error,
    rust_api,
    wrapper::{self, names},
};

use super::Parameters;

pub struct Plan<C> {
    target: HandleTarget,
    carrier: C,
    presence: HandlePresence,
}

pub struct Input<'lowered, C> {
    plan: Plan<C>,
    source: rust_api::Parameter<'lowered>,
    ident: Ident,
    failure: TokenStream,
}

impl<C> Plan<C> {
    pub fn new(target: &HandleTarget, carrier: C, presence: HandlePresence) -> Self {
        Self {
            target: target.clone(),
            carrier,
            presence,
        }
    }
}

impl<'lowered, C> Input<'lowered, C> {
    pub fn new(
        plan: Plan<C>,
        source: rust_api::Parameter<'lowered>,
        ident: Ident,
        failure: TokenStream,
    ) -> Self {
        Self {
            plan,
            source,
            ident,
            failure,
        }
    }
}

impl<'lowered> Input<'lowered, native::HandleCarrier> {
    pub fn render(self) -> Result<Parameters, Error> {
        let carrier = wrapper::handle::CarrierTokens::native(self.plan.carrier)?;
        match self.plan.target.clone() {
            HandleTarget::Callback(_) => {
                let handle_binding = {
                    let ident = &self.ident;
                    quote! { #ident }
                };
                self.callback_tokens(carrier, handle_binding)
            }
            HandleTarget::Class(_) | HandleTarget::Stream(_) => Err(Error::UnsupportedExpansion(
                "unknown handle parameter target",
            )),
        }
    }
}

impl<'lowered> Input<'lowered, wasm32::HandleCarrier> {
    pub fn render(self) -> Result<Parameters, Error> {
        let carrier = wrapper::handle::CarrierTokens::wasm32(self.plan.carrier)?;
        match self.plan.target.clone() {
            HandleTarget::Callback(_) => {
                let handle_binding = {
                    let ident = &self.ident;
                    quote! { ::boltffi::__private::CallbackHandle::from_wasm_handle(#ident) }
                };
                self.callback_tokens(carrier, handle_binding)
            }
            HandleTarget::Class(_) | HandleTarget::Stream(_) => Err(Error::UnsupportedExpansion(
                "unknown handle parameter target",
            )),
        }
    }
}

impl<'lowered, C> Input<'lowered, C> {
    fn callback_tokens(
        self,
        carrier: wrapper::handle::CarrierTokens,
        handle_binding: TokenStream,
    ) -> Result<Parameters, Error> {
        let ident = &self.ident;
        let ffi_type = carrier.ty();
        let callback = self
            .source
            .callback_object(&self.plan.target, self.plan.presence)?;
        let conversion = callback.conversion(ident, &self.failure, handle_binding)?;

        Ok(Parameters {
            ffi_parameters: vec![quote! { #ident: #ffi_type }],
            ffi_types: vec![ffi_type.clone()],
            checked: vec![conversion],
            arguments: vec![quote! { #ident }],
            ..Parameters::default()
        })
    }
}

impl rust_api::CallbackObject {
    fn conversion(
        &self,
        ident: &Ident,
        failure: &TokenStream,
        handle_binding: TokenStream,
    ) -> Result<TokenStream, Error> {
        let handle = names::parameter(ident, "handle");
        let value = self.value_from_handle(&quote! { #handle })?;
        let ty = self.value();
        match self.presence() {
            HandlePresence::Required => Ok(quote! {
                let #handle = #handle_binding;
                if #handle.is_null() {
                    ::boltffi::__private::set_last_error(concat!(stringify!(#ident), ": null callback handle"));
                    #failure
                }
                let #ident: #ty = unsafe {
                    #value
                };
            }),
            HandlePresence::Nullable => Ok(quote! {
                let #handle = #handle_binding;
                let #ident: Option<#ty> = if #handle.is_null() {
                    None
                } else {
                    Some(unsafe {
                        #value
                    })
                };
            }),
        }
    }

    fn value_from_handle(&self, handle: &TokenStream) -> Result<TokenStream, Error> {
        let proxy = self.proxy();
        Ok(match self.form() {
            rust_api::CallbackCarrier::BoxedDyn => {
                quote! {
                    ::boltffi::__private::callback_box(#proxy, #handle) as _
                }
            }
            rust_api::CallbackCarrier::ArcDyn => {
                quote! {
                    ::boltffi::__private::callback_arc(#proxy, #handle) as _
                }
            }
            rust_api::CallbackCarrier::ImplTrait => {
                quote! {
                    *::boltffi::__private::callback_box(#proxy, #handle)
                }
            }
        })
    }
}
