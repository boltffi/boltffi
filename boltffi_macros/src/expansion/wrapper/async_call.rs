use boltffi_binding::{ExecutionDecl, Native, NativeSymbol, Wasm32, native, wasm32};
use proc_macro2::TokenStream;
use quote::quote;
use syn::{Ident, Type};

use crate::expansion::{error::Error, wrapper::names};

pub trait AsyncSurface: boltffi_binding::SurfaceLower {
    fn future_exports(execution: &ExecutionDecl<Self>) -> Result<FutureExports, Error>;

    fn poll(poll: &Ident, visibility: &TokenStream, rust_return_type: &Type) -> TokenStream;
}

pub struct FutureExports {
    pub poll: Ident,
    pub complete: Ident,
    pub cancel: Ident,
    pub free: Ident,
    pub panic_message: Ident,
}

impl FutureExports {
    fn new(
        poll: &NativeSymbol,
        complete: &NativeSymbol,
        cancel: &NativeSymbol,
        free: &NativeSymbol,
        panic_message: &NativeSymbol,
    ) -> Self {
        let ident = |symbol| names::symbol(symbol);
        Self {
            poll: ident(poll),
            complete: ident(complete),
            cancel: ident(cancel),
            free: ident(free),
            panic_message: ident(panic_message),
        }
    }
}

impl AsyncSurface for Native {
    fn future_exports(execution: &ExecutionDecl<Self>) -> Result<FutureExports, Error> {
        match execution {
            ExecutionDecl::Asynchronous(native::AsyncProtocol::PollHandle {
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
            ExecutionDecl::Asynchronous(
                native::AsyncProtocol::NativeFuture
                | native::AsyncProtocol::Continuation { .. }
                | native::AsyncProtocol::CallbackCompletion,
            )
            | ExecutionDecl::Synchronous(_) => {
                Err(Error::UnsupportedExpansion("native async protocol"))
            }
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
}

impl AsyncSurface for Wasm32 {
    fn future_exports(execution: &ExecutionDecl<Self>) -> Result<FutureExports, Error> {
        match execution {
            ExecutionDecl::Asynchronous(wasm32::AsyncProtocol::PollHandle {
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
            ExecutionDecl::Asynchronous(wasm32::AsyncProtocol::CallbackCompletion { .. })
            | ExecutionDecl::Synchronous(_) => {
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
}
