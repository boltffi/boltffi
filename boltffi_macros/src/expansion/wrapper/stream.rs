use boltffi_ast::{ClassDef, StreamDef, TypeExpr};
use boltffi_binding::{ClassDecl, Native, Receive, StreamDecl, Wasm32};
use proc_macro2::TokenStream;
use quote::quote;
use syn::{Ident, Path, parse_quote};

use crate::expansion::{
    contract::DeclarationPair,
    error::Error,
    rust_api,
    wrapper::{
        export::ExportSurface,
        names,
        param::{Parameters, Retention},
        projection::TypeCrossing,
    },
};

pub struct Stream<'lowered, S: boltffi_binding::SurfaceLower> {
    stream: DeclarationPair<'lowered, StreamDef, StreamDecl<S>>,
    subscription: Subscription<'lowered, S>,
}

enum Subscription<'lowered, S: boltffi_binding::SurfaceLower> {
    Function,
    Method {
        owner: DeclarationPair<'lowered, ClassDef, ClassDecl<S>>,
        rust_type: Path,
    },
}

impl<'lowered, S: boltffi_binding::SurfaceLower> Stream<'lowered, S> {
    pub fn new(
        stream: DeclarationPair<'lowered, StreamDef, StreamDecl<S>>,
        owner: DeclarationPair<'lowered, ClassDef, ClassDecl<S>>,
        owner_rust_type: Path,
    ) -> Self {
        Self {
            stream,
            subscription: Subscription::Method {
                owner,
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

impl<'lowered, S: StreamSurface> Stream<'lowered, S> {
    pub fn render(self) -> Result<TokenStream, Error> {
        self.validate_subscription()?;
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
        let handle = S::handle_carrier(self.stream.binding().handle())?;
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

    fn validate_subscription(&self) -> Result<(), Error> {
        match &self.subscription {
            Subscription::Function => {
                if self.stream.source().owner.is_some() || self.stream.binding().owner().is_some() {
                    return Err(Error::SourceSyntaxMismatch(
                        "stream subscription source does not match ownerless stream",
                    ));
                }
                Ok(())
            }
            Subscription::Method { owner, .. } => {
                if self.stream.source().owner.as_ref() != Some(&owner.source().id) {
                    return Err(Error::SourceSyntaxMismatch(
                        "source stream owner does not match source class",
                    ));
                }
                if self.stream.binding().owner() != Some(owner.binding().id()) {
                    return Err(Error::SourceSyntaxMismatch(
                        "lowered stream owner does not match lowered class",
                    ));
                }
                Ok(())
            }
        }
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

pub trait StreamSurface: ExportSurface {
    fn subscription_poll(
        poll: &Ident,
        handle_type: &TokenStream,
        handle_zero: &TokenStream,
        subscription: &TokenStream,
    ) -> TokenStream;
}

impl StreamSurface for Native {
    fn subscription_poll(
        poll: &Ident,
        handle_type: &TokenStream,
        handle_zero: &TokenStream,
        subscription: &TokenStream,
    ) -> TokenStream {
        quote! {
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn #poll(
                subscription_handle: #handle_type,
                callback_data: u64,
                callback: ::boltffi::__private::StreamContinuationCallback,
            ) {
                if subscription_handle == #handle_zero {
                    callback(callback_data, ::boltffi::__private::StreamPollResult::Closed);
                    return;
                }
                #subscription
                subscription.poll(callback_data, callback);
            }
        }
    }
}

impl StreamSurface for Wasm32 {
    fn subscription_poll(
        poll: &Ident,
        handle_type: &TokenStream,
        handle_zero: &TokenStream,
        subscription: &TokenStream,
    ) -> TokenStream {
        quote! {
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn #poll(
                subscription_handle: #handle_type,
            ) {
                if subscription_handle == #handle_zero {
                    return;
                }
                #subscription
                subscription.poll_wasm(subscription_handle);
            }
        }
    }
}
