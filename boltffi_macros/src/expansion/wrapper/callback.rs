use super::encoded::callback_error::callback_error_value;

use boltffi_ast::{
    AttributeInput, ExecutionKind, MethodDef, ParameterDef, ParameterPassing, Receiver, ReturnDef,
    TraitDef, TypeExpr,
};
use boltffi_binding::{
    CallbackDecl, CallbackLocalFunction, CallbackLocalMethodDecl, CallbackLocalProtocol,
    CanonicalName, ClosureParameter, ClosureReturn, CodecNode, Direction, ErrorDecl, ExecutionDecl,
    ExportedCallable, HandlePresence, HandleTarget, ImportSymbol, ImportedCallable,
    ImportedMethodDecl, IntoRust, Native, OutOfRust, OutgoingParam, ParamDecl, ParamDirection,
    ParamPlan, Primitive, Receive, ReturnPlan, SourcePosition, SurfaceLower, VTableSlot, Wasm32,
    native, wasm32,
};
use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote};
use syn::{Ident, LitStr, Type};

use crate::expansion::{
    contract::{DeclarationPair, Expansion},
    error::Error,
    rust_api,
    wrapper::{
        self,
        closure::RustClosure,
        export::ExportSurface,
        names,
        param::{Parameters, Retention},
    },
};

use super::projection::{Lent, Slot, TypeCrossing};
use super::returns::encoded::ReturnedBuffer;

const FAILED_CONTINUING: &str = "boltffi: an infallible async callback completed with a failure status; the trait method has no Result to report it through, so this is a host language binding bug, not a normal error -- continuing as if it completed successfully";

const FAILED_KEEPING_VALUE: &str = "boltffi: an infallible async callback completed with a failure status; the trait method has no Result to report it through, so this is a host language binding bug, not a normal error -- continuing with the completion value anyway";

const FAILED_UNDECODABLE: &str = "boltffi: an infallible async callback completed with a failure status; the trait method has no Result to report it through and its payload requires wire-decoding, which has no defined shape on failure -- this is a host language binding bug, not a normal error";

const FAILED_WITHOUT_HANDLE: &str = "an infallible async callback returning a required handle completed with a failure status; there is no valid handle to continue with";

const FAILED_FALLIBLE: &str = "boltffi: a fallible async callback completed with a failure status; its declared error crosses as a failed outcome, so this is a host language binding bug, not a normal error";

pub struct Trait<'expansion, 'lowered, S: SurfaceLower> {
    pair: DeclarationPair<'lowered, TraitDef, CallbackDecl<S>>,
    expansion: &'expansion Expansion<'lowered, S>,
    trait_object_impls: bool,
}

impl<'expansion, 'lowered, S: SurfaceLower> Trait<'expansion, 'lowered, S> {
    pub fn new(
        pair: DeclarationPair<'lowered, TraitDef, CallbackDecl<S>>,
        expansion: &'expansion Expansion<'lowered, S>,
    ) -> Self {
        Self {
            pair,
            expansion,
            trait_object_impls: true,
        }
    }

    pub fn with_trait_object_impls(mut self, trait_object_impls: bool) -> Self {
        self.trait_object_impls = trait_object_impls;
        self
    }

    fn handle_conversions(
        cfg: &TokenStream,
        target: &TokenStream,
        from_handle: impl Fn(TokenStream) -> TokenStream,
    ) -> TokenStream {
        let arc = from_handle(quote! { ::std::sync::Arc::new });
        let boxed = from_handle(quote! { Box::new });
        quote! {
            #cfg
            impl ::boltffi::__private::ArcFromCallbackHandle for #target {
                unsafe fn arc_from_callback_handle(
                    handle: ::boltffi::__private::CallbackHandle,
                ) -> ::std::sync::Arc<Self> {
                    debug_assert!(!handle.is_null());
                    #arc
                }
            }

            #cfg
            impl ::boltffi::__private::BoxFromCallbackHandle for #target {
                unsafe fn box_from_callback_handle(
                    handle: ::boltffi::__private::CallbackHandle,
                ) -> Box<Self> {
                    debug_assert!(!handle.is_null());
                    #boxed
                }
            }
        }
    }

    fn trait_object(
        cfg: &TokenStream,
        trait_path: &Ident,
        foreign: &Ident,
        from_handle: impl Fn(TokenStream) -> TokenStream,
    ) -> TokenStream {
        let conversions = Self::handle_conversions(cfg, &quote! { dyn #trait_path }, from_handle);
        quote! {
            #conversions

            #cfg
            impl ::boltffi::__private::CallbackForeignType for dyn #trait_path {
                type Foreign = #foreign;
            }
        }
    }

    fn async_trait_attribute(source: &TraitDef) -> Result<TokenStream, Error> {
        let attribute = source.user_attrs.iter().find(|attribute| {
            attribute
                .path
                .last()
                .is_some_and(|segment| segment.name.as_str() == "async_trait")
        });
        match attribute.map(|attribute| &attribute.input) {
            None => Ok(TokenStream::new()),
            Some(AttributeInput::Empty) => Ok(quote! { #[::async_trait::async_trait] }),
            Some(AttributeInput::Tokens(tokens)) => {
                let tokens = tokens
                    .parse::<TokenStream>()
                    .map_err(|_| Error::SourceSyntaxMismatch("async_trait attribute input"))?;
                Ok(quote! { #[::async_trait::async_trait(#tokens)] })
            }
            Some(AttributeInput::Value(_) | AttributeInput::List(_)) => {
                Err(Error::UnsupportedExpansion("async_trait attribute input"))
            }
        }
    }
}

impl<'expansion, 'lowered, S: CallbackMethodSurface> Trait<'expansion, 'lowered, S> {
    fn method_shapes<TargetName>(
        &self,
        methods: &CallbackMethods<'lowered, S, TargetName>,
    ) -> Result<Vec<MethodShape<'expansion, 'lowered, S>>, Error> {
        methods
            .iter()
            .map(|method| {
                MethodShape::new(
                    method.source,
                    method.binding.callable(),
                    method.local.map(CallbackLocalMethodDecl::callable),
                    self.expansion,
                )
            })
            .collect()
    }
}

impl<'expansion, 'lowered> Trait<'expansion, 'lowered, Native> {
    pub fn render(self) -> Result<TokenStream, Error> {
        let source = self.pair.source();
        let binding = self.pair.binding();
        let local_protocol = binding.local_protocol();
        let names = CallbackNames::new(source, local_protocol)?;
        let protocol = binding.protocol();
        let vtable = protocol.vtable();
        let methods = CallbackMethods::new(
            source.methods.as_slice(),
            vtable.methods(),
            local_protocol.map(CallbackLocalProtocol::methods),
        )?;
        let local_names = names.local();
        let supports_trait_object = methods.supports_trait_object();
        let method_shapes = self.method_shapes(&methods)?;
        let method_fields = methods
            .iter()
            .zip(method_shapes.iter())
            .map(|(method, shape)| shape.native_vtable_field(method.binding.target()))
            .collect::<Result<Vec<_>, _>>()?;
        let parameter_items = method_shapes
            .iter()
            .flat_map(|shape| &shape.foreign.items)
            .collect::<Vec<_>>();
        let foreign_methods = methods
            .iter()
            .zip(method_shapes.iter())
            .map(|(method, shape)| shape.native_foreign_method(method.binding.target()))
            .collect::<Result<Vec<_>, _>>()?;
        let local_methods = methods
            .iter()
            .zip(method_shapes.iter())
            .filter_map(|(method, shape)| match (method.local, local_names) {
                (Some(local), Some(local_names)) => Some(shape.native_local_method(
                    method.binding.target(),
                    local.target(),
                    local_names,
                )),
                (Some(_), None) => Some(Err(Error::SourceSyntaxMismatch(
                    "callback local method exists without local protocol names",
                ))),
                (None, _) => None,
            })
            .collect::<Result<Vec<_>, _>>()?;
        let local_method_fields = local_methods
            .iter()
            .map(|method| method.vtable_field.clone())
            .collect::<Vec<_>>();
        let local_method_functions = local_methods
            .iter()
            .map(|method| method.function.clone())
            .collect::<Vec<_>>();
        let trait_ident = &names.trait_ident;
        let trait_path = trait_ident;
        let trait_marker = crate::capture::trait_marker(trait_ident);
        let foreign_ident = &names.foreign_ident;
        let async_trait = Self::async_trait_attribute(source)?;
        let vtable_ident = &names.vtable_ident;
        let foreign_vtable_static = &names.foreign_vtable_static;
        let register_ident = names::spelled(protocol.register().name().as_str())?;
        let create_ident = names::spelled(protocol.create_handle().name().as_str())?;
        let free_slot = names::spelled(vtable.free_slot().as_str())?;
        let clone_slot = names::spelled(vtable.clone_slot().as_str())?;
        let dart_shim_methods = methods
            .iter()
            .zip(method_shapes.iter())
            .filter(|(_, shape)| {
                !matches!(shape.callable.execution(), ExecutionDecl::Asynchronous(_))
            })
            .map(|(method, shape)| shape.dart_shim_method(method.binding.target()))
            .collect::<Result<Vec<_>, _>>()?;
        let dart_shim_tokens = super::dart_shim::render(
            protocol.register().name().as_str(),
            &names.trait_ident,
            dart_shim_methods,
        );
        let cfg = quote! { #[cfg(any(not(target_arch = "wasm32"), target_os = "wasi"))] };
        let local_protocol_tokens = local_names
            .map(|local_names| {
                let local_vtable_static = &local_names.vtable_static;
                let local_state_ident = &local_names.state_ident;
                let local_free_ident = &local_names.free_ident;
                let local_clone_ident = &local_names.clone_ident;
                let local_handle_ident = &local_names.handle_ident;
                quote! {
                    #cfg
                    type #local_state_ident = ::std::sync::Arc<dyn #trait_path>;

                    #cfg
                    #[allow(non_snake_case)]
                    extern "C" fn #local_free_ident(handle: u64) {
                        if handle == 0 {
                            return;
                        }
                        unsafe {
                            drop(Box::from_raw(handle as *mut #local_state_ident));
                        }
                    }

                    #cfg
                    #[allow(non_snake_case)]
                    extern "C" fn #local_clone_ident(handle: u64) -> u64 {
                        if handle == 0 {
                            return 0;
                        }
                        let callback = unsafe { &*(handle as *const #local_state_ident) };
                        Box::into_raw(Box::new(::std::sync::Arc::clone(callback))) as u64
                    }

                    #(#local_method_functions)*

                    #cfg
                    static #local_vtable_static: #vtable_ident = #vtable_ident {
                        #free_slot: #local_free_ident,
                        #clone_slot: #local_clone_ident,
                        #(#local_method_fields),*
                    };

                    #cfg
                    impl ::boltffi::__private::CallbackLocalHandle for dyn #trait_path {
                        fn local_callback_handle(
                            callback: ::std::sync::Arc<Self>,
                        ) -> ::boltffi::__private::CallbackHandle {
                            #local_handle_ident(callback)
                        }
                    }

                    #cfg
                    #[allow(non_snake_case)]
                    pub fn #local_handle_ident(
                        callback: ::std::sync::Arc<dyn #trait_path>,
                    ) -> ::boltffi::__private::CallbackHandle {
                        ::boltffi::__private::CallbackHandle::new(
                            Box::into_raw(Box::new(callback)) as u64,
                            &#local_vtable_static as *const #vtable_ident as *const ::core::ffi::c_void,
                        )
                    }
                }
            })
            .unwrap_or_default();
        let from_handle = |wrap: TokenStream| {
            quote! {
                #wrap(#foreign_ident {
                    vtable: handle.vtable() as *const #vtable_ident,
                    handle: handle.handle(),
                })
            }
        };
        let foreign_conversions =
            Self::handle_conversions(&cfg, &quote! { #foreign_ident }, from_handle);
        let trait_object_tokens = if supports_trait_object && self.trait_object_impls {
            Self::trait_object(&cfg, trait_path, foreign_ident, from_handle)
        } else {
            Default::default()
        };

        Ok(quote! {
            #cfg
            #[repr(C)]
            pub struct #vtable_ident {
                pub #free_slot: extern "C" fn(handle: u64),
                pub #clone_slot: extern "C" fn(handle: u64) -> u64,
                #(#method_fields),*
            }

            #cfg
            #[derive(Debug)]
            pub struct #foreign_ident {
                vtable: *const #vtable_ident,
                handle: u64,
            }

            #cfg
            unsafe impl Send for #foreign_ident {}

            #cfg
            unsafe impl Sync for #foreign_ident {}

            #cfg
            impl Drop for #foreign_ident {
                fn drop(&mut self) {
                    unsafe { ((*self.vtable).#free_slot)(self.handle) };
                }
            }

            #cfg
            impl Clone for #foreign_ident {
                fn clone(&self) -> Self {
                    let handle = unsafe { ((*self.vtable).#clone_slot)(self.handle) };
                    Self {
                        vtable: self.vtable,
                        handle,
                    }
                }
            }

            #cfg
            #async_trait
            impl #trait_path for #foreign_ident {
                #(#foreign_methods)*
            }

            #(#parameter_items)*

            #cfg
            static #foreign_vtable_static: ::std::sync::atomic::AtomicPtr<#vtable_ident> =
                ::std::sync::atomic::AtomicPtr::new(::core::ptr::null_mut());

            #cfg
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn #register_ident(vtable: *const #vtable_ident) {
                #foreign_vtable_static.store(vtable as *mut _, ::std::sync::atomic::Ordering::Release);
            }

            #cfg
            #[unsafe(no_mangle)]
            pub extern "C" fn #create_ident(handle: u64) -> ::boltffi::__private::CallbackHandle {
                let vtable = #foreign_vtable_static.load(::std::sync::atomic::Ordering::Acquire);
                if vtable.is_null() {
                    return ::boltffi::__private::CallbackHandle::NULL;
                }
                ::boltffi::__private::CallbackHandle::new(handle, vtable as *const ::core::ffi::c_void)
            }

            #foreign_conversions

            #trait_object_tokens

            #cfg
            impl ::boltffi::__private::CallbackMarker for #trait_marker {
                type Foreign = #foreign_ident;
            }

            #local_protocol_tokens

            #dart_shim_tokens
        })
    }
}

impl<'expansion, 'lowered> Trait<'expansion, 'lowered, Wasm32> {
    pub fn render(self) -> Result<TokenStream, Error> {
        let source = self.pair.source();
        let binding = self.pair.binding();
        let local_protocol = binding.local_protocol();
        let names = CallbackNames::new(source, local_protocol)?;
        let protocol = binding.protocol();
        let methods = CallbackMethods::new(
            source.methods.as_slice(),
            protocol.methods(),
            local_protocol.map(CallbackLocalProtocol::methods),
        )?;
        let local_names = names.local();
        let supports_trait_object = methods.supports_trait_object();
        let method_shapes = self.method_shapes(&methods)?;
        let imports = methods
            .iter()
            .zip(method_shapes.iter())
            .map(|(method, shape)| shape.wasm_import(method.binding.target()))
            .collect::<Result<Vec<_>, _>>()?;
        let parameter_items = method_shapes
            .iter()
            .flat_map(|shape| &shape.foreign.items)
            .collect::<Vec<_>>();
        let completions = method_shapes
            .iter()
            .filter_map(MethodShape::wasm_complete_export)
            .collect::<Result<Vec<_>, _>>()?;
        let foreign_methods = methods
            .iter()
            .zip(method_shapes.iter())
            .map(|(method, shape)| shape.wasm_foreign_method(method.binding.target()))
            .collect::<Result<Vec<_>, _>>()?;
        let local_proxy_methods = methods
            .iter()
            .zip(method_shapes.iter())
            .filter_map(|(method, shape)| match (method.local, local_names) {
                (Some(_), Some(local_names)) => Some(shape.wasm_local_proxy_method(local_names)),
                _ => None,
            })
            .collect::<Result<Vec<_>, _>>()?;
        let local_methods = methods
            .iter()
            .zip(method_shapes.iter())
            .filter_map(|(method, shape)| match (method.local, local_names) {
                (Some(local), Some(local_names)) => {
                    Some(shape.wasm_local_method(local.target(), local_names))
                }
                (Some(_), None) => Some(Err(Error::SourceSyntaxMismatch(
                    "callback local method exists without local protocol names",
                ))),
                (None, _) => None,
            })
            .collect::<Result<Vec<_>, _>>()?;
        let trait_ident = &names.trait_ident;
        let trait_path = trait_ident;
        let trait_marker = crate::capture::trait_marker(trait_ident);
        let foreign_ident = &names.foreign_ident;
        let create_ident = names::spelled(protocol.create_handle().name().as_str())?;
        let free_import = WasmImport::new(protocol.free())?;
        let foreign_free_ident = free_import.ident();
        let free_import = free_import.declaration(quote! {
            fn #foreign_free_ident(handle: u32);
        });
        let clone_import = WasmImport::new(protocol.clone_import())?;
        let clone_import_ident = clone_import.ident();
        let clone_import = clone_import.declaration(quote! {
            fn #clone_import_ident(handle: u32) -> u32;
        });
        let cfg = quote! { #[cfg(target_arch = "wasm32")] };
        let wasm_foreign_callback_handle_start = wasm32::FOREIGN_CALLBACK_HANDLE_START;
        let async_trait = Self::async_trait_attribute(source)?;
        let from_handle = |wrap: TokenStream, local: Option<&LocalCallbackNames>| {
            let local_handle = match local {
                Some(local) => {
                    let (clone, proxy) = (&local.clone_ident, &local.proxy_ident);
                    quote! {
                        let handle = #clone(handle);
                        return #wrap(#proxy { handle });
                    }
                }
                None => quote! {
                    panic!("local callback handle cannot be converted to foreign callback");
                },
            };
            quote! {
                let handle = handle.handle() as u32;
                if handle < #wasm_foreign_callback_handle_start {
                    #local_handle
                }
                #wrap(#foreign_ident { handle })
            }
        };
        let foreign_conversions =
            Self::handle_conversions(&cfg, &quote! { #foreign_ident }, |wrap| {
                from_handle(wrap, None)
            });
        let trait_object_tokens = if supports_trait_object && self.trait_object_impls {
            {
                Self::trait_object(&cfg, trait_path, foreign_ident, |wrap| {
                    from_handle(wrap, local_names)
                })
            }
        } else {
            Default::default()
        };
        let local_protocol_tokens = local_names
            .map(|local_names| {
                let local_proxy_ident = &local_names.proxy_ident;
                let local_state_ident = &local_names.state_ident;
                let local_registry_ident = &local_names.registry_ident;
                let local_next_ident = &local_names.next_ident;
                let local_lookup_ident = &local_names.lookup_ident;
                let local_free_ident = &local_names.free_ident;
                let local_clone_ident = &local_names.clone_ident;
                let local_handle_ident = &local_names.handle_ident;
                quote! {
                    #cfg
                    type #local_state_ident = ::std::sync::Arc<dyn #trait_path>;

                    #cfg
                    #[derive(Debug)]
                    pub struct #local_proxy_ident {
                        handle: u32,
                    }

                    #cfg
                    impl Drop for #local_proxy_ident {
                        fn drop(&mut self) {
                            #local_free_ident(self.handle);
                        }
                    }

                    #cfg
                    #async_trait
                    impl #trait_path for #local_proxy_ident {
                        #(#local_proxy_methods)*
                    }

                    #cfg
                    ::std::thread_local! {
                        static #local_registry_ident: ::std::cell::RefCell<::std::collections::BTreeMap<u32, #local_state_ident>> =
                            ::std::cell::RefCell::new(::std::collections::BTreeMap::new());
                        static #local_next_ident: ::std::cell::Cell<u32> = const { ::std::cell::Cell::new(1) };
                    }

                    #cfg
                    #[allow(non_snake_case)]
                    fn #local_lookup_ident(handle: u32) -> #local_state_ident {
                        #local_registry_ident.with(|registry| {
                            registry
                                .borrow()
                                .get(&handle)
                                .cloned()
                                .unwrap_or_else(|| panic!("callback handle {} not found", handle))
                        })
                    }

                    #cfg
                    #[unsafe(no_mangle)]
                    pub extern "C" fn #local_free_ident(handle: u32) {
                        if handle == 0 {
                            return;
                        }
                        #local_registry_ident.with(|registry| {
                            registry.borrow_mut().remove(&handle);
                        });
                    }

                    #cfg
                    #[unsafe(no_mangle)]
                    pub extern "C" fn #local_clone_ident(handle: u32) -> u32 {
                        if handle == 0 {
                            return 0;
                        }
                        let callback = #local_lookup_ident(handle);
                        #local_handle_ident(callback).handle() as u32
                    }

                    #(#local_methods)*

                    #cfg
                    impl ::boltffi::__private::CallbackLocalHandle for dyn #trait_path {
                        fn local_callback_handle(
                            callback: ::std::sync::Arc<Self>,
                        ) -> ::boltffi::__private::CallbackHandle {
                            #local_handle_ident(callback)
                        }
                    }

                    #cfg
                    #[allow(non_snake_case)]
                    pub fn #local_handle_ident(
                        callback: ::std::sync::Arc<dyn #trait_path>,
                    ) -> ::boltffi::__private::CallbackHandle {
                        let handle = #local_registry_ident.with(|registry| {
                            #local_next_ident.with(|next_handle| {
                                let mut registry = registry.borrow_mut();
                                let start = next_handle.get();
                                let handle = (start..#wasm_foreign_callback_handle_start)
                                    .chain(1..start)
                                    .find(|candidate| !registry.contains_key(candidate))
                                    .unwrap_or_else(|| panic!("local callback handle space exhausted"));
                                let next_value = handle
                                    .checked_add(1)
                                    .filter(|candidate| *candidate != 0 && *candidate < #wasm_foreign_callback_handle_start)
                                    .unwrap_or(1);
                                next_handle.set(next_value);
                                registry.insert(handle, callback);
                                handle
                            })
                        });

                        ::boltffi::__private::CallbackHandle::from_wasm_handle(handle)
                    }
                }
            })
            .unwrap_or_default();

        Ok(quote! {
            #cfg
            #[derive(Debug)]
            pub struct #foreign_ident {
                handle: u32,
            }

            #cfg
            unsafe impl Send for #foreign_ident {}

            #cfg
            unsafe impl Sync for #foreign_ident {}

            #free_import
            #clone_import
            #(#imports)*
            #(#completions)*

            #cfg
            impl Drop for #foreign_ident {
                fn drop(&mut self) {
                    unsafe { #foreign_free_ident(self.handle) };
                }
            }

            #cfg
            impl Clone for #foreign_ident {
                fn clone(&self) -> Self {
                    let handle = unsafe { #clone_import_ident(self.handle) };
                    Self { handle }
                }
            }

            #cfg
            #async_trait
            impl #trait_path for #foreign_ident {
                #(#foreign_methods)*
            }

            #(#parameter_items)*

            #cfg
            #[unsafe(no_mangle)]
            pub extern "C" fn #create_ident(handle: u32) -> u32 {
                if handle < #wasm_foreign_callback_handle_start {
                    0
                } else {
                    handle
                }
            }

            #foreign_conversions

            #trait_object_tokens

            #cfg
            impl ::boltffi::__private::CallbackMarker for #trait_marker {
                type Foreign = #foreign_ident;
            }

            #local_protocol_tokens
        })
    }
}

struct MethodPair<'lowered, S: SurfaceLower, TargetName> {
    source: &'lowered MethodDef,
    binding: &'lowered ImportedMethodDecl<S, TargetName>,
    local: Option<&'lowered CallbackLocalMethodDecl<S>>,
}

struct CallbackMethods<'lowered, S: SurfaceLower, TargetName> {
    methods: Vec<MethodPair<'lowered, S, TargetName>>,
}

impl<'lowered, S: SurfaceLower, TargetName> CallbackMethods<'lowered, S, TargetName> {
    fn new(
        source: &'lowered [MethodDef],
        binding: &'lowered [ImportedMethodDecl<S, TargetName>],
        local: Option<&'lowered [CallbackLocalMethodDecl<S>]>,
    ) -> Result<Self, Error> {
        if source.len() != binding.len() || local.is_some_and(|local| source.len() != local.len()) {
            return Err(Error::SourceSyntaxMismatch(
                "source callback method count does not match binding method count",
            ));
        }
        let methods = source
            .iter()
            .zip(binding)
            .enumerate()
            .map(|(index, (source, binding))| {
                let local = local.and_then(|local| local.get(index));
                let source_name = CanonicalName::from(&source.name);
                if &source_name != binding.name()
                    || local.is_some_and(|local| &source_name != local.name())
                {
                    return Err(Error::SourceSyntaxMismatch(
                        "callback method identity does not match binding method identity",
                    ));
                }
                Ok(MethodPair {
                    source,
                    binding,
                    local,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self { methods })
    }

    fn iter(&self) -> impl Iterator<Item = &MethodPair<'lowered, S, TargetName>> {
        self.methods.iter()
    }

    fn supports_trait_object(&self) -> bool {
        self.methods
            .iter()
            .map(|method| method.source)
            .all(Self::accepts_method)
    }

    fn accepts_method(method: &MethodDef) -> bool {
        method.execution == ExecutionKind::Sync
            && method.receiver == Receiver::Shared
            && method
                .parameters
                .iter()
                .all(|parameter| Self::accepts_type(&parameter.type_expr))
            && match &method.returns {
                ReturnDef::Void => true,
                ReturnDef::Value(type_expr) => Self::accepts_type(type_expr),
            }
    }

    fn accepts_type(type_expr: &TypeExpr) -> bool {
        match type_expr {
            TypeExpr::ImplTrait(_) | TypeExpr::SelfType | TypeExpr::Parameter(_) => false,
            TypeExpr::Boxed(inner)
            | TypeExpr::Arc(inner)
            | TypeExpr::Vec(inner)
            | TypeExpr::Slice(inner)
            | TypeExpr::Option(inner) => Self::accepts_type(inner),
            TypeExpr::Result { ok, err } => Self::accepts_type(ok) && Self::accepts_type(err),
            TypeExpr::Tuple(elements) => elements.iter().all(Self::accepts_type),
            TypeExpr::Map { key, value, .. } => {
                Self::accepts_type(key) && Self::accepts_type(value)
            }
            TypeExpr::Primitive(_)
            | TypeExpr::Unit
            | TypeExpr::String
            | TypeExpr::Str
            | TypeExpr::InternedString { .. }
            | TypeExpr::Builtin(_)
            | TypeExpr::Record { .. }
            | TypeExpr::Enum { .. }
            | TypeExpr::Class { .. }
            | TypeExpr::Custom { .. }
            | TypeExpr::Dyn(_)
            | TypeExpr::FnPtr(_) => true,
        }
    }
}

struct MethodShape<'expansion, 'lowered, S: CallbackMethodSurface> {
    source: &'lowered MethodDef,
    callable: &'lowered ImportedCallable<S>,
    foreign: Lent,
    local: Parameters,
    returned: MethodReturn<'expansion, 'lowered, S>,
}

impl<'expansion, 'lowered, S> MethodShape<'expansion, 'lowered, S>
where
    S: CallbackMethodSurface,
{
    fn new(
        source: &'lowered MethodDef,
        callable: &'lowered ImportedCallable<S>,
        local_callable: Option<&'lowered ExportedCallable<S>>,
        expansion: &'expansion Expansion<'lowered, S>,
    ) -> Result<Self, Error> {
        let asynchronous = matches!(callable.execution(), ExecutionDecl::Asynchronous(_));
        if asynchronous
            && callable
                .params()
                .iter()
                .any(|parameter| parameter.payload().class_handle().is_some())
        {
            return Err(Error::UnsupportedExpansion(
                "owned class parameters require a synchronous callback method",
            ));
        }
        let local_params = local_callable.map(ExportedCallable::params);
        if callable.params().len() != source.parameters.len()
            || local_params.is_some_and(|params| params.len() != source.parameters.len())
        {
            return Err(Error::SourceSyntaxMismatch(
                "source callback method parameter count does not match binding parameter count",
            ));
        }
        let (foreign, local) = callable
            .params()
            .iter()
            .zip(&source.parameters)
            .enumerate()
            .map(|(index, (binding, parameter))| {
                MethodParameter::new(
                    binding,
                    local_params.and_then(|params| params.get(index)),
                    parameter,
                )
                .tokens()
                .map_err(|error| {
                    error
                        .in_member(source.name.spelling())
                        .at(SourcePosition::Parameter(index))
                })
            })
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .unzip();
        let returned = MethodReturn::new(
            callable.returns().plan(),
            callable.error(),
            local_callable,
            rust_api::Return::new(&source.returns),
            expansion,
        )?;
        Ok(Self {
            source,
            callable,
            foreign,
            local,
            returned,
        })
    }

    fn dart_shim_method(
        &self,
        slot: &VTableSlot,
    ) -> Result<super::dart_shim::DartShimMethod, Error> {
        let foreign_return = &self.returned.foreign_return_type;
        let unanswered = match self.callable.error() {
            ErrorDecl::EncodedViaReturnSlot { .. } => {
                quote! { ::boltffi::__private::FfiFallible::rejected() }
            }
            ErrorDecl::None(_) => {
                quote! { ::core::panic!("boltffi: the Dart isolate did not answer a callback") }
            }
        };
        Ok(super::dart_shim::DartShimMethod {
            slot: names::spelled(slot.as_str())?,
            parameters: self
                .foreign
                .ffi_types
                .iter()
                .enumerate()
                .map(|(index, ty)| (format_ident!("p{index}"), ty.clone()))
                .collect(),
            returned: (!foreign_return.is_empty()).then(|| foreign_return.clone()),
            unanswered,
        })
    }

    fn native_vtable_field(&self, slot: &VTableSlot) -> Result<TokenStream, Error> {
        let slot = names::spelled(slot.as_str())?;
        let parameters = &self.foreign.ffi_types;
        let return_tokens = &self.returned;
        if matches!(self.callable.execution(), ExecutionDecl::Asynchronous(_)) {
            let completion = return_tokens.native_async_completion_type()?;
            return Ok(quote! {
                pub #slot: extern "C" fn(
                    handle: u64,
                    #(#parameters,)*
                    completion: #completion,
                    completion_data: *mut ::core::ffi::c_void
                )
            });
        }
        let return_type = return_tokens.foreign_return_type();
        Ok(quote! {
            pub #slot: extern "C" fn(handle: u64 #(, #parameters)*) #return_type
        })
    }

    fn native_foreign_method(&self, slot: &VTableSlot) -> Result<TokenStream, Error> {
        let method_ident = names::spelled(self.source.name.spelling())?;
        let receiver = self.receiver()?;
        let source_parameters = self.source_parameters()?;
        let return_signature = self.return_signature()?;
        let slot = names::spelled(slot.as_str())?;
        let return_tokens = &self.returned;
        let setup = &self.foreign.setup;
        let arguments = &self.foreign.arguments;
        if matches!(self.callable.execution(), ExecutionDecl::Asynchronous(_)) {
            let call = quote! {
                ((*self.vtable).#slot)(
                    self.handle,
                    #(#arguments,)*
                    __boltffi_completion,
                    __boltffi_completion_data
                )
            };
            let body = return_tokens.native_async_foreign_body(call)?;
            return Ok(quote! {
                async fn #method_ident(#receiver #(, #source_parameters)*) #return_signature {
                    #(#setup)*
                    #body
                }
            });
        }
        let call = quote! {
            ((*self.vtable).#slot)(self.handle #(, #arguments)*)
        };
        let body = return_tokens.foreign_body(call)?;
        Ok(quote! {
            fn #method_ident(#receiver #(, #source_parameters)*) #return_signature {
                #(#setup)*
                #body
            }
        })
    }

    fn native_local_method(
        &self,
        slot: &VTableSlot,
        function: &CallbackLocalFunction,
        names: &LocalCallbackNames,
    ) -> Result<LocalNativeMethod, Error> {
        let slot_ident = names::spelled(slot.as_str())?;
        let function_ident = names::function(function)?;
        let return_tokens = &self.returned;
        let ffi_parameters = &self.local.ffi_parameters;
        let setup = self.local.received.iter().chain(&self.local.checked);
        let arguments = &self.local.arguments;
        let return_type = return_tokens.local_return_type();
        let method_ident = names::spelled(self.source.name.spelling())?;
        let local_state_ident = &names.state_ident;
        let receiver_handle = Ident::new("handle", Span::mixed_site());
        let callback = Ident::new("callback", Span::mixed_site());
        let call = quote! { #callback.#method_ident(#(#arguments),*) };
        let local_return = return_tokens.local_body(function_ident.clone(), call)?;
        let local_return_items = local_return.items;
        let body = local_return.body;
        Ok(LocalNativeMethod {
            vtable_field: quote! { #slot_ident: #function_ident },
            function: quote! {
                #(#local_return_items)*
                #[cfg(any(not(target_arch = "wasm32"), target_os = "wasi"))]
                #[allow(non_snake_case)]
                extern "C" fn #function_ident(
                    #receiver_handle: u64
                    #(, #ffi_parameters)*
                ) #return_type {
                    let #callback = unsafe { &*(#receiver_handle as *const #local_state_ident) };
                    #(#setup)*
                    #body
                }
            },
        })
    }

    fn wasm_import(&self, import: &ImportSymbol) -> Result<TokenStream, Error> {
        let import = WasmImport::new(import)?;
        let import_parameters = self
            .foreign
            .ffi_types
            .iter()
            .enumerate()
            .map(|(index, parameter)| {
                let ident = names::indexed("arg", index);
                quote! { #ident: #parameter }
            })
            .collect::<Vec<_>>();
        if matches!(self.callable.execution(), ExecutionDecl::Asynchronous(_)) {
            let ident = import.ident();
            return Ok(import.declaration(quote! {
                fn #ident(handle: u32, request_id: u32 #(, #import_parameters)*);
            }));
        }
        let return_type = self.returned.foreign_return_type();
        let ident = import.ident();
        Ok(import.declaration(quote! {
            fn #ident(handle: u32 #(, #import_parameters)*) #return_type;
        }))
    }

    fn wasm_foreign_method(&self, import: &ImportSymbol) -> Result<TokenStream, Error> {
        let method_ident = names::spelled(self.source.name.spelling())?;
        let receiver = self.receiver()?;
        let source_parameters = self.source_parameters()?;
        let return_signature = self.return_signature()?;
        let import = names::spelled(import.name().as_str())?;
        let return_tokens = &self.returned;
        let setup = &self.foreign.setup;
        let arguments = &self.foreign.arguments;
        if matches!(self.callable.execution(), ExecutionDecl::Asynchronous(_)) {
            let call = quote! {
                {
                    #(#setup)*
                    #import(
                        self.handle,
                        __boltffi_request.as_u32()
                        #(, #arguments)*
                    )
                }
            };
            let body = return_tokens.wasm_async_foreign_body(call)?;
            return Ok(quote! {
                async fn #method_ident(#receiver #(, #source_parameters)*) #return_signature {
                    #body
                }
            });
        }
        let call = quote! { #import(self.handle #(, #arguments)*) };
        let body = return_tokens.foreign_body(call)?;
        Ok(quote! {
            fn #method_ident(#receiver #(, #source_parameters)*) #return_signature {
                #(#setup)*
                #body
            }
        })
    }

    fn wasm_local_proxy_method(&self, names: &LocalCallbackNames) -> Result<TokenStream, Error> {
        let method_ident = names::spelled(self.source.name.spelling())?;
        let receiver = self.receiver()?;
        let source_parameters = self.source_parameters()?;
        let arguments = self
            .source
            .parameters
            .iter()
            .map(|parameter| names::spelled(parameter.name.spelling()))
            .collect::<Result<Vec<_>, Error>>()?;
        let return_signature = self.return_signature()?;
        let local_lookup_ident = &names.lookup_ident;
        Ok(quote! {
            fn #method_ident(#receiver #(, #source_parameters)*) #return_signature {
                #local_lookup_ident(self.handle).#method_ident(#(#arguments),*)
            }
        })
    }

    fn wasm_local_method(
        &self,
        function: &CallbackLocalFunction,
        names: &LocalCallbackNames,
    ) -> Result<TokenStream, Error> {
        let function_ident = names::function(function)?;
        let return_tokens = &self.returned;
        let ffi_parameters = &self.local.ffi_parameters;
        let setup = self.local.received.iter().chain(&self.local.checked);
        let arguments = &self.local.arguments;
        let return_type = return_tokens.local_return_type();
        let method_ident = names::spelled(self.source.name.spelling())?;
        let local_lookup_ident = &names.lookup_ident;
        let receiver_handle = Ident::new("handle", Span::mixed_site());
        let callback = Ident::new("callback", Span::mixed_site());
        let cfg = quote! { #[cfg(target_arch = "wasm32")] };
        let call = quote! { #callback.#method_ident(#(#arguments),*) };
        let local_return = return_tokens.local_body(function_ident.clone(), call)?;
        let local_return_items = local_return.items;
        let body = local_return.body;
        Ok(quote! {
            #(#local_return_items)*
            #cfg
            #[unsafe(no_mangle)]
            pub extern "C" fn #function_ident(
                #receiver_handle: u32
                #(, #ffi_parameters)*
            ) #return_type {
                let #callback = #local_lookup_ident(#receiver_handle);
                #(#setup)*
                #body
            }
        })
    }

    fn receiver(&self) -> Result<TokenStream, Error> {
        match self.source.receiver {
            Receiver::Shared => Ok(quote! { &self }),
            Receiver::None => Err(Error::UnsupportedExpansion("callback associated function")),
            Receiver::Owned => Err(Error::UnsupportedExpansion("owned callback receiver")),
            Receiver::Mutable => Err(Error::UnsupportedExpansion("mutable callback receiver")),
        }
    }

    fn source_parameters(&self) -> Result<Vec<TokenStream>, Error> {
        self.source
            .parameters
            .iter()
            .map(|parameter| {
                let ident = names::spelled(parameter.name.spelling())?;
                let ty = rust_api::TypeTokens::parameter(parameter.passing, &parameter.type_expr)?
                    .into_type();
                Ok(quote! { #ident: #ty })
            })
            .collect()
    }

    fn return_signature(&self) -> Result<TokenStream, Error> {
        match &self.source.returns {
            ReturnDef::Void => Ok(TokenStream::new()),
            ReturnDef::Value(type_expr) => {
                let ty = rust_api::TypeTokens::new(type_expr)?.into_type();
                Ok(quote! { -> #ty })
            }
        }
    }
}

impl<'expansion, 'lowered> MethodShape<'expansion, 'lowered, Wasm32> {
    fn wasm_complete_export(&self) -> Option<Result<TokenStream, Error>> {
        match self.callable.execution() {
            ExecutionDecl::Asynchronous(wasm32::AsyncProtocol::CallbackCompletion { complete }) => {
                let complete_ident = names::spelled(complete.name().as_str());
                Some(complete_ident.map(|complete_ident| {
                    quote! {
                        #[cfg(target_arch = "wasm32")]
                        #[unsafe(no_mangle)]
                        pub unsafe extern "C" fn #complete_ident(
                            request_id: u32,
                            completion_code: i32,
                            data_ptr: u32,
                            data_len: u32,
                            data_cap: u32,
                        ) -> i32 {
                            unsafe {
                                ::boltffi::__private::AsyncCallbackRegistry::current().complete_from_ffi(
                                    request_id,
                                    completion_code,
                                    data_ptr,
                                    data_len,
                                    data_cap,
                                )
                            }
                        }
                    }
                }))
            }
            ExecutionDecl::Asynchronous(_) => Some(Err(Error::UnsupportedExpansion(
                "wasm callback async completion protocol",
            ))),
            ExecutionDecl::Synchronous(_) => None,
        }
    }
}

struct MethodParameter<'lowered, S: SurfaceLower> {
    binding: &'lowered ParamDecl<S, OutOfRust>,
    local: Option<&'lowered ParamDecl<S, IntoRust>>,
    source: &'lowered ParameterDef,
}

impl<'lowered, S: CallbackMethodSurface> MethodParameter<'lowered, S> {
    fn new(
        binding: &'lowered ParamDecl<S, OutOfRust>,
        local: Option<&'lowered ParamDecl<S, IntoRust>>,
        source: &'lowered ParameterDef,
    ) -> Self {
        Self {
            binding,
            local,
            source,
        }
    }

    fn tokens(self) -> Result<(Lent, Parameters), Error> {
        Ok((self.foreign_tokens()?, self.local_tokens()?))
    }

    fn foreign_tokens(&self) -> Result<Lent, Error> {
        match self.binding.payload() {
            OutgoingParam::Value(plan) => self.foreign_value_tokens(plan),
            OutgoingParam::Closure(closure) => {
                S::foreign_closure_parameter_tokens(closure, self.source)
            }
        }
    }

    fn foreign_value_tokens(&self, plan: &ParamPlan<S, OutOfRust>) -> Result<Lent, Error> {
        let crossing = match plan {
            ParamPlan::Custom { .. }
            | ParamPlan::Direct { receive: (), .. }
            | ParamPlan::DirectVec { .. }
            | ParamPlan::Encoded { receive: (), .. } => TypeCrossing::new(self.written_type()?),
            ParamPlan::ScalarOption { primitive } => {
                rust_api::Parameter::new(self.source).scalar_option(*primitive)?;
                TypeCrossing::scalar_option(*primitive)
            }
            ParamPlan::Handle {
                target: target @ HandleTarget::Class(_),
                presence,
                receive: (),
                ..
            } => {
                rust_api::Parameter::new(self.source).class_handle(
                    target,
                    *presence,
                    Receive::ByValue,
                )?;
                TypeCrossing::new(self.written_type()?)
            }
            ParamPlan::Handle {
                target: HandleTarget::Callback(_) | HandleTarget::Stream(_),
                ..
            } => {
                return Err(Error::UnsupportedExpansion(
                    "callback method parameter shape",
                ));
            }
        };
        Lent::new(
            &names::spelled(self.source.name.spelling())?,
            &crossing,
            self.receive(),
        )
    }

    fn local_tokens(&self) -> Result<Parameters, Error> {
        let Some(local) = self.local else {
            return Ok(Parameters::default());
        };
        let ident = names::spelled(self.source.name.spelling())?;
        Parameters::incoming(
            local,
            rust_api::Parameter::new(self.source),
            &quote! {
                panic!(
                    "callback method argument conversion failed for {}",
                    stringify!(#ident)
                )
            },
            Retention::Borrowed,
        )
    }

    fn written_type(&self) -> Result<Type, Error> {
        rust_api::Parameter::new(self.source).written_type()
    }

    fn receive(&self) -> Receive {
        match self.source.passing {
            ParameterPassing::Value => Receive::ByValue,
            ParameterPassing::Ref => Receive::ByRef,
            ParameterPassing::RefMut => Receive::ByMutRef,
        }
    }
}

struct MethodReturn<'expansion, 'lowered, S: CallbackMethodSurface> {
    plan: &'lowered ReturnPlan<S, IntoRust>,
    error: &'lowered ErrorDecl<S, IntoRust>,
    local_plan: Option<&'lowered ReturnPlan<S, OutOfRust>>,
    local_error: Option<&'lowered ErrorDecl<S, OutOfRust>>,
    source: rust_api::Return<'lowered>,
    value: rust_api::Return<'lowered>,
    expansion: &'expansion Expansion<'lowered, S>,
    foreign_return_type: TokenStream,
    local_return_type: TokenStream,
}

struct NativeAsyncPayload {
    ty: TokenStream,
    value: TokenStream,
}

struct LocalReturn<'lowered, S: CallbackMethodSurface> {
    plan: &'lowered ReturnPlan<S, OutOfRust>,
    error: &'lowered ErrorDecl<S, OutOfRust>,
}

enum InfallibleMethodReturn<'lowered, S: CallbackMethodSurface, D: Direction>
where
    D::Opposite: ParamDirection<S>,
{
    Void,
    Crossed,
    Handle {
        target: &'lowered HandleTarget,
        carrier: S::HandleCarrier,
        presence: HandlePresence,
    },
    ScalarOption {
        primitive: Primitive,
    },
    DirectVec,
    Closure {
        closure: &'lowered ClosureReturn<S, D>,
    },
}

impl<'lowered, S, D> InfallibleMethodReturn<'lowered, S, D>
where
    S: CallbackMethodSurface,
    D: Direction,
    D::Opposite: ParamDirection<S>,
{
    fn from_plan(plan: &'lowered ReturnPlan<S, D>) -> Result<Self, Error> {
        match plan {
            ReturnPlan::Custom { .. } | ReturnPlan::DirectViaReturnSlot { .. } => Ok(Self::Crossed),
            ReturnPlan::Void => Ok(Self::Void),
            ReturnPlan::EncodedViaReturnSlot { codec, shape, .. } => {
                wrapper::encoded::require_runtime_wire(D::codec_root(codec))?;
                shape.require_by_value()?;
                Ok(Self::Crossed)
            }
            ReturnPlan::HandleViaReturnSlot {
                target,
                carrier,
                presence,
            } => Ok(Self::Handle {
                target,
                carrier: *carrier,
                presence: *presence,
            }),
            ReturnPlan::ScalarOptionViaReturnSlot { primitive, .. } => Ok(Self::ScalarOption {
                primitive: *primitive,
            }),
            ReturnPlan::DirectVecViaReturnSlot { .. } => Ok(Self::DirectVec),
            ReturnPlan::ClosureViaReturnSlot(closure) => Ok(Self::Closure { closure }),
        }
    }
}

impl<'expansion, 'lowered, S> MethodReturn<'expansion, 'lowered, S>
where
    S: CallbackMethodSurface,
{
    fn new(
        plan: &'lowered ReturnPlan<S, IntoRust>,
        error: &'lowered ErrorDecl<S, IntoRust>,
        local_callable: Option<&'lowered ExportedCallable<S>>,
        source: rust_api::Return<'lowered>,
        expansion: &'expansion Expansion<'lowered, S>,
    ) -> Result<Self, Error> {
        let closure_carrier = Self::closure_carrier(plan, error, source)?;
        let foreign_return_type = Self::returned(
            plan,
            error,
            source,
            closure_carrier.clone(),
            Slot::IntoRustReturn,
        )?;
        let local_plan = local_callable.map(|callable| callable.returns().plan());
        let local_error = local_callable.map(ExportedCallable::error);
        let local_return_type = match (local_plan, local_error) {
            (Some(plan), Some(error)) => {
                Self::returned(plan, error, source, closure_carrier, Slot::OutOfRustReturn)?
            }
            (None, None) => TokenStream::new(),
            _ => {
                return Err(Error::SourceSyntaxMismatch(
                    "callback local return is incomplete",
                ));
            }
        };
        let value = match error {
            ErrorDecl::None(_) => source,
            ErrorDecl::EncodedViaReturnSlot { .. } => source.ok()?,
        };
        Ok(Self {
            plan,
            error,
            local_plan,
            local_error,
            source,
            value,
            expansion,
            foreign_return_type,
            local_return_type,
        })
    }

    fn closure_carrier(
        plan: &'lowered ReturnPlan<S, IntoRust>,
        error: &'lowered ErrorDecl<S, IntoRust>,
        source: rust_api::Return<'lowered>,
    ) -> Result<Option<TokenStream>, Error> {
        let ReturnPlan::ClosureViaReturnSlot(closure) = plan else {
            return Ok(None);
        };
        let closure_source = match error {
            ErrorDecl::None(_) => source.closure(closure.presence())?,
            ErrorDecl::EncodedViaReturnSlot { .. } => source.ok()?.closure(closure.presence())?,
        };
        let received = S::closure_param(wrapper::param::closure::Input::returned(
            closure,
            closure_source,
            names::local("closure", Span::call_site()),
            TokenStream::new(),
        ))?;
        match &received.ffi_types[..] {
            [carrier] => Ok(Some(carrier.clone())),
            _ => Err(Error::SourceSyntaxMismatch(
                "closure return crosses as one carrier",
            )),
        }
    }

    fn returned<D>(
        plan: &'lowered ReturnPlan<S, D>,
        error: &'lowered ErrorDecl<S, D>,
        source: rust_api::Return<'lowered>,
        closure_carrier: Option<TokenStream>,
        slot: Slot,
    ) -> Result<TokenStream, Error>
    where
        D: Direction,
        D::Opposite: ParamDirection<S>,
    {
        match error {
            ErrorDecl::None(_) => Self::returned_value(plan, source, closure_carrier, slot),
            ErrorDecl::EncodedViaReturnSlot { shape, .. } => {
                shape.require_by_value()?;
                let success = Self::returned_value(plan, source.ok()?, closure_carrier, slot)?;
                Ok(match success.is_empty() {
                    true => quote! { ::boltffi::__private::FfiFallible<()> },
                    false => quote! { ::boltffi::__private::FfiFallible<#success> },
                })
            }
        }
    }

    fn returned_value<D>(
        plan: &'lowered ReturnPlan<S, D>,
        source: rust_api::Return<'lowered>,
        closure_carrier: Option<TokenStream>,
        slot: Slot,
    ) -> Result<TokenStream, Error>
    where
        D: Direction,
        D::Opposite: ParamDirection<S>,
    {
        match InfallibleMethodReturn::from_plan(plan)? {
            InfallibleMethodReturn::Void => Ok(TokenStream::new()),
            InfallibleMethodReturn::Handle { carrier, .. } => {
                let carrier = S::handle_carrier(carrier)?;
                let ty = carrier.ty();
                Ok(quote! { #ty })
            }
            InfallibleMethodReturn::ScalarOption { primitive } => {
                source.scalar_option(primitive)?;
                Ok(TypeCrossing::scalar_option(primitive).slot(slot))
            }
            InfallibleMethodReturn::Crossed | InfallibleMethodReturn::DirectVec => {
                Ok(TypeCrossing::new(Self::source_type(source)?).slot(slot))
            }
            InfallibleMethodReturn::Closure { .. } => closure_carrier.ok_or(
                Error::SourceSyntaxMismatch("callback closure return has no foreign closure"),
            ),
        }
    }

    fn foreign_return_type(&self) -> TokenStream {
        Self::arrow(&self.foreign_return_type)
    }

    fn local_return_type(&self) -> TokenStream {
        Self::arrow(&self.local_return_type)
    }

    fn arrow(return_type: &TokenStream) -> TokenStream {
        match return_type.is_empty() {
            true => TokenStream::new(),
            false => quote! { -> #return_type },
        }
    }

    fn native_async_completion_type(&self) -> Result<TokenStream, Error> {
        let NativeAsyncPayload { ty, .. } = self.native_async_payload()?;
        Ok(match (self.error, self.plan) {
            (ErrorDecl::EncodedViaReturnSlot { .. }, _) => quote! {
                ::boltffi::__private::AsyncCallback<::boltffi::__private::FfiFallible<#ty>>
            },
            (_, ReturnPlan::Void) => quote! { ::boltffi::__private::AsyncCallbackVoid },
            _ => quote! { ::boltffi::__private::AsyncCallback<#ty> },
        })
    }

    fn native_async_foreign_body(&self, call: TokenStream) -> Result<TokenStream, Error> {
        let NativeAsyncPayload { ty, value } = self.native_async_payload()?;
        if let ErrorDecl::EncodedViaReturnSlot { codec, shape, .. } = self.error {
            return self.settled_native_async_body(call, ty, value, codec.root(), *shape);
        }
        let (payload, on_failure) = match InfallibleMethodReturn::from_plan(self.plan)? {
            InfallibleMethodReturn::Void => (None, Self::reported(FAILED_CONTINUING)),
            InfallibleMethodReturn::DirectVec => (Some(ty), Self::fatal(FAILED_UNDECODABLE)),
            InfallibleMethodReturn::Handle {
                presence: HandlePresence::Nullable,
                ..
            }
            | InfallibleMethodReturn::Crossed
            | InfallibleMethodReturn::ScalarOption { .. } => {
                (Some(ty), Self::reported(FAILED_KEEPING_VALUE))
            }
            InfallibleMethodReturn::Handle { .. } => (Some(ty), Self::fatal(FAILED_WITHOUT_HANDLE)),
            InfallibleMethodReturn::Closure { .. } => {
                return Err(Error::UnsupportedExpansion("async callback closure return"));
            }
        };
        Ok(Self::native_async_body(
            payload.as_ref(),
            call,
            on_failure,
            value,
        ))
    }

    fn native_async_payload(&self) -> Result<NativeAsyncPayload, Error> {
        match InfallibleMethodReturn::from_plan(self.plan)? {
            InfallibleMethodReturn::Void => Ok(NativeAsyncPayload {
                ty: quote! { () },
                value: quote! { () },
            }),
            InfallibleMethodReturn::Crossed => {
                let crossing = TypeCrossing::new(self.direct_source_type()?);
                Ok(NativeAsyncPayload {
                    ty: crossing.slot(Slot::IntoRustReturn),
                    value: Self::received_by(&crossing, quote! { __boltffi_result }),
                })
            }
            InfallibleMethodReturn::Handle {
                target,
                carrier,
                presence,
            } => Ok(NativeAsyncPayload {
                ty: S::handle_carrier(carrier)?.ty().clone(),
                value: self.foreign_handle_value(target, presence, quote! { __boltffi_result })?,
            }),
            InfallibleMethodReturn::ScalarOption { primitive } => {
                self.value.scalar_option(primitive)?;
                let rust_type = self.direct_source_type()?;
                let received = wrapper::returns::scalar_option::IncomingInput::new(
                    rust_type,
                    quote! { __boltffi_result },
                )
                .render();
                Ok(NativeAsyncPayload {
                    ty: received.slot().clone(),
                    value: received.value().clone(),
                })
            }
            InfallibleMethodReturn::DirectVec => Ok(NativeAsyncPayload {
                ty: quote! { ::boltffi::__private::FfiBuf },
                value: wrapper::returns::direct_vec::IncomingInput::new(
                    self.value.direct_vec_element_type()?,
                    quote! { __boltffi_result },
                )
                .render(),
            }),
            InfallibleMethodReturn::Closure { .. } => {
                Err(Error::UnsupportedExpansion("async callback closure return"))
            }
        }
    }

    fn settled_native_async_body(
        &self,
        call: TokenStream,
        payload_type: TokenStream,
        success: TokenStream,
        error_codec: &CodecNode,
        error_shape: S::BufferShape,
    ) -> Result<TokenStream, Error> {
        error_shape.require_by_value()?;
        let error_type = self.source.fallible()?.error_written_type()?;
        let bytes = quote! { unsafe { __boltffi_error.as_byte_slice() } };
        let declared_error = self.async_fallible_error_value(error_codec, bytes.clone())?;
        let error = callback_error_value(
            &error_type,
            quote! { ::core::result::Result::Ok(#bytes) },
            declared_error,
        );
        Ok(Self::native_async_body(
            Some(&quote! { ::boltffi::__private::FfiFallible<#payload_type> }),
            call,
            Self::fatal(FAILED_FALLIBLE),
            quote! {
                match __boltffi_result.settle() {
                    Ok(Ok(__boltffi_result)) => Ok(#success),
                    Ok(Err(__boltffi_error)) => Err(#error),
                    Err(__boltffi_outcome) => panic!(
                        "boltffi: an async callback ended with unknown outcome {}",
                        __boltffi_outcome.code()
                    ),
                }
            },
        ))
    }

    fn wasm_async_foreign_body(&self, call: TokenStream) -> Result<TokenStream, Error> {
        if let ErrorDecl::EncodedViaReturnSlot { codec, shape, .. } = self.error {
            return self.wasm_async_fallible_body(call, codec.root(), *shape);
        }
        let tail = match self.wasm_async_value()? {
            Some(value) => {
                let on_failure = Self::fatal(FAILED_UNDECODABLE);
                quote! {
                    if !__boltffi_completion.code.is_success() {
                        #on_failure
                    }
                    #value
                }
            }
            None => {
                let on_failure = Self::reported(FAILED_CONTINUING);
                quote! {
                    if !__boltffi_completion.code.is_success() {
                        #on_failure
                    }
                }
            }
        };
        Ok(Self::wasm_async_body(call, tail))
    }

    fn wasm_async_value(&self) -> Result<Option<TokenStream>, Error> {
        match InfallibleMethodReturn::from_plan(self.plan)? {
            InfallibleMethodReturn::Void => Ok(None),
            InfallibleMethodReturn::Crossed => {
                let rust_type = self.direct_source_type()?;
                Ok(Some(Self::wasm_completion_value(quote! { #rust_type })))
            }
            InfallibleMethodReturn::Handle {
                target,
                carrier,
                presence,
            } => {
                let carrier_tokens = S::handle_carrier(carrier)?;
                let carrier_type = carrier_tokens.ty();
                self.foreign_handle_value(
                    target,
                    presence,
                    Self::wasm_completion_value(carrier_type.clone()),
                )
                .map(Some)
            }
            InfallibleMethodReturn::ScalarOption { primitive } => {
                self.value.scalar_option(primitive)?;
                let rust_type = self.direct_source_type()?;
                Ok(Some(Self::wasm_completion_value(quote! { #rust_type })))
            }
            InfallibleMethodReturn::DirectVec => self.wasm_async_direct_vec_value().map(Some),
            InfallibleMethodReturn::Closure { .. } => {
                Err(Error::UnsupportedExpansion("async callback closure return"))
            }
        }
    }

    fn wasm_completion_value(ty: TokenStream) -> TokenStream {
        quote! {
            match ::boltffi::__private::wire::decode::<#ty, _>(
                __boltffi_completion.data.as_slice()
            ) {
                Ok(__boltffi_value) => __boltffi_value,
                Err(error) => {
                    panic!(
                        "async callback return conversion failed: {:?}",
                        error
                    )
                }
            }
        }
    }

    fn wasm_async_direct_vec_value(&self) -> Result<TokenStream, Error> {
        Ok(wrapper::returns::direct_vec::IncomingInput::from_bytes(
            &self.value.direct_vec_element_type()?,
            quote! { __boltffi_completion.data.as_slice() },
        ))
    }

    fn async_fallible_error_value(
        &self,
        codec: &CodecNode,
        bytes: TokenStream,
    ) -> Result<TokenStream, Error> {
        let fallible = self.source.fallible()?;
        let error_type = fallible.error_written_type()?;
        wrapper::encoded::incoming::Value::new(codec).expression(
            wrapper::encoded::incoming::Bytes::new(
                &error_type,
                fallible.error(),
                bytes,
                quote! {
                    panic!("async callback error conversion failed: {:?}", error)
                },
            ),
        )
    }

    fn wasm_async_fallible_body(
        &self,
        call: TokenStream,
        error_codec: &CodecNode,
        error_shape: S::BufferShape,
    ) -> Result<TokenStream, Error> {
        error_shape.require_by_value()?;
        let error_type = self.source.fallible()?.error_written_type()?;
        let bytes = quote! { __boltffi_completion.data.as_slice() };
        let success = self.wasm_async_value()?.unwrap_or_else(|| quote! { () });
        let declared_error = self.async_fallible_error_value(error_codec, bytes.clone())?;
        let raised = quote! {
            if __boltffi_completion.code
                == ::boltffi::__private::AsyncCallbackCompletionCode::Cancelled
            {
                ::core::result::Result::Err(::boltffi::__private::UnexpectedFfiCallbackError::new(
                    "async callback request was cancelled",
                ))
            } else {
                ::core::result::Result::Ok(#bytes)
            }
        };
        let error = callback_error_value(&error_type, raised, declared_error);
        Ok(Self::wasm_async_body(
            call,
            quote! {
                if __boltffi_completion.code.is_success() {
                    Ok(#success)
                } else {
                    Err(#error)
                }
            },
        ))
    }

    fn native_async_body(
        payload: Option<&TokenStream>,
        call: TokenStream,
        on_failure: TokenStream,
        tail: TokenStream,
    ) -> TokenStream {
        let (start, result) = match payload {
            Some(payload) => (
                quote! { ::boltffi::__private::ForeignCall::<#payload>::start },
                quote! { __boltffi_result },
            ),
            None => (
                quote! { ::boltffi::__private::ForeignCall::start_void },
                quote! { () },
            ),
        };
        quote! {
            let (__boltffi_status, #result) =
                unsafe {
                    #start(|__boltffi_completion, __boltffi_completion_data| unsafe {
                        #call;
                    })
                }
                .await;
            if __boltffi_status.is_err() {
                #on_failure
            }
            #tail
        }
    }

    fn wasm_async_body(call: TokenStream, tail: TokenStream) -> TokenStream {
        quote! {
            let __boltffi_registry = ::boltffi::__private::AsyncCallbackRegistry::current();
            let __boltffi_request = __boltffi_registry.allocate();
            let __boltffi_wait = __boltffi_registry.wait(__boltffi_request);
            unsafe {
                #call;
            }
            let __boltffi_completion = __boltffi_wait.await;
            #tail
        }
    }

    fn reported(message: &str) -> TokenStream {
        quote! { eprintln!(#message); }
    }

    fn fatal(message: &str) -> TokenStream {
        quote! { panic!(#message); }
    }

    fn foreign_body(&self, call: TokenStream) -> Result<TokenStream, Error> {
        if let ErrorDecl::EncodedViaReturnSlot { codec, shape, .. } = self.error {
            return self.settled_foreign_body(call, codec.root(), *shape);
        }
        self.foreign_value(call)
    }

    fn foreign_value(&self, call: TokenStream) -> Result<TokenStream, Error> {
        match InfallibleMethodReturn::from_plan(self.plan)? {
            InfallibleMethodReturn::Void => Ok(quote! {
                unsafe {
                    #call;
                }
            }),
            InfallibleMethodReturn::Crossed => Ok(Self::received_by(
                &TypeCrossing::new(self.direct_source_type()?),
                call,
            )),
            InfallibleMethodReturn::Handle {
                target, presence, ..
            } => self.foreign_handle_value(target, presence, quote! { unsafe { #call } }),
            InfallibleMethodReturn::ScalarOption { primitive } => {
                self.received_optional_scalar(primitive, quote! { unsafe { #call } })
            }
            InfallibleMethodReturn::DirectVec => {
                let element = self.value.direct_vec_element_type()?;
                Ok(wrapper::returns::direct_vec::IncomingInput::new(
                    element,
                    quote! { unsafe { #call } },
                )
                .render())
            }
            InfallibleMethodReturn::Closure { closure } => self.received_closure(closure, call),
        }
    }

    fn received_optional_scalar(
        &self,
        primitive: Primitive,
        returned: TokenStream,
    ) -> Result<TokenStream, Error> {
        self.value.scalar_option(primitive)?;
        Ok(wrapper::returns::scalar_option::IncomingInput::new(
            self.direct_source_type()?,
            returned,
        )
        .render()
        .value()
        .clone())
    }

    fn received_closure(
        &self,
        closure: &'lowered ClosureReturn<S, IntoRust>,
        call: TokenStream,
    ) -> Result<TokenStream, Error> {
        let received = S::closure_param(wrapper::param::closure::Input::returned(
            closure,
            self.value.closure(closure.presence())?,
            names::local("closure", Span::call_site()),
            quote! {
                panic!("callback method closure return conversion failed")
            },
        ))?;
        let ([carrier], [argument]) = (&received.ffi_parameters[..], &received.arguments[..])
        else {
            return Err(Error::SourceSyntaxMismatch(
                "closure return crosses as one carrier",
            ));
        };
        let (received, checked) = (&received.received, &received.checked);
        Ok(quote! {
            {
                let #carrier = unsafe { #call };
                #(#received)*
                #(#checked)*
                #argument
            }
        })
    }

    fn settled_foreign_body(
        &self,
        call: TokenStream,
        error_codec: &CodecNode,
        error_shape: S::BufferShape,
    ) -> Result<TokenStream, Error> {
        error_shape.require_by_value()?;
        let fallible = self.source.fallible()?;
        let error_type = fallible.error_written_type()?;
        let bytes = quote! { unsafe { __boltffi_error.as_byte_slice() } };
        let declared_error = wrapper::encoded::incoming::Value::new(error_codec).expression(
            wrapper::encoded::incoming::Bytes::new(
                &error_type,
                fallible.error(),
                bytes.clone(),
                quote! { panic!("callback method error conversion failed: {:?}", error) },
            ),
        )?;
        let error_value = callback_error_value(
            &error_type,
            quote! { ::core::result::Result::Ok(#bytes) },
            declared_error,
        );
        let success = self.foreign_value(quote! { __boltffi_success })?;
        Ok(quote! {
            {
                let __boltffi_fallible = unsafe { #call };
                match __boltffi_fallible.settle() {
                    Ok(Ok(__boltffi_success)) => Ok(#success),
                    Ok(Err(__boltffi_error)) => Err(#error_value),
                    Err(__boltffi_outcome) => panic!(
                        "boltffi: a callback ended with unknown outcome {}",
                        __boltffi_outcome.code()
                    ),
                }
            }
        })
    }

    fn settled_local_body(
        &self,
        owner: Ident,
        call: TokenStream,
        error_codec: &CodecNode,
    ) -> Result<LocalMethodBody, Error> {
        let LocalMethodBody {
            items,
            body: success,
        } = self.local_value(owner, quote! { __boltffi_success })?;
        let error_value = wrapper::encoded::outgoing::Value::new(error_codec)
            .buffer(quote! { __boltffi_error })?;
        Ok(LocalMethodBody {
            items,
            body: quote! {
                match #call {
                    Ok(__boltffi_success) => ::boltffi::__private::FfiFallible::succeeded({ #success }),
                    Err(__boltffi_error) => ::boltffi::__private::FfiFallible::failed(#error_value),
                }
            },
        })
    }

    fn local_body(&self, owner: Ident, call: TokenStream) -> Result<LocalMethodBody, Error> {
        let local_return = self.local_return()?;
        if let ErrorDecl::EncodedViaReturnSlot { codec, shape, .. } = local_return.error {
            shape.require_by_value()?;
            return self.settled_local_body(owner, call, codec.root());
        }
        self.local_value(owner, call)
    }

    fn local_value(&self, owner: Ident, call: TokenStream) -> Result<LocalMethodBody, Error> {
        let plan = self.local_return()?.plan;
        match InfallibleMethodReturn::from_plan(plan)? {
            InfallibleMethodReturn::Void => Ok(LocalMethodBody::new(quote! { #call })),
            InfallibleMethodReturn::Handle {
                target: HandleTarget::Callback(callback),
                carrier,
                presence,
            } => {
                let result = names::local("result", Span::call_site());
                let value = S::callback(wrapper::returns::callback::Input::new(
                    self.expansion,
                    *callback,
                    carrier,
                    result.clone(),
                    self.value
                        .callback_return(&HandleTarget::Callback(*callback), presence)?,
                ))?;
                Ok(LocalMethodBody::new(quote! {
                    {
                        let #result = #call;
                        #value
                    }
                }))
            }
            InfallibleMethodReturn::Handle {
                target: HandleTarget::Stream(_),
                ..
            } => Err(Error::UnsupportedExpansion("callback method stream return")),
            InfallibleMethodReturn::ScalarOption { primitive } => {
                self.value.scalar_option(primitive)?;
                self.sent_local_return(call)
            }
            InfallibleMethodReturn::Crossed
            | InfallibleMethodReturn::DirectVec
            | InfallibleMethodReturn::Handle {
                target: HandleTarget::Class(_),
                ..
            } => self.sent_local_return(call),
            InfallibleMethodReturn::Closure { closure } => {
                let result = names::local("closure", owner.span());
                let (items, _, value) = S::closure(
                    closure,
                    &self.value.closure(closure.presence())?,
                    &result,
                    &owner,
                )?;
                Ok(LocalMethodBody {
                    items,
                    body: quote! {
                        let #result = #call;
                        #value
                    },
                })
            }
        }
    }

    fn sent_local_return(&self, call: TokenStream) -> Result<LocalMethodBody, Error> {
        let crosses = TypeCrossing::new(self.direct_source_type()?).by_value();
        Ok(LocalMethodBody::new(
            quote! { #crosses::send_return(#call) },
        ))
    }

    fn foreign_handle_value(
        &self,
        target: &HandleTarget,
        presence: HandlePresence,
        value: TokenStream,
    ) -> Result<TokenStream, Error> {
        let callback = self.value.callback_return(target, presence)?;
        let proxy = callback.proxy();
        let handle = S::callback_handle(value);
        Ok(match (callback.form(), callback.presence()) {
            (rust_api::CallbackCarrier::BoxedDyn, HandlePresence::Required) => quote! {
                unsafe {
                    ::boltffi::__private::callback_box(#proxy, #handle) as _
                }
            },
            (rust_api::CallbackCarrier::ArcDyn, HandlePresence::Required) => quote! {
                unsafe {
                    ::boltffi::__private::callback_arc(#proxy, #handle) as _
                }
            },
            (rust_api::CallbackCarrier::ImplTrait, HandlePresence::Required) => quote! {
                unsafe {
                    *::boltffi::__private::callback_box(#proxy, #handle)
                }
            },
            (rust_api::CallbackCarrier::BoxedDyn, HandlePresence::Nullable) => quote! {
                if #handle.is_null() {
                    None
                } else {
                    Some(unsafe {
                        ::boltffi::__private::callback_box(#proxy, #handle) as _
                    })
                }
            },
            (rust_api::CallbackCarrier::ArcDyn, HandlePresence::Nullable) => quote! {
                if #handle.is_null() {
                    None
                } else {
                    Some(unsafe {
                        ::boltffi::__private::callback_arc(#proxy, #handle) as _
                    })
                }
            },
            (rust_api::CallbackCarrier::ImplTrait, HandlePresence::Nullable) => quote! {
                if #handle.is_null() {
                    None
                } else {
                    Some(unsafe {
                        *::boltffi::__private::callback_box(#proxy, #handle)
                    })
                }
            },
        })
    }

    fn direct_source_type(&self) -> Result<Type, Error> {
        Self::source_type(self.value)
    }

    fn received_by(crossing: &TypeCrossing, value: TokenStream) -> TokenStream {
        let crosses = crossing.by_value();
        TypeCrossing::received_or(
            quote! { unsafe { #crosses::receive_return(#value) } },
            quote! { "callback return" },
            &quote! { panic!("boltffi: a callback returned a value Rust rejected") },
        )
    }

    fn source_type(source: rust_api::Return<'lowered>) -> Result<Type, Error> {
        source.written_type()?.ok_or(Error::SourceSyntaxMismatch(
            "callback method return requires source return type",
        ))
    }

    fn local_return(&self) -> Result<LocalReturn<'lowered, S>, Error> {
        match (self.local_plan, self.local_error) {
            (Some(plan), Some(error)) => Ok(LocalReturn { plan, error }),
            (None, None) => Err(Error::UnsupportedExpansion(
                "callback local protocol return",
            )),
            _ => Err(Error::SourceSyntaxMismatch(
                "callback local return is incomplete",
            )),
        }
    }
}

pub trait CallbackMethodSurface: ExportSurface {
    fn callback_handle(value: TokenStream) -> TokenStream;

    fn foreign_closure_parameter_tokens<'lowered>(
        closure: &'lowered ClosureParameter<Self, OutOfRust>,
        source: &'lowered ParameterDef,
    ) -> Result<Lent, Error>;
}

fn require_present_closure(presence: HandlePresence) -> Result<(), Error> {
    match presence {
        HandlePresence::Required => Ok(()),
        HandlePresence::Nullable => Err(Error::Unsupported(
            "a callback trait method can't take an optional closure yet; take \
             `Box<dyn Fn(..)>` instead",
        )),
    }
}

impl CallbackMethodSurface for Native {
    fn callback_handle(value: TokenStream) -> TokenStream {
        value
    }

    fn foreign_closure_parameter_tokens<'lowered>(
        closure: &'lowered ClosureParameter<Self, OutOfRust>,
        source: &'lowered ParameterDef,
    ) -> Result<Lent, Error> {
        let native::ClosureRegistration::InvokeContextRelease = closure.registration().shape();
        require_present_closure(closure.presence())?;
        let closure_source = rust_api::Closure::new(&source.type_expr, closure.presence())?;
        let rust_closure = RustClosure::new(&closure_source, closure.form(), closure.presence())?;
        let ident = names::spelled(source.name.spelling())?;
        let call = names::derived(&ident, "call");
        let context = names::derived(&ident, "context");
        let release = names::derived(&ident, "release");
        let (exports, carrier) = rust_closure.native_exports(closure.invoke(), &call, &release)?;
        let context_value = rust_closure.context_value(&ident);
        let call_type = carrier.call();
        Ok(Lent {
            ffi_types: vec![carrier.required()],
            setup: vec![quote! {
                #exports
                let #context = Box::into_raw(Box::new(#context_value)) as *mut ::core::ffi::c_void;
            }],
            arguments: vec![quote! {
                ::boltffi::__private::FfiClosure::new(#call as #call_type, #context, #release)
            }],
            ..Lent::default()
        })
    }
}

impl CallbackMethodSurface for Wasm32 {
    fn callback_handle(value: TokenStream) -> TokenStream {
        quote! { ::boltffi::__private::CallbackHandle::from_wasm_handle(#value) }
    }

    fn foreign_closure_parameter_tokens<'lowered>(
        closure: &'lowered ClosureParameter<Self, OutOfRust>,
        source: &'lowered ParameterDef,
    ) -> Result<Lent, Error> {
        require_present_closure(closure.presence())?;
        let closure_source = rust_api::Closure::new(&source.type_expr, closure.presence())?;
        let rust_closure = RustClosure::new(&closure_source, closure.form(), closure.presence())?;
        let ident = names::spelled(source.name.spelling())?;
        let handle = names::parameter(&ident, "handle");
        let registration = closure.registration().shape();
        let call = names::spelled(registration.call().name().as_str())?;
        let release = names::spelled(registration.free().name().as_str())?;
        let context_value = rust_closure.context_value(&ident);
        Ok(Lent {
            items: vec![rust_closure.wasm_exports(closure.invoke(), &call, &release)?],
            ffi_types: vec![quote! { u32 }],
            setup: vec![quote! {
                let #handle = Box::into_raw(Box::new(#context_value)) as usize as u32;
            }],
            arguments: vec![quote! { #handle }],
        })
    }
}

struct LocalNativeMethod {
    vtable_field: TokenStream,
    function: TokenStream,
}

struct LocalMethodBody {
    items: Vec<TokenStream>,
    body: TokenStream,
}

impl LocalMethodBody {
    fn new(body: TokenStream) -> Self {
        Self {
            items: Vec::new(),
            body,
        }
    }
}

struct CallbackNames {
    trait_ident: Ident,
    foreign_ident: Ident,
    vtable_ident: Ident,
    foreign_vtable_static: Ident,
    local: Option<LocalCallbackNames>,
}

impl CallbackNames {
    fn new<S: SurfaceLower>(
        source: &TraitDef,
        local_protocol: Option<&CallbackLocalProtocol<S>>,
    ) -> Result<Self, Error> {
        let trait_ident = names::spelled(source.name.spelling())?;
        let trait_fragment = trait_ident.clone();
        let uppercase = source
            .name
            .spelling()
            .chars()
            .map(|character| match character.is_ascii_alphanumeric() {
                true => character.to_ascii_uppercase(),
                false => '_',
            })
            .collect::<String>();
        Ok(Self {
            foreign_ident: format_ident!("Foreign{}", trait_fragment),
            vtable_ident: format_ident!("{}VTable", trait_fragment),
            foreign_vtable_static: format_ident!("__BOLTFFI_FOREIGN_{}_VTABLE", uppercase),
            trait_ident,
            local: local_protocol
                .map(|protocol| LocalCallbackNames::new(protocol, &trait_fragment, &uppercase))
                .transpose()?,
        })
    }

    fn local(&self) -> Option<&LocalCallbackNames> {
        self.local.as_ref()
    }
}

struct LocalCallbackNames {
    proxy_ident: Ident,
    vtable_static: Ident,
    state_ident: Ident,
    registry_ident: Ident,
    next_ident: Ident,
    lookup_ident: Ident,
    free_ident: Ident,
    clone_ident: Ident,
    handle_ident: Ident,
}

impl LocalCallbackNames {
    fn new<S: SurfaceLower>(
        protocol: &CallbackLocalProtocol<S>,
        trait_ident: &Ident,
        uppercase: &str,
    ) -> Result<Self, Error> {
        let handle_ident = names::function(protocol.handle())?;
        Ok(Self {
            proxy_ident: format_ident!("Local{}", trait_ident),
            vtable_static: format_ident!("__BOLTFFI_LOCAL_{}_VTABLE", uppercase),
            state_ident: format_ident!("__BoltffiLocal{}State", trait_ident),
            registry_ident: format_ident!("__BOLTFFI_LOCAL_{}_REGISTRY", uppercase),
            next_ident: format_ident!("__BOLTFFI_LOCAL_{}_NEXT_HANDLE", uppercase),
            lookup_ident: format_ident!("{}_lookup", &handle_ident),
            free_ident: names::function(protocol.free())?,
            clone_ident: names::function(protocol.clone_fn())?,
            handle_ident,
        })
    }
}

struct WasmImport {
    module: LitStr,
    ident: Ident,
}

impl WasmImport {
    fn new(import: &ImportSymbol) -> Result<Self, Error> {
        Ok(Self {
            module: LitStr::new(import.module().as_str(), Span::call_site()),
            ident: names::spelled(import.name().as_str())?,
        })
    }

    fn declaration(&self, item: TokenStream) -> TokenStream {
        let module = &self.module;
        quote! {
            #[cfg(target_arch = "wasm32")]
            #[link(wasm_import_module = #module)]
            unsafe extern "C" {
                #item
            }
        }
    }

    fn ident(&self) -> &Ident {
        &self.ident
    }
}
