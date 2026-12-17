use boltffi_binding::{Crossing, Encoded, HandleTarget};
use proc_macro2::{Span, TokenStream};
use quote::quote;
use syn::{Ident, parse_quote};

use crate::expansion::{
    contract::Expansion,
    error::Error,
    rust_api,
    wrapper::{
        self, names,
        projection::{Slot, TypeCrossing},
        target::Target,
    },
};

pub mod callback;
pub mod incoming;

pub struct ReturnCrossing {
    value: Ident,
    way: Way,
}

enum Way {
    Written(Box<TypeCrossing>),
    Borrowed,
    Rendered {
        items: Vec<TokenStream>,
        carrier: TokenStream,
        sent: TokenStream,
        absent: TokenStream,
    },
    Fallible {
        success: Box<ReturnCrossing>,
        error: Ident,
    },
}

pub struct InvokeReturn {
    returned: Option<ReturnCrossing>,
}

struct Handles<'expansion, 'lowered, 'owner, S: Target> {
    owner: &'owner Ident,
    expansion: &'expansion Expansion<'lowered, S>,
}

impl ReturnCrossing {
    pub fn new<S: Target>(
        returns: Option<&Crossing<S>>,
        error: Option<&Encoded<S>>,
        source: rust_api::Return<'_>,
        owner: &Ident,
        expansion: &Expansion<'_, S>,
    ) -> Result<Option<Self>, Error> {
        Self::crossing(returns, error, source, Some(Handles { owner, expansion }))
    }

    pub fn of_value<S: Target>(
        returns: Option<&Crossing<S>>,
        error: Option<&Encoded<S>>,
        source: rust_api::Return<'_>,
    ) -> Result<Option<Self>, Error> {
        Self::crossing(returns, error, source, None)
    }

    fn crossing<S: Target>(
        plan: Option<&Crossing<S>>,
        error: Option<&Encoded<S>>,
        source: rust_api::Return<'_>,
        handles: Option<Handles<'_, '_, '_, S>>,
    ) -> Result<Option<Self>, Error> {
        let local = |role| names::local(role, Span::call_site());
        match error {
            None => Self::returned(plan, source, local("result"), handles),
            Some(error) => {
                S::require_returned_buffer(error.shape())?;
                let success = local("success");
                let success = match Self::returned(plan, source.ok()?, success.clone(), handles)? {
                    Some(crossing) => crossing,
                    None => Self {
                        value: success,
                        way: Way::Written(Box::new(TypeCrossing::new(parse_quote! { () }))),
                    },
                };
                Ok(Some(Self {
                    value: local("result"),
                    way: Way::Fallible {
                        success: Box::new(success),
                        error: local("error"),
                    },
                }))
            }
        }
    }

    pub fn value(&self) -> &Ident {
        &self.value
    }

    pub fn bind(&self, invocation: &TokenStream) -> TokenStream {
        let value = &self.value;
        quote! { let #value = #invocation; }
    }

    pub fn items(&self) -> &[TokenStream] {
        match &self.way {
            Way::Rendered { items, .. } => items,
            Way::Fallible { success, .. } => success.items(),
            Way::Written(_) | Way::Borrowed => &[],
        }
    }

    pub fn slot(&self) -> TokenStream {
        match &self.way {
            Way::Written(crossing) => crossing.slot(Slot::OutOfRustReturn),
            Way::Borrowed => quote! { ::boltffi::__private::FfiBuf },
            Way::Rendered { carrier, .. } => carrier.clone(),
            Way::Fallible { success, .. } => {
                let success = success.slot();
                quote! { ::boltffi::__private::FfiFallible<#success> }
            }
        }
    }

    pub fn sent(&self) -> TokenStream {
        let value = &self.value;
        match &self.way {
            Way::Written(crossing) => {
                let crosses = crossing.by_value();
                quote! { #crosses::send_return(#value) }
            }
            Way::Borrowed => quote! { ::boltffi::__private::FfiBuf::wire_encode(&#value) },
            Way::Rendered { sent, .. } => sent.clone(),
            Way::Fallible { success, error } => {
                let success_value = &success.value;
                let success_sent = success.sent();
                quote! {
                    match #value {
                        ::core::result::Result::Ok(#success_value) => {
                            ::boltffi::__private::FfiFallible::succeeded(#success_sent)
                        }
                        ::core::result::Result::Err(#error) => {
                            ::boltffi::__private::FfiFallible::failed(
                                ::boltffi::__private::FfiBuf::from_vec(
                                    ::boltffi::__private::wire::WireEncode::<_>::into_wire_bytes(#error)
                                )
                            )
                        }
                    }
                }
            }
        }
    }

    pub fn rejected(&self) -> TokenStream {
        match &self.way {
            Way::Written(crossing) => {
                let crosses = crossing.by_value();
                quote! { #crosses::rejected_return() }
            }
            Way::Borrowed => quote! { ::boltffi::__private::FfiBuf::default() },
            Way::Rendered { absent, .. } => absent.clone(),
            Way::Fallible { .. } => quote! { ::boltffi::__private::FfiFallible::rejected() },
        }
    }

    fn returned<S: Target>(
        plan: Option<&Crossing<S>>,
        source: rust_api::Return<'_>,
        value: Ident,
        handles: Option<Handles<'_, '_, '_, S>>,
    ) -> Result<Option<Self>, Error> {
        let Some(plan) = plan else {
            return Ok(None);
        };
        let way = match plan.resolved() {
            Crossing::Encoded(encoded) => {
                S::require_returned_buffer(encoded.shape())?;
                wrapper::encoded::require_runtime_wire(encoded.read().root())?;
                match source.borrowed_value() {
                    true => Way::Borrowed,
                    false => {
                        Way::Written(Box::new(TypeCrossing::new(source.value_written_type()?)))
                    }
                }
            }
            Crossing::Direct(_)
            | Crossing::ScalarOption { .. }
            | Crossing::DirectVec { .. }
            | Crossing::Custom { .. }
            | Crossing::Handle {
                target: HandleTarget::Class(_),
                ..
            } => Way::Written(Box::new(TypeCrossing::new(source.value_written_type()?))),
            Crossing::Handle {
                target: HandleTarget::Callback(callback),
                carrier,
                presence,
            } => {
                let handles = handles.ok_or(Error::UnsupportedExpansion(
                    "callback returned where only values cross",
                ))?;
                let carrier_tokens = S::handle_carrier(*carrier);
                Way::Rendered {
                    items: Vec::new(),
                    carrier: carrier_tokens.ty().clone(),
                    sent: S::callback(callback::Input::new(
                        handles.expansion,
                        *callback,
                        *carrier,
                        value.clone(),
                        source.callback_return(*presence)?,
                    ))?,
                    absent: carrier_tokens.zero().clone(),
                }
            }
            Crossing::Handle {
                target: HandleTarget::Stream(_),
                ..
            } => return Err(Error::UnsupportedExpansion("stream handle return")),
            Crossing::Closure(closure) => {
                let handles = handles.ok_or(Error::UnsupportedExpansion(
                    "closure returned where only values cross",
                ))?;
                let (items, carrier, sent) =
                    S::closure(closure, &source.closure()?, &value, handles.owner)?;
                Way::Rendered {
                    items,
                    carrier,
                    sent,
                    absent: S::absent_closure(),
                }
            }
        };
        Ok(Some(Self { value, way }))
    }
}

impl InvokeReturn {
    pub fn new(returned: Option<ReturnCrossing>) -> Self {
        Self { returned }
    }

    pub fn return_type(&self) -> TokenStream {
        match &self.returned {
            Some(returned) => {
                let slot = returned.slot();
                quote! { -> #slot }
            }
            None => TokenStream::new(),
        }
    }

    pub fn items(&self) -> &[TokenStream] {
        self.returned.as_ref().map_or(&[], ReturnCrossing::items)
    }

    pub fn body(&self, call: TokenStream) -> TokenStream {
        match &self.returned {
            Some(returned) => {
                let bound = returned.bind(&call);
                let sent = returned.sent();
                quote! {
                    #bound
                    #sent
                }
            }
            None => quote! { #call; },
        }
    }

    pub fn failure(&self) -> TokenStream {
        match &self.returned {
            Some(returned) => {
                let rejected = returned.rejected();
                quote! { return #rejected; }
            }
            None => quote! { return; },
        }
    }
}
