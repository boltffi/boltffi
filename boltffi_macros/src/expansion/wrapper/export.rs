use boltffi_ast::FunctionDef;
use boltffi_binding::{
    Crossing, FunctionDecl, HandlePresence, HandleTarget, InitializerDecl, MethodDecl,
    NativeSymbol, Receive, Signature, SourcePosition,
};
use proc_macro2::{Span, TokenStream};
use quote::quote;
use syn::{Ident, Type, parse_quote};

use crate::expansion::{
    contract::{DeclarationPair, Expansion},
    error::Error,
    rust_api,
    wrapper::{
        names,
        param::{Parameters, Retention},
        projection::TypeCrossing,
        returns::ReturnCrossing,
        target::Target,
    },
};

pub struct Export<'expansion, 'lowered, S: Target> {
    symbol: &'lowered NativeSymbol,
    callable: &'lowered Signature<S>,
    source: rust_api::Callable<'lowered>,
    callee: Callee,
    visibility: TokenStream,
    expansion: &'expansion Expansion<'lowered, S>,
}

pub enum Callee {
    Constant {
        path: TokenStream,
        name: Ident,
    },
    Function {
        path: TokenStream,
        name: Ident,
    },
    Method {
        owner: Box<Type>,
        receiver: ReceiverCrossing,
        name: Ident,
    },
}

#[derive(Clone, Copy)]
pub enum ReceiverCrossing {
    AsWritten,
    Copied,
}

impl<'expansion, 'lowered, S: Target> Export<'expansion, 'lowered, S> {
    pub fn new(
        symbol: &'lowered NativeSymbol,
        callable: &'lowered Signature<S>,
        source: rust_api::Callable<'lowered>,
        callee: Callee,
        visibility: TokenStream,
        expansion: &'expansion Expansion<'lowered, S>,
    ) -> Self {
        Self {
            symbol,
            callable,
            source,
            callee,
            visibility,
            expansion,
        }
    }

    pub fn function(
        pair: DeclarationPair<'lowered, FunctionDef, FunctionDecl<S>>,
        expansion: &'expansion Expansion<'lowered, S>,
    ) -> Result<TokenStream, Error> {
        let (source, function) = (pair.source(), pair.binding());
        let name = names::source(
            &source.name,
            "source function name is not a Rust identifier",
        )?;
        Self::new(
            function.symbol(),
            function.callable(),
            rust_api::Callable::function(source),
            Callee::Function {
                path: quote! { self::#name },
                name,
            },
            rust_api::visibility(&source.source.visibility)?,
            expansion,
        )
        .render()
    }

    pub fn associated(
        owner: rust_api::CallableOwner<'lowered>,
        rust_type: Type,
        initializers: &'lowered [InitializerDecl<S>],
        methods: &'lowered [MethodDecl<S, NativeSymbol>],
        expansion: &'expansion Expansion<'lowered, S>,
    ) -> Result<TokenStream, Error> {
        let declarations = rust_api::MethodDeclarations::of(owner);
        let receiver = match owner {
            rust_api::CallableOwner::Class(_) => ReceiverCrossing::AsWritten,
            rust_api::CallableOwner::Record(_) | rust_api::CallableOwner::Enum(_) => {
                ReceiverCrossing::Copied
            }
        };
        let initializers = initializers.iter().map(|initializer| {
            declarations
                .resolve(initializer.name())
                .map(|source| (initializer.symbol(), initializer.callable(), source))
        });
        let methods = methods.iter().map(|method| {
            declarations
                .resolve(method.name())
                .map(|source| (method.target(), method.callable(), source))
        });
        initializers
            .chain(methods)
            .map(|associated| {
                let (symbol, callable, source) = associated?;
                let name =
                    names::source(&source.name, "source method name is not a Rust identifier")?;
                let callee = match callable.receiver() {
                    Some(_) => Callee::Method {
                        owner: Box::new(rust_type.clone()),
                        receiver,
                        name,
                    },
                    None => Callee::Function {
                        path: quote! { #rust_type::#name },
                        name,
                    },
                };
                Self::new(
                    symbol,
                    callable,
                    rust_api::Callable::method(source, owner),
                    callee,
                    rust_api::visibility(&source.source.visibility)?,
                    expansion,
                )
                .render()
                .map_err(|error| error.in_member(source.name.spelling()))
            })
            .collect()
    }

    pub fn render(self) -> Result<TokenStream, Error> {
        let returned = ReturnCrossing::new(
            self.callable.returns(),
            self.callable.error(),
            self.source.returns(),
            self.callee.name(),
            self.expansion,
        )
        .map_err(|error| error.at(SourcePosition::Return))?;
        match self.callable.is_async() {
            false => self.synchronous(returned),
            true => self.asynchronous(returned),
        }
    }

    fn synchronous(self, returned: Option<ReturnCrossing>) -> Result<TokenStream, Error> {
        let rejection = match &returned {
            Some(returned) => {
                let rejected = returned.rejected();
                quote! { return #rejected; }
            }
            None => quote! { return ::boltffi::__private::FfiStatus::INVALID_ARG; },
        };
        let Parameters {
            items,
            ffi_parameters,
            received,
            checked,
            writebacks,
            arguments,
            ..
        } = self.parameters(Retention::Borrowed, &rejection)?;
        let invocation = self.callee.invocation(&arguments)?;
        let (return_type, call_and_hand_back) = match (&returned, ffi_parameters.is_empty()) {
            (Some(returned), _) => {
                let slot = returned.slot();
                let bound = returned.bind(&invocation);
                let sent = returned.sent();
                (
                    quote! { -> #slot },
                    quote! {
                        #bound
                        #(#writebacks)*
                        #sent
                    },
                )
            }
            (None, false) => (
                quote! { -> ::boltffi::__private::FfiStatus },
                quote! {
                    #invocation;
                    #(#writebacks)*
                    ::boltffi::__private::FfiStatus::OK
                },
            ),
            (None, true) => (TokenStream::new(), quote! { #invocation; }),
        };
        let items = items
            .iter()
            .chain(returned.iter().flat_map(ReturnCrossing::items));
        let export_ident = names::symbol(self.symbol);
        let visibility = self.visibility;
        let safety = (!ffi_parameters.is_empty()).then(|| quote! { unsafe });
        let scope = S::call_scope();

        Ok(quote! {
            #(#items)*
            #[unsafe(no_mangle)]
            #visibility #safety extern "C" fn #export_ident(#(#ffi_parameters),*) #return_type {
                #scope
                #(#received)*
                #(#checked)*
                #call_and_hand_back
            }
        })
    }

    fn asynchronous(self, returned: Option<ReturnCrossing>) -> Result<TokenStream, Error> {
        let exports = S::future_exports(self.callable.execution())?;
        self.callable
            .params()
            .iter()
            .try_for_each(|param| match param.crossing() {
                Crossing::Closure(_) => Err(Error::UnsupportedExpansion("async closure parameter")),
                crossing => Self::require_capturable(crossing, param.receive()),
            })?;
        let rust_return_type = self
            .source
            .returns()
            .written_type()
            .map_err(|error| error.at(SourcePosition::Return))?
            .unwrap_or_else(|| parse_quote! { () });
        let rejection = quote! {
            return ::boltffi::__private::rustfuture::rust_future_invalid_arg::<#rust_return_type>();
        };
        let Parameters {
            items,
            ffi_parameters,
            received,
            checked,
            writebacks,
            arguments,
            ..
        } = self.parameters(Retention::Retained, &rejection)?;
        if !writebacks.is_empty() {
            return Err(Error::UnsupportedExpansion("async receiver writeback"));
        }
        let invocation = self.callee.invocation(&arguments)?;
        let (completed, return_type, value, rejected) = match &returned {
            Some(returned) => {
                let value = returned.value();
                let slot = returned.slot();
                (
                    quote! { #value },
                    quote! { -> #slot },
                    returned.sent(),
                    returned.rejected(),
                )
            }
            None => (
                quote! { _ },
                TokenStream::new(),
                TokenStream::new(),
                TokenStream::new(),
            ),
        };
        let returned_items = returned.iter().flat_map(ReturnCrossing::items);
        let start = names::symbol(self.symbol);
        let poll = S::poll(&exports.poll, &self.visibility, &rust_return_type);
        let (complete, panic_message, cancel, free) = (
            &exports.complete,
            &exports.panic_message,
            &exports.cancel,
            &exports.free,
        );
        let safety = (!ffi_parameters.is_empty()).then(|| quote! { unsafe });
        let visibility = self.visibility;
        let future = quote! { ::boltffi::__private::rustfuture };

        Ok(quote! {
            #(#items)*
            #[unsafe(no_mangle)]
            #visibility #safety extern "C" fn #start(#(#ffi_parameters),*) -> ::boltffi::__private::RustFutureHandle {
                #(#received)*
                #(#checked)*
                #future::rust_future_new(async move {
                    #invocation.await
                })
            }

            #poll

            #(#returned_items)*

            #[unsafe(no_mangle)]
            #visibility unsafe extern "C" fn #complete(
                handle: ::boltffi::__private::RustFutureHandle,
                out_status: *mut ::boltffi::__private::FfiStatus,
            ) #return_type {
                match unsafe { #future::rust_future_complete::<#rust_return_type>(handle) } {
                    Ok(#completed) => {
                        if !out_status.is_null() {
                            unsafe {
                                *out_status = ::boltffi::__private::FfiStatus::OK;
                            }
                        }
                        #value
                    }
                    Err(status) => {
                        if !out_status.is_null() {
                            unsafe {
                                *out_status = status;
                            }
                        }
                        #rejected
                    }
                }
            }

            #[unsafe(no_mangle)]
            #visibility unsafe extern "C" fn #panic_message(
                handle: ::boltffi::__private::RustFutureHandle,
            ) -> ::boltffi::__private::FfiBuf {
                match unsafe { #future::rust_future_panic_message::<#rust_return_type>(handle) } {
                    Some(message) => ::boltffi::__private::FfiBuf::wire_encode(&message),
                    None => ::boltffi::__private::FfiBuf::empty(),
                }
            }

            #[unsafe(no_mangle)]
            #visibility unsafe extern "C" fn #cancel(handle: ::boltffi::__private::RustFutureHandle) {
                unsafe { #future::rust_future_cancel::<#rust_return_type>(handle) }
            }

            #[unsafe(no_mangle)]
            #visibility unsafe extern "C" fn #free(handle: ::boltffi::__private::RustFutureHandle) {
                unsafe { #future::rust_future_free::<#rust_return_type>(handle) }
            }
        })
    }

    fn parameters(
        &self,
        retention: Retention,
        rejection: &TokenStream,
    ) -> Result<Parameters, Error> {
        let receiver = self
            .callee
            .receiver(self.callable.receiver(), retention, rejection);
        let params = self
            .callable
            .params()
            .iter()
            .zip(self.source.parameters())
            .enumerate()
            .map(|(position, (param, source))| {
                Parameters::incoming(param, source, rejection, retention)
                    .map_err(|error| error.at(SourcePosition::Parameter(position)))
            });
        receiver.into_iter().map(Ok).chain(params).collect()
    }

    fn require_capturable(crossing: &Crossing<S>, receive: Receive) -> Result<(), Error> {
        match crossing {
            Crossing::Direct(_) | Crossing::Encoded(_) => match receive {
                Receive::ByValue | Receive::ByRef => Ok(()),
                Receive::ByMutRef => Err(Error::UnsupportedExpansion("async reference parameter")),
            },
            Crossing::Handle {
                target, presence, ..
            } => match (target, receive, presence) {
                (HandleTarget::Stream(_), _, _) => {
                    Err(Error::UnsupportedExpansion("async handle parameter"))
                }
                (HandleTarget::Class(_) | HandleTarget::Callback(_), Receive::ByValue, _)
                | (HandleTarget::Class(_), Receive::ByRef, HandlePresence::Required) => Ok(()),
                (
                    HandleTarget::Class(_) | HandleTarget::Callback(_),
                    Receive::ByRef | Receive::ByMutRef,
                    _,
                ) => Err(Error::UnsupportedExpansion("async reference parameter")),
            },
            Crossing::Custom { representation, .. } => {
                Self::require_capturable(representation, receive)
            }
            Crossing::ScalarOption { .. } | Crossing::DirectVec { .. } => Ok(()),
            Crossing::Closure(_) => Err(Error::UnsupportedExpansion("async closure parameter")),
        }
    }
}

impl Callee {
    pub fn name(&self) -> &Ident {
        match self {
            Self::Constant { name, .. }
            | Self::Function { name, .. }
            | Self::Method { name, .. } => name,
        }
    }

    fn receiver(
        &self,
        receive: Option<Receive>,
        retention: Retention,
        rejection: &TokenStream,
    ) -> Option<Parameters> {
        match (self, receive) {
            (
                Self::Method {
                    owner, receiver, ..
                },
                Some(receive),
            ) => Some(receiver.projected(owner, receive, retention, rejection)),
            _ => None,
        }
    }

    fn invocation(&self, arguments: &[TokenStream]) -> Result<TokenStream, Error> {
        match self {
            Self::Constant { path, .. } => Ok(quote! { #path }),
            Self::Function { path, .. } => Ok(quote! { #path(#(#arguments),*) }),
            Self::Method { name, .. } => {
                let [receiver, arguments @ ..] = arguments else {
                    return Err(Error::message("method binding has no receiver"));
                };
                Ok(quote! { #receiver.#name(#(#arguments),*) })
            }
        }
    }
}

impl ReceiverCrossing {
    fn projected(
        self,
        owner: &Type,
        receive: Receive,
        retention: Retention,
        rejection: &TokenStream,
    ) -> Parameters {
        let (receive, retention) = match (self, receive) {
            (Self::Copied, Receive::ByValue | Receive::ByRef) => (Receive::ByValue, retention),
            (Self::Copied, Receive::ByMutRef) => (Receive::ByMutRef, Retention::Borrowed),
            (Self::AsWritten, receive) => (receive, retention),
        };
        Parameters::projected(
            names::local("receiver", Span::call_site()),
            &TypeCrossing::new(owner.clone()),
            receive,
            retention,
            rejection,
        )
    }
}
