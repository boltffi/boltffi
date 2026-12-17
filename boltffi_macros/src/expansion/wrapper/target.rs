use boltffi_ast::ParameterDef;
use boltffi_binding::{
    Closure, ClosureRegistration, HandlePresence, Native, SurfaceLower, Wasm32, native, wasm32,
};
use proc_macro2::TokenStream;
use quote::quote;
use syn::{Ident, Type};

use crate::expansion::{
    error::Error,
    rust_api,
    wrapper::{
        async_call::FutureExports,
        callback,
        closure::RustClosure,
        handle::CarrierTokens,
        names,
        param::{self, Parameters},
        returns,
    },
};

/// The per-surface choices the expander makes while rendering one lowered declaration.
pub trait Target: SurfaceLower {
    fn call_scope() -> TokenStream;

    fn handle_param(
        input: param::handle::Input<'_, Self::HandleCarrier>,
    ) -> Result<Parameters, Error>;

    fn closure_param(input: param::closure::Input<'_, Self>) -> Result<Parameters, Error>;

    fn callback(input: returns::callback::Input<'_, '_, Self>) -> Result<TokenStream, Error>;

    fn callback_trait(callback: callback::Trait<'_, '_, Self>) -> Result<TokenStream, Error>;

    fn handle_carrier(carrier: Self::HandleCarrier) -> CarrierTokens;

    fn closure(
        closure: &Closure<Self>,
        source: &rust_api::Closure,
        value: &Ident,
        owner: &Ident,
    ) -> Result<(Vec<TokenStream>, TokenStream, TokenStream), Error>;

    fn absent_closure() -> TokenStream;

    fn require_returned_buffer(shape: Self::BufferShape) -> Result<(), Error>;

    fn future_exports(execution: Option<&Self::AsyncProtocol>) -> Result<FutureExports, Error>;

    fn poll(poll: &Ident, visibility: &TokenStream, rust_return_type: &Type) -> TokenStream;

    fn subscription_poll(
        poll: &Ident,
        handle_type: &TokenStream,
        handle_zero: &TokenStream,
        subscription: &TokenStream,
    ) -> TokenStream;

    fn callback_handle(value: TokenStream) -> TokenStream;

    fn foreign_closure_parameter_tokens<'lowered>(
        closure: &'lowered Closure<Self>,
        source: &'lowered ParameterDef,
    ) -> Result<Parameters, Error>;
}

fn incoming_registration_out_of_rust() -> Error {
    Error::message("a closure that flows out of Rust has an incoming registration")
}

fn require_present_closure(presence: HandlePresence) -> Result<(), Error> {
    match presence {
        HandlePresence::Required => Ok(()),
        HandlePresence::Nullable => Err(Error::message(
            "a callback trait method can't take an optional closure yet; take \
             `Box<dyn Fn(..)>` instead",
        )),
    }
}

impl Target for Native {
    fn call_scope() -> TokenStream {
        quote! {
            #[allow(unexpected_cfgs)]
            let _boltffi_dart_sync_ffi = (
                #[cfg(boltffi_dart)]
                ::boltffi::__dart_runtime::SyncFfiScope::enter(),
            );
        }
    }

    fn handle_param(
        input: param::handle::Input<'_, Self::HandleCarrier>,
    ) -> Result<Parameters, Error> {
        input.render()
    }

    fn closure_param(input: param::closure::Input<'_, Self>) -> Result<Parameters, Error> {
        input.render()
    }

    fn callback(input: returns::callback::Input<'_, '_, Self>) -> Result<TokenStream, Error> {
        input.render()
    }

    fn callback_trait(callback: callback::Trait<'_, '_, Self>) -> Result<TokenStream, Error> {
        callback.render()
    }

    fn handle_carrier(carrier: Self::HandleCarrier) -> CarrierTokens {
        CarrierTokens::native(carrier)
    }

    fn closure(
        closure: &Closure<Self>,
        source: &rust_api::Closure,
        value: &Ident,
        owner: &Ident,
    ) -> Result<(Vec<TokenStream>, TokenStream, TokenStream), Error> {
        let ClosureRegistration::Outgoing(native::ClosureRegistration::InvokeContextRelease) =
            closure.registration()
        else {
            return Err(incoming_registration_out_of_rust());
        };
        let rust_closure = RustClosure::new(source, closure.form())?;
        let call = names::derived(owner, "closure_call");
        let release = names::derived(owner, "closure_release");
        let (exports, carrier) = rust_closure.native_exports(closure.invoke(), &call, &release)?;
        let context = names::local("closure_context", owner.span());
        let context_value = rust_closure.context_value(value);
        let call_type = carrier.call();
        let sent = rust_closure.when_present(
            value,
            quote! {
                {
                    let #context = Box::into_raw(Box::new(#context_value)) as *mut ::core::ffi::c_void;
                    ::boltffi::__private::FfiClosure::present(
                        ::boltffi::__private::FfiClosure::new(#call as #call_type, #context, #release),
                    )
                }
            },
            Self::absent_closure(),
        );
        Ok((vec![exports], carrier.nullable(), sent))
    }

    fn absent_closure() -> TokenStream {
        quote! { ::boltffi::__private::FfiClosure::absent() }
    }

    fn require_returned_buffer(shape: Self::BufferShape) -> Result<(), Error> {
        match shape {
            native::BufferShape::Buffer => Ok(()),
            native::BufferShape::Span
            | native::BufferShape::SpanMut
            | native::BufferShape::Writeback => {
                Err(Error::UnsupportedExpansion("native encoded return shape"))
            }
        }
    }

    fn future_exports(execution: Option<&Self::AsyncProtocol>) -> Result<FutureExports, Error> {
        match execution {
            Some(native::AsyncProtocol::PollHandle {
                poll,
                complete,
                cancel,
                free,
                panic_message,
                ..
            }) => Ok(FutureExports::new(
                poll,
                complete,
                cancel,
                free,
                panic_message,
            )),
            Some(
                native::AsyncProtocol::NativeFuture
                | native::AsyncProtocol::Continuation { .. }
                | native::AsyncProtocol::CallbackCompletion,
            )
            | None => Err(Error::UnsupportedExpansion("native async protocol")),
        }
    }

    fn poll(poll: &Ident, visibility: &TokenStream, rust_return_type: &Type) -> TokenStream {
        quote! {
            #[unsafe(no_mangle)]
            #visibility unsafe extern "C" fn #poll(
                handle: ::boltffi::__private::RustFutureHandle,
                callback_data: u64,
                callback: ::boltffi::__private::RustFutureContinuationCallback,
            ) -> i8 {
                unsafe {
                    ::boltffi::__private::rustfuture::rust_future_poll::<#rust_return_type>(
                        handle,
                        callback,
                        callback_data
                    )
                }
            }
        }
    }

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

    fn callback_handle(value: TokenStream) -> TokenStream {
        value
    }

    fn foreign_closure_parameter_tokens<'lowered>(
        closure: &'lowered Closure<Self>,
        source: &'lowered ParameterDef,
    ) -> Result<Parameters, Error> {
        let ClosureRegistration::Outgoing(native::ClosureRegistration::InvokeContextRelease) =
            closure.registration()
        else {
            return Err(incoming_registration_out_of_rust());
        };
        require_present_closure(closure.presence())?;
        let closure_source = rust_api::Closure::new(&source.type_expr)?;
        let rust_closure = RustClosure::new(&closure_source, closure.form())?;
        let ident = names::spelled(source.name.spelling())?;
        let call = names::derived(&ident, "call");
        let context = names::derived(&ident, "context");
        let release = names::derived(&ident, "release");
        let (exports, carrier) = rust_closure.native_exports(closure.invoke(), &call, &release)?;
        let context_value = rust_closure.context_value(&ident);
        let call_type = carrier.call();
        Ok(Parameters {
            ffi_types: vec![carrier.required()],
            setup: vec![quote! {
                #exports
                let #context = Box::into_raw(Box::new(#context_value)) as *mut ::core::ffi::c_void;
            }],
            arguments: vec![quote! {
                ::boltffi::__private::FfiClosure::new(#call as #call_type, #context, #release)
            }],
            ..Parameters::default()
        })
    }
}

impl Target for Wasm32 {
    fn call_scope() -> TokenStream {
        TokenStream::new()
    }

    fn handle_param(
        input: param::handle::Input<'_, Self::HandleCarrier>,
    ) -> Result<Parameters, Error> {
        input.render()
    }

    fn closure_param(input: param::closure::Input<'_, Self>) -> Result<Parameters, Error> {
        input.render()
    }

    fn callback(input: returns::callback::Input<'_, '_, Self>) -> Result<TokenStream, Error> {
        input.render()
    }

    fn callback_trait(callback: callback::Trait<'_, '_, Self>) -> Result<TokenStream, Error> {
        callback.render()
    }

    fn handle_carrier(carrier: Self::HandleCarrier) -> CarrierTokens {
        CarrierTokens::wasm32(carrier)
    }

    fn closure(
        closure: &Closure<Self>,
        source: &rust_api::Closure,
        value: &Ident,
        owner: &Ident,
    ) -> Result<(Vec<TokenStream>, TokenStream, TokenStream), Error> {
        let ClosureRegistration::Outgoing(registration) = closure.registration() else {
            return Err(incoming_registration_out_of_rust());
        };
        let call = Ident::new(registration.call().name().as_str(), owner.span());
        let release = Ident::new(registration.free().name().as_str(), owner.span());
        let rust_closure = RustClosure::new(source, closure.form())?;
        let exports = rust_closure.wasm_exports(closure.invoke(), &call, &release)?;
        let context_value = rust_closure.context_value(value);
        let sent = rust_closure.when_present(
            value,
            quote! { Box::into_raw(Box::new(#context_value)) as usize as u32 },
            Self::absent_closure(),
        );
        Ok((vec![exports], quote! { u32 }, sent))
    }

    fn absent_closure() -> TokenStream {
        quote! { 0u32 }
    }

    fn require_returned_buffer(shape: Self::BufferShape) -> Result<(), Error> {
        match shape {
            wasm32::BufferShape::Buffer => Ok(()),
            wasm32::BufferShape::Span
            | wasm32::BufferShape::SpanMut
            | wasm32::BufferShape::Writeback => {
                Err(Error::UnsupportedExpansion("wasm encoded return shape"))
            }
        }
    }

    fn future_exports(execution: Option<&Self::AsyncProtocol>) -> Result<FutureExports, Error> {
        match execution {
            Some(wasm32::AsyncProtocol::PollHandle {
                poll_sync,
                complete,
                cancel,
                free,
                panic_message,
                ..
            }) => Ok(FutureExports::new(
                poll_sync,
                complete,
                cancel,
                free,
                panic_message,
            )),
            Some(wasm32::AsyncProtocol::CallbackCompletion { .. }) | None => {
                Err(Error::UnsupportedExpansion("wasm async protocol"))
            }
        }
    }

    fn poll(poll: &Ident, visibility: &TokenStream, rust_return_type: &Type) -> TokenStream {
        quote! {
            #[unsafe(no_mangle)]
            #visibility unsafe extern "C" fn #poll(
                handle: ::boltffi::__private::RustFutureHandle,
            ) -> i32 {
                unsafe {
                    ::boltffi::__private::rust_future_poll_sync::<#rust_return_type>(handle)
                }
            }
        }
    }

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

    fn callback_handle(value: TokenStream) -> TokenStream {
        quote! { ::boltffi::__private::CallbackHandle::from_wasm_handle(#value) }
    }

    fn foreign_closure_parameter_tokens<'lowered>(
        closure: &'lowered Closure<Self>,
        source: &'lowered ParameterDef,
    ) -> Result<Parameters, Error> {
        require_present_closure(closure.presence())?;
        let closure_source = rust_api::Closure::new(&source.type_expr)?;
        let rust_closure = RustClosure::new(&closure_source, closure.form())?;
        let ident = names::spelled(source.name.spelling())?;
        let handle = names::parameter(&ident, "handle");
        let ClosureRegistration::Outgoing(registration) = closure.registration() else {
            return Err(incoming_registration_out_of_rust());
        };
        let call = names::spelled(registration.call().name().as_str())?;
        let release = names::spelled(registration.free().name().as_str())?;
        let context_value = rust_closure.context_value(&ident);
        Ok(Parameters {
            items: vec![rust_closure.wasm_exports(closure.invoke(), &call, &release)?],
            ffi_types: vec![quote! { u32 }],
            setup: vec![quote! {
                let #handle = Box::into_raw(Box::new(#context_value)) as usize as u32;
            }],
            arguments: vec![quote! { #handle }],
            ..Parameters::default()
        })
    }
}
