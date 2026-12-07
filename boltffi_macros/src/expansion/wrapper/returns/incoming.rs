use std::borrow::Cow;

use boltffi_ast::TypeExpr;
use boltffi_binding::{CodecNode, Crossing, HandlePresence, HandleTarget, Signature};
use proc_macro2::{Span, TokenStream};
use quote::quote;
use syn::Type;

use crate::expansion::{
    error::Error,
    rust_api,
    wrapper::{
        encoded, names,
        param::{Parameters, closure::Input},
        projection::{Slot, TypeCrossing},
        target::Target,
    },
};

const UNKNOWN_OUTCOME: &str = "boltffi: foreign code ended with unknown outcome {}";

const CONTINUING: &str = "boltffi: an infallible async callback completed with a failure status; this is a host language binding bug -- continuing with what it returned";

const STRANDED: &str = "boltffi: an async callback completed with a failure status and no value Rust can continue with; this is a host language binding bug";

pub struct Incoming<'lowered, S: Target> {
    value: Option<Value<S>>,
    error: Option<Raised<'lowered>>,
}

struct Raised<'lowered> {
    codec: &'lowered CodecNode,
    source: Cow<'lowered, TypeExpr>,
}

enum Value<S: Target> {
    Crossed(Type),
    Vector(Type),
    Handle {
        carrier: S::HandleCarrier,
        callback: Box<rust_api::CallbackReturn>,
    },
    Closure(Box<Parameters>),
}

impl<'lowered, S: Target> Incoming<'lowered, S> {
    pub fn new(
        signature: &'lowered Signature<S>,
        source: rust_api::Return<'lowered>,
    ) -> Result<Self, Error> {
        let Some(error) = signature.error() else {
            return Ok(Self {
                value: Value::new(signature.returns(), source)?,
                error: None,
            });
        };
        S::require_returned_buffer(error.shape())?;
        Ok(Self {
            value: Value::new(signature.returns(), source.ok()?)?,
            error: Some(Raised {
                codec: error.write().root(),
                source: source.error()?,
            }),
        })
    }

    pub fn of_value(
        signature: &'lowered Signature<S>,
        source: rust_api::Return<'lowered>,
    ) -> Result<Self, Error> {
        let incoming = Self::new(signature, source)?;
        match incoming.value {
            Some(Value::Handle { .. } | Value::Closure(_)) => Err(Error::UnsupportedExpansion(
                "handle or closure returned where only values cross",
            )),
            _ => Ok(incoming),
        }
    }

    pub fn slot(&self) -> Option<TokenStream> {
        let value = self.value.as_ref().map(Value::slot);
        match self.error {
            None => value,
            Some(_) => {
                let value = value.unwrap_or_else(|| quote! { () });
                Some(quote! { ::boltffi::__private::FfiFallible<#value> })
            }
        }
    }

    pub fn arrow(&self) -> TokenStream {
        self.slot()
            .map(|slot| quote! { -> #slot })
            .unwrap_or_default()
    }

    pub fn body(&self, call: TokenStream) -> Result<TokenStream, Error> {
        if self.slot().is_none() {
            return Ok(quote! {
                unsafe {
                    #call;
                }
            });
        }
        let received = self.received()?;
        Ok(quote! {
            {
                let __boltffi_returned = unsafe { #call };
                #received
            }
        })
    }

    pub fn completion(&self) -> TokenStream {
        match self.slot() {
            Some(slot) => quote! { ::boltffi::__private::AsyncCallback<#slot> },
            None => quote! { ::boltffi::__private::AsyncCallbackVoid },
        }
    }

    pub fn awaited(&self, call: TokenStream) -> Result<TokenStream, Error> {
        let on_failure = self.on_failure()?;
        let (start, bound, received) = match self.slot() {
            Some(slot) => (
                quote! { ::boltffi::__private::ForeignCall::<#slot>::start },
                quote! { __boltffi_returned },
                self.received()?,
            ),
            None => (
                quote! { ::boltffi::__private::ForeignCall::start_void },
                quote! { () },
                TokenStream::new(),
            ),
        };
        Ok(quote! {
            let (__boltffi_status, #bound) =
                unsafe {
                    #start(|__boltffi_completion, __boltffi_completion_data| unsafe {
                        #call;
                    })
                }
                .await;
            if __boltffi_status.is_err() {
                #on_failure
            }
            #received
        })
    }

    pub fn completed(&self, call: TokenStream) -> Result<TokenStream, Error> {
        let bytes = quote! { __boltffi_completion.data.as_slice() };
        let value = self
            .value
            .as_ref()
            .map(|value| value.decoded(&bytes))
            .transpose()?;
        let tail = match &self.error {
            None => {
                let on_failure = match value {
                    Some(_) => quote! { panic!(#STRANDED); },
                    None => quote! { eprintln!(#CONTINUING); },
                };
                quote! {
                    if !__boltffi_completion.code.is_success() {
                        #on_failure
                    }
                    #value
                }
            }
            Some(raised) => {
                let error = raised.error(
                    bytes.clone(),
                    quote! {
                        if __boltffi_completion.code
                            == ::boltffi::__private::AsyncCallbackCompletionCode::Cancelled
                        {
                            ::core::result::Result::Err(::boltffi::__private::UnexpectedFfiCallbackError::new(
                                "async callback request was cancelled",
                            ))
                        } else {
                            ::core::result::Result::Ok(#bytes)
                        }
                    },
                )?;
                let value = value.unwrap_or_else(|| quote! { () });
                quote! {
                    if __boltffi_completion.code.is_success() {
                        Ok(#value)
                    } else {
                        Err(#error)
                    }
                }
            }
        };
        Ok(quote! {
            let __boltffi_registry = ::boltffi::__private::AsyncCallbackRegistry::current();
            let __boltffi_request = __boltffi_registry.allocate();
            let __boltffi_wait = __boltffi_registry.wait(__boltffi_request);
            unsafe {
                #call;
            }
            let __boltffi_completion = __boltffi_wait.await;
            #tail
        })
    }

    fn received(&self) -> Result<TokenStream, Error> {
        let value = self
            .value
            .as_ref()
            .map_or_else(|| quote! { () }, Value::received);
        let Some(raised) = &self.error else {
            return Ok(value);
        };
        let bytes = quote! { unsafe { __boltffi_error.as_byte_slice() } };
        let error = raised.error(bytes.clone(), quote! { ::core::result::Result::Ok(#bytes) })?;
        Ok(quote! {
            match __boltffi_returned.settle() {
                Ok(Ok(__boltffi_returned)) => Ok(#value),
                Ok(Err(__boltffi_error)) => Err(#error),
                Err(__boltffi_outcome) => panic!(#UNKNOWN_OUTCOME, __boltffi_outcome.code()),
            }
        })
    }

    fn on_failure(&self) -> Result<TokenStream, Error> {
        let continues = match (&self.error, &self.value) {
            (Some(_), _) | (None, Some(Value::Vector(_))) => false,
            (None, None | Some(Value::Crossed(_))) => true,
            (None, Some(Value::Handle { callback, .. })) => {
                callback.presence() == HandlePresence::Nullable
            }
            (None, Some(Value::Closure(_))) => {
                return Err(Error::UnsupportedExpansion("async callback closure return"));
            }
        };
        Ok(match continues {
            true => quote! { eprintln!(#CONTINUING); },
            false => quote! { panic!(#STRANDED); },
        })
    }
}

impl Raised<'_> {
    fn error(&self, bytes: TokenStream, raised: TokenStream) -> Result<TokenStream, Error> {
        encoded::require_runtime_wire(self.codec)?;
        rust_api::IncomingEncodedType::new(&self.source).require_supported()?;
        let error = rust_api::TypeTokens::new(&self.source)?.into_type();
        Ok(quote! {
            ::boltffi::__private::callback_error!(#error, #raised, match ::boltffi::__private::wire::decode::<#error, _>(#bytes) {
                Ok(value) => value,
                Err(error) => {
                    panic!("boltffi: foreign code returned an error Rust could not decode: {:?}", error)
                }
            })
        })
    }
}

impl<S: Target> Value<S> {
    fn new(
        crossing: Option<&Crossing<S>>,
        source: rust_api::Return<'_>,
    ) -> Result<Option<Self>, Error> {
        let Some(crossing) = crossing else {
            return Ok(None);
        };
        Ok(Some(match crossing {
            Crossing::Encoded(encoded) => {
                encoded::require_runtime_wire(encoded.write().root())?;
                S::require_returned_buffer(encoded.shape())?;
                Self::Crossed(source.value_written_type()?)
            }
            Crossing::Direct(_) | Crossing::Custom { .. } | Crossing::ScalarOption { .. } => {
                Self::Crossed(source.value_written_type()?)
            }
            Crossing::DirectVec { .. } => Self::Vector(source.direct_vec_element_type()?),
            Crossing::Handle {
                target: HandleTarget::Callback(_),
                carrier,
                presence,
            } => Self::Handle {
                carrier: *carrier,
                callback: Box::new(source.callback_return(*presence)?),
            },
            Crossing::Handle { .. } => {
                return Err(Error::UnsupportedExpansion(
                    "foreign class or stream handle return",
                ));
            }
            Crossing::Closure(closure) => {
                let received = S::closure_param(Input::returned(
                    closure,
                    source.closure()?,
                    names::local("closure", Span::call_site()),
                    quote! { panic!("boltffi: foreign code returned a closure Rust rejected") },
                ))?;
                if received.ffi_types.len() != 1 || received.arguments.len() != 1 {
                    return Err(Error::message("closure return crosses as one carrier"));
                }
                Self::Closure(Box::new(received))
            }
        }))
    }

    fn slot(&self) -> TokenStream {
        match self {
            Self::Crossed(written) => TypeCrossing::new(written.clone()).slot(Slot::IntoRustReturn),
            Self::Vector(_) => quote! { ::boltffi::__private::FfiBuf },
            Self::Handle { carrier, .. } => S::handle_carrier(*carrier).ty().clone(),
            Self::Closure(received) => received.ffi_types[0].clone(),
        }
    }

    fn received(&self) -> TokenStream {
        match self {
            Self::Crossed(written) => {
                let crosses = TypeCrossing::new(written.clone()).by_value();
                Self::accepted(quote! {
                    unsafe { #crosses::receive_return(__boltffi_returned) }
                })
            }
            Self::Vector(element) => Self::vector(
                element,
                quote! {
                    ::boltffi::__private::FfiSpan {
                        ptr: __boltffi_returned.as_ptr(),
                        len: __boltffi_returned.len(),
                    }
                },
            ),
            Self::Handle { callback, .. } => Self::handle(callback),
            Self::Closure(received) => {
                let (carrier, closure) = (&received.ffi_parameters[0], &received.arguments[0]);
                let (setup, checked) = (&received.received, &received.checked);
                quote! {
                    {
                        let #carrier = __boltffi_returned;
                        #(#setup)*
                        #(#checked)*
                        #closure
                    }
                }
            }
        }
    }

    fn decoded(&self, bytes: &TokenStream) -> Result<TokenStream, Error> {
        let decode = |ty: &TokenStream| {
            quote! {
                match ::boltffi::__private::wire::decode::<#ty, _>(#bytes) {
                    Ok(__boltffi_value) => __boltffi_value,
                    Err(error) => panic!(
                        "boltffi: foreign code returned a value Rust could not decode: {:?}",
                        error
                    ),
                }
            }
        };
        match self {
            Self::Crossed(written) => Ok(decode(&quote! { #written })),
            Self::Vector(element) => Ok(Self::vector(
                element,
                quote! { ::boltffi::__private::FfiSpan::of(#bytes) },
            )),
            Self::Handle { carrier, callback } => {
                let carrier = decode(S::handle_carrier(*carrier).ty());
                let handle = Self::handle(callback);
                Ok(quote! {
                    {
                        let __boltffi_returned = #carrier;
                        #handle
                    }
                })
            }
            Self::Closure(_) => Err(Error::UnsupportedExpansion("async callback closure return")),
        }
    }

    fn vector(element: &Type, bytes: TokenStream) -> TokenStream {
        Self::accepted(quote! {
            unsafe { ::boltffi::__private::crossing::DirectVec::<#element>::receive_bytes(#bytes) }
        })
    }

    fn accepted(received: TokenStream) -> TokenStream {
        TypeCrossing::received_or(
            received,
            quote! { "foreign return" },
            &quote! { panic!("boltffi: foreign code returned a value Rust rejected") },
        )
    }

    fn handle(callback: &rust_api::CallbackReturn) -> TokenStream {
        let proxy = callback.proxy();
        let handle = S::callback_handle(quote! { __boltffi_returned });
        let owned = match callback.form() {
            rust_api::CallbackCarrier::BoxedDyn => {
                quote! { ::boltffi::__private::callback_box(#proxy, #handle) as _ }
            }
            rust_api::CallbackCarrier::ArcDyn => {
                quote! { ::boltffi::__private::callback_arc(#proxy, #handle) as _ }
            }
            rust_api::CallbackCarrier::ImplTrait => {
                quote! { *::boltffi::__private::callback_box(#proxy, #handle) }
            }
        };
        match callback.presence() {
            HandlePresence::Required => quote! { unsafe { #owned } },
            HandlePresence::Nullable => quote! {
                if #handle.is_null() {
                    None
                } else {
                    Some(unsafe { #owned })
                }
            },
        }
    }
}
