use boltffi_ast::{StreamDef, TypeExpr};
use boltffi_binding::{Receive, StreamDecl};
use proc_macro2::TokenStream;
use quote::quote;
use syn::{Path, parse_quote};

use crate::expansion::{
    contract::DeclarationPair,
    error::Error,
    rust_api,
    wrapper::{
        names,
        param::{Parameters, Retention},
        projection::TypeCrossing,
        target::Target,
    },
};

pub struct Stream<'lowered, S: boltffi_binding::SurfaceLower> {
    stream: DeclarationPair<'lowered, StreamDef, StreamDecl<S>>,
    subscription: Subscription,
}

enum Subscription {
    Function,
    Method { rust_type: Path },
}

impl<'lowered, S: boltffi_binding::SurfaceLower> Stream<'lowered, S> {
    pub fn new(
        stream: DeclarationPair<'lowered, StreamDef, StreamDecl<S>>,
        owner_rust_type: Path,
    ) -> Self {
        Self {
            stream,
            subscription: Subscription::Method {
                rust_type: owner_rust_type,
            },
        }
    }

    pub fn function(stream: DeclarationPair<'lowered, StreamDef, StreamDecl<S>>) -> Self {
        Self {
            stream,
            subscription: Subscription::Function,
        }
    }
}

impl<'lowered, S: Target> Stream<'lowered, S> {
    pub fn render(self) -> Result<TokenStream, Error> {
        let protocol = self.stream.binding().protocol();
        let [subscribe, pop_batch, wait, poll, unsubscribe, free] = [
            protocol.subscribe(),
            protocol.pop_batch(),
            protocol.wait(),
            protocol.poll(),
            protocol.unsubscribe(),
            protocol.free(),
        ]
        .map(names::symbol);
        let method = names::source(
            &self.stream.source().name,
            "source stream name is not a Rust identifier",
        )?;
        let item_type =
            rust_api::TypeTokens::new(&Self::owned(&self.stream.source().item_type))?.into_type();
        let handle = S::handle_carrier(self.stream.binding().handle());
        let (handle_type, handle_zero) = (handle.ty(), handle.zero());
        let subscription = quote! {
            let subscription = unsafe {
                &*(subscription_handle as usize as *const ::boltffi::__private::EventSubscription<#item_type>)
            };
        };
        let crossing = quote! { ::boltffi::__private::crossing };
        let streamed = quote! { <#item_type as #crossing::CrossesInStream<_>> };
        let kind = quote! { { #streamed::KIND } };
        let (ffi_parameters, receiver, subscribed) = match &self.subscription {
            Subscription::Function => (Vec::new(), Vec::new(), quote! { #method() }),
            Subscription::Method { rust_type, .. } => {
                let Parameters {
                    ffi_parameters,
                    received,
                    checked,
                    arguments,
                    ..
                } = Parameters::projected(
                    names::local("receiver", method.span()),
                    &TypeCrossing::new(parse_quote! { #rust_type }),
                    Receive::ByRef,
                    Retention::Borrowed,
                    &quote! { return #handle_zero; },
                );
                let receiver = received.into_iter().chain(checked).collect();
                (
                    ffi_parameters,
                    receiver,
                    quote! { #(#arguments)*.#method() },
                )
            }
        };
        let poll_export = S::subscription_poll(&poll, handle_type, handle_zero, &subscription);

        Ok(quote! {
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn #subscribe(#(#ffi_parameters),*) -> #handle_type {
                #(#receiver)*
                let subscription = #subscribed;
                ::std::sync::Arc::into_raw(subscription) as usize as #handle_type
            }

            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn #pop_batch(
                subscription_handle: #handle_type,
                request: #crossing::BatchRequest<#item_type, #kind>,
            ) -> #crossing::BatchReturn<#item_type, #kind> {
                if subscription_handle == #handle_zero {
                    return #streamed::empty_batch();
                }
                #subscription
                unsafe { #streamed::pop_batch(subscription, request) }
            }

            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn #wait(
                subscription_handle: #handle_type,
                timeout_milliseconds: u32,
            ) -> i32 {
                if subscription_handle == #handle_zero {
                    return ::boltffi::__private::WaitResult::Unsubscribed as i32;
                }
                #subscription
                subscription.wait_for_events(timeout_milliseconds) as i32
            }

            #poll_export

            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn #unsubscribe(subscription_handle: #handle_type) {
                if subscription_handle == #handle_zero {
                    return;
                }
                #subscription
                subscription.unsubscribe();
            }

            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn #free(subscription_handle: #handle_type) {
                if subscription_handle == #handle_zero {
                    return;
                }
                drop(unsafe {
                    ::std::sync::Arc::from_raw(
                        subscription_handle as usize as *const ::boltffi::__private::EventSubscription<#item_type>
                    )
                });
            }
        })
    }

    fn owned(item: &TypeExpr) -> TypeExpr {
        match item {
            TypeExpr::Str => TypeExpr::String,
            TypeExpr::Slice(element) | TypeExpr::Vec(element) => {
                TypeExpr::vec(Self::owned(element))
            }
            TypeExpr::Option(inner) => TypeExpr::option(Self::owned(inner)),
            TypeExpr::Result { ok, err } => TypeExpr::result(Self::owned(ok), Self::owned(err)),
            TypeExpr::Tuple(elements) => {
                TypeExpr::tuple(elements.iter().map(Self::owned).collect())
            }
            TypeExpr::Map { kind, key, value } => {
                TypeExpr::map(*kind, Self::owned(key), Self::owned(value))
            }
            _ => item.clone(),
        }
    }
}
