use boltffi_ast::{FnSig, ReturnDef, TypeExpr};
use boltffi_binding::{
    ClosureForm, ClosureParameter, ClosureRegistration, ClosureReturn, ErrorDecl, HandlePresence,
    ImportedCallable, IntoRust, Native, OutgoingParam, ParamPlan, Receive, ReturnPlan, Wasm32,
    WritePlan, native,
};
use proc_macro2::TokenStream;
use quote::quote;
use syn::{Ident, LitStr, Type};

use crate::expansion::{
    error::Error,
    rust_api,
    wrapper::{
        self, encoded, names,
        projection::{Lent, Slot, TypeCrossing},
        returns::{ReturnSurface, encoded::ReturnedBuffer},
    },
};

use super::Parameters;

pub struct Input<'lowered, S: boltffi_binding::SurfaceLower> {
    closure: ForeignClosure<'lowered, S>,
    source: rust_api::Closure,
    ident: Ident,
    failure: TokenStream,
}

impl<'lowered, S: boltffi_binding::SurfaceLower> Input<'lowered, S> {
    pub fn new(
        closure: &'lowered ClosureParameter<S, IntoRust>,
        source: rust_api::Closure,
        ident: Ident,
        failure: TokenStream,
    ) -> Self {
        Self {
            closure: ForeignClosure::Parameter(closure),
            source,
            ident,
            failure,
        }
    }

    pub fn returned(
        closure: &'lowered ClosureReturn<S, IntoRust>,
        source: rust_api::Closure,
        ident: Ident,
        failure: TokenStream,
    ) -> Self {
        Self {
            closure: ForeignClosure::Return(closure),
            source,
            ident,
            failure,
        }
    }
}

#[derive(Clone, Copy)]
enum ForeignClosure<'lowered, S: boltffi_binding::SurfaceLower> {
    Parameter(&'lowered ClosureParameter<S, IntoRust>),
    Return(&'lowered ClosureReturn<S, IntoRust>),
}

impl<'lowered, S: boltffi_binding::SurfaceLower> ForeignClosure<'lowered, S> {
    fn form(self) -> ClosureForm {
        match self {
            Self::Parameter(closure) => closure.form(),
            Self::Return(closure) => closure.form(),
        }
    }

    fn presence(self) -> HandlePresence {
        match self {
            Self::Parameter(closure) => closure.presence(),
            Self::Return(closure) => closure.presence(),
        }
    }

    fn registration(self) -> &'lowered ClosureRegistration<S, IntoRust> {
        match self {
            Self::Parameter(closure) => closure.registration(),
            Self::Return(closure) => closure.registration(),
        }
    }

    fn invoke(self) -> &'lowered ImportedCallable<S> {
        match self {
            Self::Parameter(closure) => closure.invoke(),
            Self::Return(closure) => closure.invoke(),
        }
    }
}

impl<'lowered> Input<'lowered, Native> {
    pub fn render(self) -> Result<Parameters, Error> {
        match self.closure.registration().shape() {
            native::ClosureRegistration::InvokeContextRelease => self.invoke_context(),
        }
    }

    fn invoke_context(self) -> Result<Parameters, Error> {
        let ident = &self.ident;
        let closure_binding =
            ClosureBinding::new(&self.source, self.closure.form(), self.closure.presence())?;
        let invoke = ClosureInvoke::<Native>::new(
            self.closure.invoke(),
            self.source.signature(),
            &closure_binding,
        )?;
        let invoke_parameters = invoke.parameters()?;
        let callback = names::derived(ident, "call");
        let owner = names::derived(ident, "owner");
        let carrier = names::derived(ident, "closure");
        let return_tokens = invoke.return_tokens()?;
        let return_type = return_tokens.ffi_return_type();
        let setup = &invoke_parameters.setup;
        let call_arguments = &invoke_parameters.arguments;
        let call = quote! {
            #(#setup)*
            #callback(#owner.context() #(, #call_arguments)*)
        };
        let body = return_tokens.body(call);
        let closure = closure_binding.native_binding(ident, &callback, &owner, body)?;
        let closure_carrier =
            wrapper::closure::NativeCarrier::new(&invoke_parameters.ffi_types, &return_type);
        let (carrier_type, ownership) = match (self.closure, self.closure.presence()) {
            (ForeignClosure::Parameter(_), HandlePresence::Required) => (
                closure_carrier.required(),
                quote! { let (#callback, #owner) = #carrier.into_owned(); },
            ),
            (ForeignClosure::Return(_), HandlePresence::Required) => {
                let failure = &self.failure;
                (
                    closure_carrier.nullable(),
                    quote! {
                        let Some(#carrier) = #carrier.into_present() else {
                            ::boltffi::__private::set_last_error(concat!(stringify!(#ident), ": null closure"));
                            #failure
                        };
                        let (#callback, #owner) = #carrier.into_owned();
                    },
                )
            }
            _ => (
                closure_carrier.nullable(),
                quote! {
                    let (#callback, #owner) = #carrier
                        .into_present()
                        .map(::boltffi::__private::FfiClosure::into_owned)
                        .unzip();
                },
            ),
        };
        let (received, checked) = match self.closure {
            ForeignClosure::Parameter(_) => (vec![ownership], vec![closure]),
            ForeignClosure::Return(_) => (Vec::new(), vec![ownership, closure]),
        };

        Ok(Parameters {
            ffi_parameters: vec![quote! { #carrier: #carrier_type }],
            ffi_types: vec![carrier_type],
            received,
            checked,
            arguments: vec![quote! { #ident }],
            ..Parameters::default()
        })
    }
}

impl<'lowered> Input<'lowered, Wasm32> {
    pub fn render(self) -> Result<Parameters, Error> {
        let ident = &self.ident;
        let closure_binding =
            ClosureBinding::new(&self.source, self.closure.form(), self.closure.presence())?;
        let invoke = ClosureInvoke::<Wasm32>::new(
            self.closure.invoke(),
            self.source.signature(),
            &closure_binding,
        )?;
        let invoke_parameters = invoke.parameters()?;
        let return_tokens = invoke.return_tokens()?;
        let registration = self.closure.registration().shape();
        let call = Ident::new(registration.call().name().as_str(), ident.span());
        let free = Ident::new(registration.free().name().as_str(), ident.span());
        let import_module = LitStr::new(registration.call().module().as_str(), ident.span());
        let owner = names::derived(ident, "owner");
        let return_type = return_tokens.ffi_return_type();
        let setup = &invoke_parameters.setup;
        let call_arguments = &invoke_parameters.arguments;
        let call_body = quote! {
            #(#setup)*
            #call(#owner.handle() #(, #call_arguments)*)
        };
        let body = return_tokens.body(call_body);
        let closure = closure_binding.wasm_binding(ident, &owner, body, &self.failure)?;

        let ffi_parameters = invoke_parameters
            .ffi_types
            .iter()
            .enumerate()
            .map(|(index, parameter_type)| {
                let name = names::indexed("ffi_arg", index);
                quote! { #name: #parameter_type }
            })
            .collect::<Vec<_>>();

        let ownership = quote! {
            let #owner = (#ident != 0).then(|| {
                ::boltffi::__private::WasmCallbackOwner::new(#ident, #free)
            });
        };
        let conversion = quote! {
            #[link(wasm_import_module = #import_module)]
            unsafe extern "C" {
                fn #call(handle: u32 #(, #ffi_parameters)*) #return_type;
                fn #free(handle: u32);
            }
            #closure
        };
        let (received, checked) = match self.closure {
            ForeignClosure::Parameter(_) => (vec![ownership], vec![conversion]),
            ForeignClosure::Return(_) => (Vec::new(), vec![ownership, conversion]),
        };
        Ok(Parameters {
            ffi_parameters: vec![quote! { #ident: u32 }],
            ffi_types: vec![quote! { u32 }],
            received,
            checked,
            arguments: vec![quote! { #ident }],
            ..Parameters::default()
        })
    }
}

struct ClosureInvoke<'lowered, 'rust, S: boltffi_binding::SurfaceLower> {
    callable: &'lowered ImportedCallable<S>,
    source: &'lowered FnSig,
    closure_binding: &'rust ClosureBinding,
}

impl<'lowered, 'rust, S: boltffi_binding::SurfaceLower> ClosureInvoke<'lowered, 'rust, S> {
    fn new(
        callable: &'lowered ImportedCallable<S>,
        source: &'lowered FnSig,
        closure_binding: &'rust ClosureBinding,
    ) -> Result<Self, Error> {
        if callable.params().len() != source.parameters.len() {
            return Err(Error::SourceSyntaxMismatch(
                "source closure parameter count does not match binding invoke parameter count",
            ));
        }
        Ok(Self {
            callable,
            source,
            closure_binding,
        })
    }

    fn parameters(&self) -> Result<Lent, Error> {
        self.callable
            .params()
            .iter()
            .zip(self.closure_binding.parameters())
            .enumerate()
            .map(|(index, (param, rust_type))| {
                let OutgoingParam::Value(plan) = param.payload() else {
                    return Err(Error::UnsupportedExpansion(
                        "nested closure invoke parameter",
                    ));
                };
                match plan {
                    ParamPlan::Encoded { codec, .. } => {
                        encoded::require_runtime_wire(codec.root())?
                    }
                    ParamPlan::Custom { .. }
                    | ParamPlan::Direct { .. }
                    | ParamPlan::DirectVec { .. } => {}
                    ParamPlan::Handle { .. } | ParamPlan::ScalarOption { .. } => {
                        return Err(Error::UnsupportedExpansion(
                            "closure invoke parameter shape",
                        ));
                    }
                }
                Lent::new(
                    &names::indexed("arg", index),
                    &TypeCrossing::new(rust_type.clone()),
                    Receive::ByValue,
                )
            })
            .collect()
    }
}

impl<'lowered, 'rust, S: ReturnSurface> ClosureInvoke<'lowered, 'rust, S> {
    fn return_tokens(&self) -> Result<ForeignClosureReturnTokens, Error> {
        ForeignClosureReturn::new(
            self.callable.returns().plan(),
            self.callable.error(),
            &self.source.returns,
            self.closure_binding.return_type(),
        )
        .render()
    }
}

struct ForeignClosureReturn<'lowered, S: boltffi_binding::SurfaceLower> {
    plan: &'lowered ReturnPlan<S, IntoRust>,
    error: &'lowered ErrorDecl<S, IntoRust>,
    source: &'lowered ReturnDef,
    rust_type: Option<Type>,
}

impl<'lowered, S: boltffi_binding::SurfaceLower> ForeignClosureReturn<'lowered, S> {
    fn new(
        plan: &'lowered ReturnPlan<S, IntoRust>,
        error: &'lowered ErrorDecl<S, IntoRust>,
        source: &'lowered ReturnDef,
        rust_type: Option<&Type>,
    ) -> Self {
        Self {
            plan,
            error,
            source,
            rust_type: rust_type.cloned(),
        }
    }

    fn rust_fallible_return(&self) -> Result<RustFallibleReturn, Error> {
        let fallible = rust_api::Return::new(self.source).fallible()?;
        Ok(RustFallibleReturn {
            ok_type: fallible.ok_written_type()?,
            error_type: fallible.error_written_type()?,
            error_source: fallible.error().clone(),
        })
    }

    fn encoded_expression(
        &self,
        codec: &'lowered WritePlan,
        rust_type: &Type,
        source_type: &TypeExpr,
        bytes: TokenStream,
    ) -> Result<TokenStream, Error> {
        encoded::incoming::Value::new(codec.root()).expression(encoded::incoming::Bytes::new(
            rust_type,
            source_type,
            bytes,
            quote! { panic!("closure encoded return conversion failed: {:?}", error) },
        ))
    }

    fn error_expression(
        &self,
        result: &RustFallibleReturn,
        bytes: TokenStream,
    ) -> Result<TokenStream, Error> {
        let ErrorDecl::EncodedViaReturnSlot { codec, .. } = self.error else {
            return Err(Error::SourceSyntaxMismatch(
                "fallible closure requires an encoded error",
            ));
        };
        let declared = self.encoded_expression(
            codec,
            &result.error_type,
            &result.error_source,
            bytes.clone(),
        )?;
        Ok(encoded::callback_error::callback_error_value(
            &result.error_type,
            quote! { ::core::result::Result::Ok(#bytes) },
            declared,
        ))
    }
}

impl<'lowered, S: ReturnSurface> ForeignClosureReturn<'lowered, S> {
    fn render(self) -> Result<ForeignClosureReturnTokens, Error> {
        let source = rust_api::Return::new(self.source);
        match self.error {
            ErrorDecl::None(_) => {
                if matches!(self.plan, ReturnPlan::Void) != matches!(self.source, ReturnDef::Void) {
                    return Err(Error::SourceSyntaxMismatch(
                        "source closure invoke return does not match binding return plan",
                    ));
                }
                self.slot(source, self.rust_type.as_ref())
            }
            ErrorDecl::EncodedViaReturnSlot { shape, .. } => {
                shape.require_by_value()?;
                let result = self.rust_fallible_return()?;
                let error = self.error_expression(&result, quote! { __boltffi_error_bytes })?;
                let success = self.slot(source.ok()?, Some(&result.ok_type))?;
                Ok(ForeignClosureReturnTokens::Fallible {
                    success: Box::new(success),
                    error,
                })
            }
        }
    }

    fn slot(
        &self,
        source: rust_api::Return<'lowered>,
        rust_type: Option<&Type>,
    ) -> Result<ForeignClosureReturnTokens, Error> {
        let rust_type = || {
            rust_type.cloned().ok_or(Error::SourceSyntaxMismatch(
                "closure invoke return requires source return type",
            ))
        };
        match self.plan {
            ReturnPlan::Void => Ok(ForeignClosureReturnTokens::Void),
            ReturnPlan::Custom { .. } => Ok(ForeignClosureReturnTokens::Crossed(Box::new(
                TypeCrossing::new(rust_type()?),
            ))),
            ReturnPlan::DirectViaReturnSlot { .. } => Ok(ForeignClosureReturnTokens::Crossed(
                Box::new(TypeCrossing::new(rust_type()?)),
            )),
            ReturnPlan::ScalarOptionViaReturnSlot { primitive, .. } => {
                source.scalar_option(*primitive)?;
                let received = wrapper::returns::scalar_option::IncomingInput::new(
                    rust_type()?,
                    quote! { __boltffi_result_value },
                )
                .render();
                Ok(ForeignClosureReturnTokens::ScalarOption {
                    value: received.value().clone(),
                    ffi_type: received.slot().clone(),
                })
            }
            ReturnPlan::DirectVecViaReturnSlot { .. } => {
                let value = wrapper::returns::direct_vec::IncomingInput::new(
                    source.direct_vec_element_type()?,
                    quote! { __boltffi_result_buf },
                )
                .render();
                Ok(ForeignClosureReturnTokens::DirectVec { value })
            }
            ReturnPlan::EncodedViaReturnSlot { codec, shape, .. } => {
                encoded::require_runtime_wire(codec.root())?;
                shape.require_by_value()?;
                Ok(ForeignClosureReturnTokens::Crossed(Box::new(
                    TypeCrossing::new(rust_type()?),
                )))
            }
            ReturnPlan::HandleViaReturnSlot { .. } | ReturnPlan::ClosureViaReturnSlot(_) => {
                Err(Error::UnsupportedExpansion("closure invoke return shape"))
            }
        }
    }
}

enum ForeignClosureReturnTokens {
    Void,
    Crossed(Box<TypeCrossing>),
    ScalarOption {
        value: TokenStream,
        ffi_type: TokenStream,
    },
    DirectVec {
        value: TokenStream,
    },
    Fallible {
        success: Box<ForeignClosureReturnTokens>,
        error: TokenStream,
    },
}

impl ForeignClosureReturnTokens {
    fn received(&self, raw: TokenStream) -> TokenStream {
        match self {
            Self::Void => quote! { () },
            Self::Crossed(crossing) => Self::received_through(crossing, raw),
            Self::DirectVec { value } => quote! {
                {
                    let __boltffi_result_buf = #raw;
                    #value
                }
            },
            Self::ScalarOption { value, .. } => quote! {
                {
                    let __boltffi_result_value = #raw;
                    #value
                }
            },
            Self::Fallible { .. } => raw,
        }
    }

    fn received_through(crossing: &TypeCrossing, raw: TokenStream) -> TokenStream {
        let crosses = crossing.by_value();
        TypeCrossing::received_or(
            quote! { unsafe { #crosses::receive_return(#raw) } },
            quote! { "closure return" },
            &quote! { panic!("boltffi: a foreign closure returned a value Rust rejected") },
        )
    }

    fn ffi_return_type(&self) -> TokenStream {
        match self {
            Self::Void => TokenStream::new(),
            _ => {
                let value_type = self.value_type();
                quote! { -> #value_type }
            }
        }
    }

    fn value_type(&self) -> TokenStream {
        match self {
            Self::Void => quote! { () },
            Self::ScalarOption { ffi_type, .. } => quote! { #ffi_type },
            Self::Crossed(crossing) => crossing.slot(Slot::IntoRustReturn),
            Self::DirectVec { .. } => quote! { ::boltffi::__private::FfiBuf },
            Self::Fallible { success, .. } => {
                let success_type = success.value_type();
                quote! { ::boltffi::__private::FfiFallible<#success_type> }
            }
        }
    }

    fn body(&self, call: TokenStream) -> TokenStream {
        match self {
            Self::Void => quote! {
                unsafe {
                    #call;
                }
            },
            Self::DirectVec { .. } | Self::ScalarOption { .. } => {
                self.received(quote! { unsafe { #call } })
            }
            Self::Crossed(_) => {
                let received = self.received(quote! { __boltffi_returned });
                quote! {
                    {
                        let __boltffi_returned = unsafe { #call };
                        #received
                    }
                }
            }
            Self::Fallible { success, error } => {
                let success_value = success.received(quote! { __boltffi_success });
                quote! {
                    {
                        let __boltffi_fallible = unsafe { #call };
                        match __boltffi_fallible.settle() {
                            Ok(Ok(__boltffi_success)) => Ok(#success_value),
                            Ok(Err(__boltffi_error_buf)) => {
                                let __boltffi_error_bytes = unsafe {
                                    __boltffi_error_buf.as_byte_slice()
                                };
                                Err(#error)
                            }
                            Err(outcome) => panic!(
                                "boltffi: foreign closure ended with unknown outcome {}",
                                outcome.code()
                            ),
                        }
                    }
                }
            }
        }
    }
}

struct RustFallibleReturn {
    ok_type: Type,
    error_type: Type,
    error_source: TypeExpr,
}

enum ClosureBinding {
    ImplTrait(wrapper::closure::Signature),
    Boxed(wrapper::closure::Signature, Type),
    NullableBoxed(wrapper::closure::Signature, Type),
}

impl ClosureBinding {
    fn new(
        source: &rust_api::Closure,
        closure_form: ClosureForm,
        closure_presence: HandlePresence,
    ) -> Result<Self, Error> {
        if source.function() != closure_form {
            return Err(Error::SourceSyntaxMismatch(
                "source closure parameter form does not match binding closure",
            ));
        }
        let signature = wrapper::closure::Signature::from_source(source.signature())?;
        let closure_binding = match (closure_presence, source.form()) {
            (HandlePresence::Required, rust_api::ClosureSourceForm::BoxedDyn) => {
                Ok(Self::Boxed(signature, source.ty()?))
            }
            (HandlePresence::Required, rust_api::ClosureSourceForm::ImplTrait) => {
                Ok(Self::ImplTrait(signature))
            }
            (HandlePresence::Nullable, rust_api::ClosureSourceForm::NullableBoxedDyn) => {
                Ok(Self::NullableBoxed(signature, source.ty()?))
            }
            (HandlePresence::Required, rust_api::ClosureSourceForm::FunctionPointer) => {
                Err(Error::Unsupported(
                    "a `fn` pointer parameter can't cross yet; take `impl Fn(..)` or \
                     `Box<dyn Fn(..)>` instead",
                ))
            }
            _ => Err(Error::SourceSyntaxMismatch(
                "source closure parameter form does not match binding closure",
            )),
        }?;
        Ok(closure_binding)
    }

    fn parameters(&self) -> &[Type] {
        match self {
            Self::ImplTrait(signature)
            | Self::Boxed(signature, _)
            | Self::NullableBoxed(signature, _) => &signature.parameters,
        }
    }

    fn return_type(&self) -> Option<&Type> {
        match self {
            Self::ImplTrait(signature)
            | Self::Boxed(signature, _)
            | Self::NullableBoxed(signature, _) => signature.return_type.as_ref(),
        }
    }

    fn rust_parameters(&self) -> Vec<TokenStream> {
        self.parameters()
            .iter()
            .enumerate()
            .map(|(index, rust_type)| {
                let value = names::indexed("arg", index);
                quote! { #value: #rust_type }
            })
            .collect()
    }

    fn native_binding(
        &self,
        ident: &Ident,
        callback: &Ident,
        owner: &Ident,
        body: TokenStream,
    ) -> Result<TokenStream, Error> {
        let rust_parameters = self.rust_parameters();
        match self {
            Self::ImplTrait(_) => Ok(quote! {
                let #ident = move |#(#rust_parameters),*| {
                    #body
                };
            }),
            Self::Boxed(_, ty) => Ok(quote! {
                let #ident: #ty = Box::new(move |#(#rust_parameters),*| {
                    #body
                });
            }),
            Self::NullableBoxed(_, ty) => Ok(quote! {
                let #ident: #ty = match (#callback, #owner) {
                    (Some(#callback), Some(#owner)) => {
                        Some(Box::new(move |#(#rust_parameters),*| {
                            #body
                        }) as _)
                    }
                    _ => None,
                };
            }),
        }
    }

    fn wasm_binding(
        &self,
        ident: &Ident,
        owner: &Ident,
        body: TokenStream,
        failure: &TokenStream,
    ) -> Result<TokenStream, Error> {
        let rust_parameters = self.rust_parameters();
        match self {
            Self::ImplTrait(_) => Ok(quote! {
                let Some(#owner) = #owner else {
                    ::boltffi::__private::set_last_error(concat!(stringify!(#ident), ": null closure handle"));
                    #failure
                };
                let #ident = move |#(#rust_parameters),*| {
                    #body
                };
            }),
            Self::Boxed(_, ty) => Ok(quote! {
                let Some(#owner) = #owner else {
                    ::boltffi::__private::set_last_error(concat!(stringify!(#ident), ": null closure handle"));
                    #failure
                };
                let #ident: #ty = Box::new(move |#(#rust_parameters),*| {
                    #body
                });
            }),
            Self::NullableBoxed(_, ty) => Ok(quote! {
                let #ident: #ty = #owner.map(|#owner| {
                    Box::new(move |#(#rust_parameters),*| { #body }) as _
                });
            }),
        }
    }
}
