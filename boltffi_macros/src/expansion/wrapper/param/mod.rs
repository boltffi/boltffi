use boltffi_binding::{Crossing, HandlePresence, HandleTarget, Param, Receive};
use proc_macro2::TokenStream;
use quote::quote;
use syn::Ident;

use crate::expansion::{
    error::Error,
    rust_api,
    wrapper::{
        encoded, names,
        projection::{Slot, TypeCrossing},
        target::Target,
    },
};

pub mod closure;
pub mod handle;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Retention {
    Borrowed,
    Retained,
}

#[derive(Default)]
pub struct Parameters {
    pub items: Vec<TokenStream>,
    pub ffi_parameters: Vec<TokenStream>,
    pub ffi_types: Vec<TokenStream>,
    pub received: Vec<TokenStream>,
    pub checked: Vec<TokenStream>,
    pub writebacks: Vec<TokenStream>,
    pub setup: Vec<TokenStream>,
    pub arguments: Vec<TokenStream>,
}

impl Parameters {
    pub fn lent(ident: &Ident, crossing: &TypeCrossing, receive: Receive) -> Result<Self, Error> {
        let (crosses, slot) = match receive {
            Receive::ByValue => (crossing.by_value(), crossing.slot(Slot::OutOfRustParam)),
            Receive::ByRef => (crossing.by_ref(), crossing.slot(Slot::OutOfRustRefParam)),
            Receive::ByMutRef => {
                return Err(Error::UnsupportedExpansion(
                    "mutable borrowed argument lent to a foreign function",
                ));
            }
        };
        let lent = names::parameter(ident, "lent");
        Ok(Self {
            ffi_types: vec![slot],
            setup: vec![quote! { let #lent = #crosses::lend(#ident); }],
            arguments: vec![quote! { #crosses::lent_param(&#lent) }],
            ..Self::default()
        })
    }

    pub fn incoming<S: Target>(
        param: &Param<S>,
        source: rust_api::Parameter<'_>,
        rejection: &TokenStream,
        retention: Retention,
    ) -> Result<Self, Error> {
        let ident = source.ident()?;
        match param.crossing() {
            Crossing::Closure(closure) => S::closure_param(closure::Input::new(
                closure,
                source.closure()?,
                ident,
                rejection.clone(),
            )),
            crossing => Self::value(
                crossing,
                param.receive(),
                ident,
                source,
                rejection,
                retention,
            ),
        }
    }

    pub fn projected(
        ident: Ident,
        crossing: &TypeCrossing,
        receive: Receive,
        retention: Retention,
        rejection: &TokenStream,
    ) -> Self {
        let (slot, crosses) = match receive {
            Receive::ByValue => (crossing.slot(Slot::IntoRustParam), crossing.by_value()),
            Receive::ByRef => (crossing.slot(Slot::IntoRustRefParam), crossing.by_ref()),
            Receive::ByMutRef => (crossing.slot(Slot::IntoRustMutParam), crossing.by_mut()),
        };
        let held = names::parameter(&ident, "storage");
        let (stored, acquired, argument, writeback) = match (receive, retention) {
            (Receive::ByValue, _) => (
                ident.clone(),
                quote! { #crosses::receive_param(#ident) },
                quote! { #ident },
                None,
            ),
            (Receive::ByRef, Retention::Borrowed) => (
                held.clone(),
                quote! { #crosses::hold(#ident) },
                quote! { #crosses::borrow(&#held) },
                None,
            ),
            (Receive::ByMutRef, Retention::Borrowed) => (
                held.clone(),
                quote! { #crosses::hold(#ident) },
                quote! { #crosses::borrow_mut(&mut #held) },
                Some(quote! { unsafe { #crosses::write_back(#held, #ident) }; }),
            ),
            (Receive::ByRef, Retention::Retained) => (
                held.clone(),
                quote! { #crosses::retain(#ident) },
                quote! { #crosses::borrow_retained(&#held) },
                None,
            ),
            (Receive::ByMutRef, Retention::Retained) => (
                held.clone(),
                quote! { #crosses::retain(#ident) },
                quote! { #crosses::borrow_retained(&mut #held) },
                None,
            ),
        };
        let mutable = matches!(receive, Receive::ByMutRef).then(|| quote! { mut });
        let value =
            TypeCrossing::received_or(quote! { #stored }, quote! { stringify!(#ident) }, rejection);
        Self {
            ffi_parameters: vec![quote! { #ident: #slot }],
            ffi_types: vec![slot],
            received: vec![quote! { let #stored = unsafe { #acquired }; }],
            checked: vec![quote! { let #mutable #stored = #value; }],
            writebacks: writeback.into_iter().collect(),
            arguments: vec![argument],
            ..Self::default()
        }
    }

    fn value<S: Target>(
        crossing: &Crossing<S>,
        receive: Receive,
        ident: Ident,
        source: rust_api::Parameter<'_>,
        rejection: &TokenStream,
        retention: Retention,
    ) -> Result<Self, Error> {
        let receive = match crossing {
            Crossing::Direct(_) | Crossing::DirectVec { .. } => receive,
            Crossing::Encoded(encoded) => {
                encoded::require_runtime_wire(encoded.write().root())?;
                source.incoming_encoded_type().require_supported()?;
                receive
            }
            Crossing::ScalarOption { .. } => Receive::ByValue,
            Crossing::Custom { representation, .. } => {
                return Self::value(representation, receive, ident, source, rejection, retention);
            }
            Crossing::Handle {
                target: HandleTarget::Class(_),
                presence: HandlePresence::Nullable,
                ..
            } if matches!(receive, Receive::ByRef | Receive::ByMutRef) => {
                return Err(Error::UnsupportedExpansion(
                    "nullable borrowed class handle",
                ));
            }
            Crossing::Handle {
                target: HandleTarget::Class(_),
                ..
            } => receive,
            Crossing::Handle {
                target: HandleTarget::Callback(_),
                carrier,
                presence,
                ..
            } => {
                return S::handle_param(handle::Input::new(
                    handle::Plan::new(*carrier, *presence),
                    source,
                    ident,
                    rejection.clone(),
                ));
            }
            Crossing::Handle {
                target: HandleTarget::Stream(_),
                ..
            } => return Err(Error::UnsupportedExpansion("stream handle parameter")),
            Crossing::Closure(_) => {
                return Err(Error::UnsupportedExpansion("nested closure parameter"));
            }
        };
        let crossing = TypeCrossing::new(source.written_type()?);
        Ok(Self::projected(
            ident, &crossing, receive, retention, rejection,
        ))
    }
}

impl Extend<Parameters> for Parameters {
    fn extend<I: IntoIterator<Item = Parameters>>(&mut self, parameters: I) {
        parameters.into_iter().for_each(|parameter| {
            self.items.extend(parameter.items);
            self.ffi_parameters.extend(parameter.ffi_parameters);
            self.ffi_types.extend(parameter.ffi_types);
            self.received.extend(parameter.received);
            self.checked.extend(parameter.checked);
            self.writebacks.extend(parameter.writebacks);
            self.setup.extend(parameter.setup);
            self.arguments.extend(parameter.arguments);
        });
    }
}

impl FromIterator<Parameters> for Parameters {
    fn from_iter<I: IntoIterator<Item = Parameters>>(parameters: I) -> Self {
        let mut merged = Self::default();
        merged.extend(parameters);
        merged
    }
}
