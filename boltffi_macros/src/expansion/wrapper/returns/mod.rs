use boltffi_binding::{
    ClosureReturn, ErrorDecl, HandleTarget, Native, OutOfRust, ReturnDecl, ReturnPlan,
    SurfaceLower, Wasm32, native,
};
use proc_macro2::{Span, TokenStream};
use quote::quote;
use syn::{Ident, Type, parse_quote};

use crate::expansion::{
    contract::Expansion,
    error::Error,
    rust_api,
    wrapper::{
        self,
        closure::RustClosure,
        names,
        projection::{Slot, TypeCrossing},
    },
};

pub mod callback;
pub mod direct_vec;
pub mod encoded;
pub mod scalar_option;

pub trait ReturnSurface: SurfaceLower<BufferShape: encoded::ReturnedBuffer> {
    fn callback(input: callback::Input<'_, '_, Self>) -> Result<TokenStream, Error>;

    fn handle_carrier(
        carrier: Self::HandleCarrier,
    ) -> Result<wrapper::handle::CarrierTokens, Error>;

    fn closure(
        closure: &ClosureReturn<Self, OutOfRust>,
        source: &rust_api::Closure,
        value: &Ident,
        owner: &Ident,
    ) -> Result<(Vec<TokenStream>, TokenStream, TokenStream), Error>;

    fn absent_closure() -> TokenStream;
}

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

struct Handles<'expansion, 'lowered, 'owner, S: ReturnSurface> {
    owner: &'owner Ident,
    expansion: &'expansion Expansion<'lowered, S>,
}

impl ReturnCrossing {
    pub fn new<S: ReturnSurface>(
        returns: &ReturnDecl<S, OutOfRust>,
        error: &ErrorDecl<S, OutOfRust>,
        source: rust_api::Return<'_>,
        owner: &Ident,
        expansion: &Expansion<'_, S>,
    ) -> Result<Option<Self>, Error> {
        Self::crossing(
            returns.plan(),
            error,
            source,
            Some(Handles { owner, expansion }),
        )
    }

    pub fn of_value<S: ReturnSurface>(
        returns: &ReturnDecl<S, OutOfRust>,
        error: &ErrorDecl<S, OutOfRust>,
        source: rust_api::Return<'_>,
    ) -> Result<Option<Self>, Error> {
        Self::crossing(returns.plan(), error, source, None)
    }

    fn crossing<S: ReturnSurface>(
        plan: &ReturnPlan<S, OutOfRust>,
        error: &ErrorDecl<S, OutOfRust>,
        source: rust_api::Return<'_>,
        handles: Option<Handles<'_, '_, '_, S>>,
    ) -> Result<Option<Self>, Error> {
        let local = |role| names::local(role, Span::call_site());
        match error {
            ErrorDecl::None(_) => Self::returned(plan, source, local("result"), handles),
            ErrorDecl::EncodedViaReturnSlot { shape, .. } => {
                encoded::ReturnedBuffer::require_by_value(*shape)?;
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

    fn returned<S: ReturnSurface>(
        plan: &ReturnPlan<S, OutOfRust>,
        source: rust_api::Return<'_>,
        value: Ident,
        handles: Option<Handles<'_, '_, '_, S>>,
    ) -> Result<Option<Self>, Error> {
        let way = match plan.crossing() {
            ReturnPlan::Void => return Ok(None),
            ReturnPlan::EncodedViaReturnSlot { codec, shape, .. } => {
                encoded::ReturnedBuffer::require_by_value(*shape)?;
                wrapper::encoded::require_runtime_wire(codec.root())?;
                match source.borrowed_value()? {
                    true => Way::Borrowed,
                    false => Way::Written(Box::new(TypeCrossing::new(Self::written(source)?))),
                }
            }
            ReturnPlan::ScalarOptionViaReturnSlot { primitive, .. } => {
                source.scalar_option(*primitive)?;
                Way::Written(Box::new(TypeCrossing::new(Self::written(source)?)))
            }
            ReturnPlan::DirectViaReturnSlot { .. }
            | ReturnPlan::DirectVecViaReturnSlot { .. }
            | ReturnPlan::Custom { .. }
            | ReturnPlan::HandleViaReturnSlot {
                target: HandleTarget::Class(_),
                ..
            } => Way::Written(Box::new(TypeCrossing::new(Self::written(source)?))),
            ReturnPlan::HandleViaReturnSlot {
                target: target @ HandleTarget::Callback(callback),
                carrier,
                presence,
            } => {
                let handles = handles.ok_or(Error::UnsupportedExpansion(
                    "callback returned where only values cross",
                ))?;
                let carrier_tokens = S::handle_carrier(*carrier)?;
                Way::Rendered {
                    items: Vec::new(),
                    carrier: carrier_tokens.ty().clone(),
                    sent: S::callback(callback::Input::new(
                        handles.expansion,
                        *callback,
                        *carrier,
                        value.clone(),
                        source.callback_return(target, *presence)?,
                    ))?,
                    absent: carrier_tokens.zero().clone(),
                }
            }
            ReturnPlan::HandleViaReturnSlot {
                target: HandleTarget::Stream(_),
                ..
            } => return Err(Error::UnsupportedExpansion("stream handle return")),
            ReturnPlan::ClosureViaReturnSlot(closure) => {
                let handles = handles.ok_or(Error::UnsupportedExpansion(
                    "closure returned where only values cross",
                ))?;
                let (items, carrier, sent) = S::closure(
                    closure,
                    &source.closure(closure.presence())?,
                    &value,
                    handles.owner,
                )?;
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

    fn written(source: rust_api::Return<'_>) -> Result<Type, Error> {
        source.written_type()?.ok_or(Error::SourceSyntaxMismatch(
            "returned value has no written type",
        ))
    }
}

impl ReturnSurface for Native {
    fn callback(input: callback::Input<'_, '_, Self>) -> Result<TokenStream, Error> {
        input.render()
    }

    fn handle_carrier(
        carrier: Self::HandleCarrier,
    ) -> Result<wrapper::handle::CarrierTokens, Error> {
        wrapper::handle::CarrierTokens::native(carrier)
    }

    fn closure(
        closure: &ClosureReturn<Self, OutOfRust>,
        source: &rust_api::Closure,
        value: &Ident,
        owner: &Ident,
    ) -> Result<(Vec<TokenStream>, TokenStream, TokenStream), Error> {
        let native::ClosureRegistration::InvokeContextRelease = closure.registration().shape();
        let rust_closure = RustClosure::new(source, closure.form(), closure.presence())?;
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
}

impl ReturnSurface for Wasm32 {
    fn callback(input: callback::Input<'_, '_, Self>) -> Result<TokenStream, Error> {
        input.render()
    }

    fn handle_carrier(
        carrier: Self::HandleCarrier,
    ) -> Result<wrapper::handle::CarrierTokens, Error> {
        wrapper::handle::CarrierTokens::wasm32(carrier)
    }

    fn closure(
        closure: &ClosureReturn<Self, OutOfRust>,
        source: &rust_api::Closure,
        value: &Ident,
        owner: &Ident,
    ) -> Result<(Vec<TokenStream>, TokenStream, TokenStream), Error> {
        let registration = closure.registration().shape();
        let call = Ident::new(registration.call().name().as_str(), owner.span());
        let release = Ident::new(registration.free().name().as_str(), owner.span());
        let rust_closure = RustClosure::new(source, closure.form(), closure.presence())?;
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
}
