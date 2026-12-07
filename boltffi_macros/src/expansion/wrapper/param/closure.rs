use boltffi_ast::FnSig;
use boltffi_binding::{
    Closure, ClosureRegistration, Crossing, HandlePresence, Native, Receive, Signature, Wasm32,
    native,
};
use proc_macro2::TokenStream;
use quote::quote;
use syn::{Ident, LitStr, Type};

use crate::expansion::{
    error::Error,
    rust_api,
    wrapper::{
        self, encoded, names, projection::TypeCrossing, returns::incoming::Incoming, target::Target,
    },
};

use super::Parameters;

pub struct Input<'lowered, S: boltffi_binding::SurfaceLower> {
    closure: &'lowered Closure<S>,
    flow: Flow,
    source: rust_api::Closure,
    ident: Ident,
    failure: TokenStream,
}

impl<'lowered, S: boltffi_binding::SurfaceLower> Input<'lowered, S> {
    pub fn new(
        closure: &'lowered Closure<S>,
        source: rust_api::Closure,
        ident: Ident,
        failure: TokenStream,
    ) -> Self {
        Self {
            closure,
            flow: Flow::Parameter,
            source,
            ident,
            failure,
        }
    }

    pub fn returned(
        closure: &'lowered Closure<S>,
        source: rust_api::Closure,
        ident: Ident,
        failure: TokenStream,
    ) -> Self {
        Self {
            closure,
            flow: Flow::Return,
            source,
            ident,
            failure,
        }
    }
}

#[derive(Clone, Copy)]
enum Flow {
    Parameter,
    Return,
}

fn outgoing_registration_into_rust() -> Error {
    Error::message("a closure that flows into Rust has an outgoing registration")
}

impl<'lowered> Input<'lowered, Native> {
    pub fn render(self) -> Result<Parameters, Error> {
        match self.closure.registration() {
            ClosureRegistration::Incoming(native::ClosureRegistration::InvokeContextRelease) => {
                self.invoke_context()
            }
            ClosureRegistration::Outgoing(_) => Err(outgoing_registration_into_rust()),
        }
    }

    fn invoke_context(self) -> Result<Parameters, Error> {
        let ident = &self.ident;
        let closure_binding = ClosureBinding::new(&self.source)?;
        let invoke = ClosureInvoke::<Native>::new(
            self.closure.invoke(),
            self.source.signature(),
            &closure_binding,
        );
        let invoke_parameters = invoke.parameters()?;
        let callback = names::derived(ident, "call");
        let owner = names::derived(ident, "owner");
        let carrier = names::derived(ident, "closure");
        let returned = invoke.returned()?;
        let return_type = returned.arrow();
        let setup = &invoke_parameters.setup;
        let call_arguments = &invoke_parameters.arguments;
        let call = quote! {
            #(#setup)*
            #callback(#owner.context() #(, #call_arguments)*)
        };
        let body = returned.body(call)?;
        let closure = closure_binding.native_binding(ident, &callback, &owner, body);
        let closure_carrier =
            wrapper::closure::NativeCarrier::new(&invoke_parameters.ffi_types, &return_type);
        let (carrier_type, ownership) = match (self.flow, self.closure.presence()) {
            (Flow::Parameter, HandlePresence::Required) => (
                closure_carrier.required(),
                quote! { let (#callback, #owner) = #carrier.into_owned(); },
            ),
            (Flow::Return, HandlePresence::Required) => {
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
        let (received, checked) = match self.flow {
            Flow::Parameter => (vec![ownership], vec![closure]),
            Flow::Return => (Vec::new(), vec![ownership, closure]),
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
        let ClosureRegistration::Incoming(registration) = self.closure.registration() else {
            return Err(outgoing_registration_into_rust());
        };
        let ident = &self.ident;
        let closure_binding = ClosureBinding::new(&self.source)?;
        let invoke = ClosureInvoke::<Wasm32>::new(
            self.closure.invoke(),
            self.source.signature(),
            &closure_binding,
        );
        let invoke_parameters = invoke.parameters()?;
        let returned = invoke.returned()?;
        let call = Ident::new(registration.call().name().as_str(), ident.span());
        let free = Ident::new(registration.free().name().as_str(), ident.span());
        let import_module = LitStr::new(registration.call().module().as_str(), ident.span());
        let owner = names::derived(ident, "owner");
        let return_type = returned.arrow();
        let setup = &invoke_parameters.setup;
        let call_arguments = &invoke_parameters.arguments;
        let call_body = quote! {
            #(#setup)*
            #call(#owner.handle() #(, #call_arguments)*)
        };
        let body = returned.body(call_body)?;
        let closure = closure_binding.wasm_binding(ident, &owner, body, &self.failure);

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
        let (received, checked) = match self.flow {
            Flow::Parameter => (vec![ownership], vec![conversion]),
            Flow::Return => (Vec::new(), vec![ownership, conversion]),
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
    callable: &'lowered Signature<S>,
    source: &'lowered FnSig,
    closure_binding: &'rust ClosureBinding,
}

impl<'lowered, 'rust, S: boltffi_binding::SurfaceLower> ClosureInvoke<'lowered, 'rust, S> {
    fn new(
        callable: &'lowered Signature<S>,
        source: &'lowered FnSig,
        closure_binding: &'rust ClosureBinding,
    ) -> Self {
        Self {
            callable,
            source,
            closure_binding,
        }
    }

    fn parameters(&self) -> Result<Parameters, Error> {
        self.callable
            .params()
            .iter()
            .zip(self.closure_binding.parameters())
            .enumerate()
            .map(|(index, (param, rust_type))| {
                match param.crossing() {
                    Crossing::Closure(_) => {
                        return Err(Error::UnsupportedExpansion(
                            "nested closure invoke parameter",
                        ));
                    }
                    Crossing::Encoded(encoded) => {
                        encoded::require_runtime_wire(encoded.read().root())?
                    }
                    Crossing::Custom { .. } | Crossing::Direct(_) | Crossing::DirectVec { .. } => {}
                    Crossing::Handle { .. } | Crossing::ScalarOption { .. } => {
                        return Err(Error::UnsupportedExpansion(
                            "closure invoke parameter shape",
                        ));
                    }
                }
                Parameters::lent(
                    &names::indexed("arg", index),
                    &TypeCrossing::new(rust_type.clone()),
                    Receive::ByValue,
                )
            })
            .collect()
    }
}

impl<'lowered, 'rust, S: Target> ClosureInvoke<'lowered, 'rust, S> {
    fn returned(&self) -> Result<Incoming<'lowered, S>, Error> {
        Incoming::of_value(self.callable, rust_api::Return::new(&self.source.returns))
    }
}

enum ClosureBinding {
    ImplTrait(wrapper::closure::Signature),
    Boxed(wrapper::closure::Signature, Type),
    NullableBoxed(wrapper::closure::Signature, Type),
}

impl ClosureBinding {
    fn new(source: &rust_api::Closure) -> Result<Self, Error> {
        let signature = wrapper::closure::Signature::from_source(source.signature())?;
        match source.form() {
            rust_api::ClosureSourceForm::BoxedDyn => Ok(Self::Boxed(signature, source.ty()?)),
            rust_api::ClosureSourceForm::ImplTrait => Ok(Self::ImplTrait(signature)),
            rust_api::ClosureSourceForm::NullableBoxedDyn => {
                Ok(Self::NullableBoxed(signature, source.ty()?))
            }
            rust_api::ClosureSourceForm::FunctionPointer => Err(Error::message(
                "a `fn` pointer parameter can't cross yet; take `impl Fn(..)` or \
                 `Box<dyn Fn(..)>` instead",
            )),
        }
    }

    fn parameters(&self) -> &[Type] {
        match self {
            Self::ImplTrait(signature)
            | Self::Boxed(signature, _)
            | Self::NullableBoxed(signature, _) => &signature.parameters,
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
    ) -> TokenStream {
        let rust_parameters = self.rust_parameters();
        match self {
            Self::ImplTrait(_) => quote! {
                let #ident = move |#(#rust_parameters),*| {
                    #body
                };
            },
            Self::Boxed(_, ty) => quote! {
                let #ident: #ty = Box::new(move |#(#rust_parameters),*| {
                    #body
                });
            },
            Self::NullableBoxed(_, ty) => quote! {
                let #ident: #ty = match (#callback, #owner) {
                    (Some(#callback), Some(#owner)) => {
                        Some(Box::new(move |#(#rust_parameters),*| {
                            #body
                        }) as _)
                    }
                    _ => None,
                };
            },
        }
    }

    fn wasm_binding(
        &self,
        ident: &Ident,
        owner: &Ident,
        body: TokenStream,
        failure: &TokenStream,
    ) -> TokenStream {
        let rust_parameters = self.rust_parameters();
        match self {
            Self::ImplTrait(_) => quote! {
                let Some(#owner) = #owner else {
                    ::boltffi::__private::set_last_error(concat!(stringify!(#ident), ": null closure handle"));
                    #failure
                };
                let #ident = move |#(#rust_parameters),*| {
                    #body
                };
            },
            Self::Boxed(_, ty) => quote! {
                let Some(#owner) = #owner else {
                    ::boltffi::__private::set_last_error(concat!(stringify!(#ident), ": null closure handle"));
                    #failure
                };
                let #ident: #ty = Box::new(move |#(#rust_parameters),*| {
                    #body
                });
            },
            Self::NullableBoxed(_, ty) => quote! {
                let #ident: #ty = #owner.map(|#owner| {
                    Box::new(move |#(#rust_parameters),*| { #body }) as _
                });
            },
        }
    }
}
