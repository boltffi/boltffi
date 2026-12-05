use boltffi_ast::{FnSig, ReturnDef};
use boltffi_binding::{
    ClosureForm, ExportedCallable, HandlePresence, IncomingParam, IntoRust, Native, ParamPlan,
    ReturnPlan, Wasm32,
};
use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::{Ident, Type};

use crate::expansion::{
    error::Error,
    rust_api,
    wrapper::{
        self,
        export::ExportSurface,
        names,
        param::{Parameters, Retention},
        projection::TypeCrossing,
        returns::ReturnCrossing,
    },
};

pub struct Signature {
    pub parameters: Vec<Type>,
    pub return_type: Option<Type>,
}

impl Signature {
    pub fn from_source(source: &FnSig) -> Result<Self, Error> {
        let parameters = source
            .parameters
            .iter()
            .map(|type_expr| {
                rust_api::TypeTokens::new(type_expr).map(rust_api::TypeTokens::into_type)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let return_type = match &source.returns {
            ReturnDef::Void => None,
            ReturnDef::Value(type_expr) => Some(rust_api::TypeTokens::new(type_expr)?.into_type()),
        };
        Ok(Self {
            parameters,
            return_type,
        })
    }

    pub fn return_tokens(&self) -> TokenStream {
        match &self.return_type {
            Some(ty) => quote! { -> #ty },
            None => TokenStream::new(),
        }
    }
}

pub struct Invoke<'lowered, S: boltffi_binding::SurfaceLower> {
    callable: &'lowered ExportedCallable<S>,
    source: &'lowered FnSig,
    signature: &'lowered Signature,
}

pub struct NativeCarrier {
    call: TokenStream,
}

impl NativeCarrier {
    pub fn new(ffi_parameter_types: &[TokenStream], return_type: &TokenStream) -> Self {
        Self {
            call: quote! {
                unsafe extern "C" fn(*mut ::core::ffi::c_void #(, #ffi_parameter_types)*) #return_type
            },
        }
    }

    pub fn call(&self) -> &TokenStream {
        &self.call
    }

    pub fn required(&self) -> TokenStream {
        let call = &self.call;
        quote! { ::boltffi::__private::FfiClosure<#call> }
    }

    pub fn nullable(&self) -> TokenStream {
        let call = &self.call;
        quote! {
            ::boltffi::__private::FfiClosure<Option<#call>, Option<::boltffi::__private::FfiRelease>>
        }
    }
}

pub struct RustClosure<'source> {
    source: &'source rust_api::Closure,
    form: ClosureForm,
    signature: Signature,
}

impl<'source> RustClosure<'source> {
    pub fn new(
        source: &'source rust_api::Closure,
        form: ClosureForm,
        presence: HandlePresence,
    ) -> Result<Self, Error> {
        let matches_binding = source.function() == form
            && matches!(
                (presence, source.form()),
                (
                    HandlePresence::Required,
                    rust_api::ClosureSourceForm::ImplTrait
                        | rust_api::ClosureSourceForm::BoxedDyn
                        | rust_api::ClosureSourceForm::FunctionPointer
                ) | (
                    HandlePresence::Nullable,
                    rust_api::ClosureSourceForm::NullableBoxedDyn
                )
            );
        if !matches_binding {
            return Err(Error::SourceSyntaxMismatch(
                "source closure form does not match binding closure",
            ));
        }
        Ok(Self {
            source,
            form,
            signature: Signature::from_source(source.signature())?,
        })
    }

    pub fn native_exports(
        &self,
        invoke: &ExportedCallable<Native>,
        call: &Ident,
        release: &Ident,
    ) -> Result<(TokenStream, NativeCarrier), Error> {
        let invoke = Invoke::new(invoke, self.source.signature(), &self.signature)?;
        let returned = invoke.return_tokens()?;
        let Parameters {
            items,
            ffi_parameters,
            ffi_types,
            received,
            checked,
            arguments,
            ..
        } = invoke.parameters(&returned.failure())?;
        let return_type = returned.return_type();
        let body = returned.body(quote! { __boltffi_closure(#(#arguments),*) });
        let context_type = self.context_type();
        let closure = self.context_binding(quote! { __boltffi_context as *mut #context_type });
        let carrier = NativeCarrier::new(&ffi_types, &return_type);
        let exports = quote! {
            #(#items)*

            unsafe extern "C" fn #call(
                __boltffi_context: *mut ::core::ffi::c_void,
                #(#ffi_parameters),*
            ) #return_type {
                let mut __boltffi_closure = unsafe { #closure };
                #(#received)*
                #(#checked)*
                #body
            }

            unsafe extern "C" fn #release(__boltffi_context: *mut ::core::ffi::c_void) {
                if !__boltffi_context.is_null() {
                    unsafe {
                        drop(Box::from_raw(__boltffi_context as *mut #context_type));
                    }
                }
            }
        };
        Ok((exports, carrier))
    }

    pub fn wasm_exports(
        &self,
        invoke: &ExportedCallable<Wasm32>,
        call: &Ident,
        release: &Ident,
    ) -> Result<TokenStream, Error> {
        let invoke = Invoke::new(invoke, self.source.signature(), &self.signature)?;
        let returned = invoke.return_tokens()?;
        let Parameters {
            items,
            ffi_parameters,
            received,
            checked,
            arguments,
            ..
        } = invoke.parameters(&returned.failure())?;
        let return_type = returned.return_type();
        let body = returned.body(quote! { __boltffi_closure(#(#arguments),*) });
        let context_type = self.context_type();
        let closure =
            self.context_binding(quote! { __boltffi_context as usize as *mut #context_type });
        Ok(quote! {
            #(#items)*

            #[cfg(target_arch = "wasm32")]
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn #call(
                __boltffi_context: u32,
                #(#ffi_parameters),*
            ) #return_type {
                let mut __boltffi_closure = unsafe { #closure };
                #(#received)*
                #(#checked)*
                #body
            }

            #[cfg(target_arch = "wasm32")]
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn #release(__boltffi_context: u32) {
                if __boltffi_context != 0 {
                    unsafe {
                        drop(Box::from_raw(__boltffi_context as usize as *mut #context_type));
                    }
                }
            }
        })
    }

    pub fn context_value(&self, value: &Ident) -> TokenStream {
        let object = self.trait_object();
        let context = match self.source.form() {
            rust_api::ClosureSourceForm::ImplTrait
            | rust_api::ClosureSourceForm::FunctionPointer => {
                quote! { Box::new(#value) as #object }
            }
            rust_api::ClosureSourceForm::BoxedDyn
            | rust_api::ClosureSourceForm::NullableBoxedDyn => quote! { #value as #object },
        };
        match self.form {
            ClosureForm::FnOnce => quote! { Some(#context) },
            ClosureForm::Fn | ClosureForm::FnMut | ClosureForm::FunctionPointer => context,
        }
    }

    pub fn when_present(
        &self,
        value: &Ident,
        present: TokenStream,
        absent: TokenStream,
    ) -> TokenStream {
        match self.source.form() {
            rust_api::ClosureSourceForm::NullableBoxedDyn => quote! {
                match #value {
                    Some(#value) => #present,
                    None => #absent,
                }
            },
            rust_api::ClosureSourceForm::ImplTrait
            | rust_api::ClosureSourceForm::BoxedDyn
            | rust_api::ClosureSourceForm::FunctionPointer => present,
        }
    }

    fn context_type(&self) -> TokenStream {
        let object = self.trait_object();
        match self.form {
            ClosureForm::FnOnce => quote! { Option<#object> },
            ClosureForm::Fn | ClosureForm::FnMut | ClosureForm::FunctionPointer => object,
        }
    }

    fn context_binding(&self, context: TokenStream) -> TokenStream {
        match self.form {
            ClosureForm::Fn | ClosureForm::FunctionPointer => quote! { &*(#context) },
            ClosureForm::FnMut => quote! { &mut *(#context) },
            ClosureForm::FnOnce => quote! {
                (&mut *(#context)).take().expect("closure already invoked")
            },
        }
    }

    fn trait_object(&self) -> TokenStream {
        let function = match self.form {
            ClosureForm::Fn | ClosureForm::FunctionPointer => format_ident!("Fn"),
            ClosureForm::FnMut => format_ident!("FnMut"),
            ClosureForm::FnOnce => format_ident!("FnOnce"),
        };
        let parameters = &self.signature.parameters;
        let return_type = self.signature.return_tokens();
        quote! { Box<dyn #function(#(#parameters),*) #return_type + 'static> }
    }
}

impl<'lowered, S: boltffi_binding::SurfaceLower> Invoke<'lowered, S> {
    pub fn new(
        callable: &'lowered ExportedCallable<S>,
        source: &'lowered FnSig,
        signature: &'lowered Signature,
    ) -> Result<Self, Error> {
        if callable.params().len() != source.parameters.len() {
            return Err(Error::SourceSyntaxMismatch(
                "source closure parameter count does not match binding invoke parameter count",
            ));
        }
        Ok(Self {
            callable,
            source,
            signature,
        })
    }
}

impl<'lowered, S: ExportSurface> Invoke<'lowered, S> {
    pub fn parameters(&self, failure: &TokenStream) -> Result<Parameters, Error> {
        self.callable
            .params()
            .iter()
            .zip(&self.source.parameters)
            .zip(&self.signature.parameters)
            .enumerate()
            .map(|(index, ((param, source), rust_type))| {
                let argument = names::indexed("arg", index);
                let parameter = match param.payload() {
                    IncomingParam::Value(plan) => Self::value(plan, argument, rust_type, failure)?,
                    IncomingParam::Closure(closure) => {
                        S::closure_param(wrapper::param::closure::Input::new(
                            closure,
                            rust_api::Closure::new(source, closure.presence())?,
                            argument,
                            failure.clone(),
                        ))?
                    }
                };
                match parameter.writebacks.is_empty() {
                    true => Ok(parameter),
                    false => Err(Error::UnsupportedExpansion(
                        "mutable rust closure invoke direct parameter",
                    )),
                }
            })
            .collect()
    }

    fn value(
        plan: &ParamPlan<S, IntoRust>,
        argument: Ident,
        rust_type: &Type,
        failure: &TokenStream,
    ) -> Result<Parameters, Error> {
        let receive = match plan {
            ParamPlan::Direct { receive, .. } => *receive,
            ParamPlan::Encoded { codec, receive, .. } => {
                wrapper::encoded::require_runtime_wire(codec.root())?;
                *receive
            }
            ParamPlan::Custom { representation, .. } => {
                return Self::value(representation, argument, rust_type, failure);
            }
            ParamPlan::Handle { .. }
            | ParamPlan::ScalarOption { .. }
            | ParamPlan::DirectVec { .. } => {
                return Err(Error::UnsupportedExpansion(
                    "rust closure invoke parameter shape",
                ));
            }
        };
        Ok(Parameters::projected(
            argument,
            &TypeCrossing::new(rust_type.clone()),
            receive,
            Retention::Borrowed,
            failure,
        ))
    }

    pub fn return_tokens(&self) -> Result<InvokeReturn, Error> {
        if matches!(self.callable.returns().plan(), ReturnPlan::Void)
            != matches!(self.source.returns, ReturnDef::Void)
        {
            return Err(Error::SourceSyntaxMismatch(
                "source closure invoke return does not match binding return plan",
            ));
        }
        ReturnCrossing::of_value(
            self.callable.returns(),
            self.callable.error(),
            rust_api::Return::new(&self.source.returns),
        )
        .map(|returned| InvokeReturn { returned })
    }
}

pub struct InvokeReturn {
    returned: Option<ReturnCrossing>,
}

impl InvokeReturn {
    pub fn return_type(&self) -> TokenStream {
        match &self.returned {
            Some(returned) => {
                let slot = returned.slot();
                quote! { -> #slot }
            }
            None => TokenStream::new(),
        }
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
