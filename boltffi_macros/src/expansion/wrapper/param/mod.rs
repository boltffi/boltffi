use boltffi_binding::{
    HandlePresence, HandleTarget, IncomingParam, IntoRust, ParamDecl, ParamPlan, Receive,
};
use proc_macro2::TokenStream;
use quote::quote;
use syn::Ident;

use crate::expansion::{
    error::Error,
    rust_api,
    wrapper::{
        encoded,
        export::ExportSurface,
        names,
        projection::{Slot, TypeCrossing},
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
    pub arguments: Vec<TokenStream>,
}

impl Parameters {
    pub fn incoming<S: ExportSurface>(
        param: &ParamDecl<S, IntoRust>,
        source: rust_api::Parameter<'_>,
        rejection: &TokenStream,
        retention: Retention,
    ) -> Result<Self, Error> {
        let ident = source.ident()?;
        match param.payload() {
            IncomingParam::Value(plan) => Self::value(plan, ident, source, rejection, retention),
            IncomingParam::Closure(closure) => S::closure_param(closure::Input::new(
                closure,
                source.closure(closure.presence())?,
                ident,
                rejection.clone(),
            )),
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

    fn value<S: ExportSurface>(
        plan: &ParamPlan<S, IntoRust>,
        ident: Ident,
        source: rust_api::Parameter<'_>,
        rejection: &TokenStream,
        retention: Retention,
    ) -> Result<Self, Error> {
        let receive = match plan {
            ParamPlan::Direct { receive, .. } | ParamPlan::DirectVec { receive, .. } => *receive,
            ParamPlan::Encoded { codec, receive, .. } => {
                encoded::require_runtime_wire(codec.root())?;
                source.incoming_encoded_type().require_supported()?;
                *receive
            }
            ParamPlan::ScalarOption { primitive } => {
                source.scalar_option(*primitive)?;
                Receive::ByValue
            }
            ParamPlan::Custom { representation, .. } => {
                return Self::value(representation, ident, source, rejection, retention);
            }
            ParamPlan::Handle {
                target: HandleTarget::Class(_),
                presence: HandlePresence::Nullable,
                receive: Receive::ByRef | Receive::ByMutRef,
                ..
            } => {
                return Err(Error::UnsupportedExpansion(
                    "nullable borrowed class handle",
                ));
            }
            ParamPlan::Handle {
                target: HandleTarget::Class(_),
                receive,
                ..
            } => *receive,
            ParamPlan::Handle {
                target: target @ HandleTarget::Callback(_),
                carrier,
                presence,
                ..
            } => {
                return S::handle_param(handle::Input::new(
                    handle::Plan::new(target, *carrier, *presence),
                    source,
                    ident,
                    rejection.clone(),
                ));
            }
            ParamPlan::Handle {
                target: HandleTarget::Stream(_),
                ..
            } => return Err(Error::UnsupportedExpansion("stream handle parameter")),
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
