use boltffi_ast::{
    AttributeInput, ExecutionKind, MethodDef, ParameterDef, ParameterPassing, Receiver, ReturnDef,
    TraitDef, TypeExpr,
};
use boltffi_binding::{
    CallbackDecl, CallbackLocalMethodDecl, CallbackLocalProtocol, Crossing, HandleTarget,
    ImportSymbol, MethodDecl, Native, Param, Receive, Signature, SourcePosition, SurfaceLower,
    VTableSlot, Wasm32, wasm32,
};
use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote};
use syn::{Ident, LitStr, Type};

use crate::expansion::{
    contract::{DeclarationPair, Expansion},
    error::Error,
    rust_api,
    wrapper::{
        names,
        param::{Parameters, Retention},
        projection::TypeCrossing,
        returns::{InvokeReturn, ReturnCrossing, incoming::Incoming},
        target::Target,
    },
};

pub struct Trait<'expansion, 'lowered, S: SurfaceLower> {
    pair: DeclarationPair<'lowered, TraitDef, CallbackDecl<S>>,
    expansion: &'expansion Expansion<'lowered, S>,
}

impl<'expansion, 'lowered, S: SurfaceLower> Trait<'expansion, 'lowered, S> {
    pub fn new(
        pair: DeclarationPair<'lowered, TraitDef, CallbackDecl<S>>,
        expansion: &'expansion Expansion<'lowered, S>,
    ) -> Self {
        Self { pair, expansion }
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
                    .map_err(|_| Error::message("async_trait attribute input"))?;
                Ok(quote! { #[::async_trait::async_trait(#tokens)] })
            }
            Some(AttributeInput::Value(_) | AttributeInput::List(_)) => {
                Err(Error::UnsupportedExpansion("async_trait attribute input"))
            }
        }
    }
}

impl<'expansion, 'lowered, S: Target> Trait<'expansion, 'lowered, S> {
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
        );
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
            .filter_map(|(method, shape)| {
                method.local.zip(local_names).map(|(local, local_names)| {
                    shape.native_local_method(method.binding.target(), local, local_names)
                })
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
            .filter(|(_, shape)| !shape.callable.is_async())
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
        let trait_object_tokens = if supports_trait_object {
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
        );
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
            .filter_map(|(method, shape)| {
                method
                    .local
                    .zip(local_names)
                    .map(|(_, local_names)| shape.wasm_local_proxy_method(local_names))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let local_methods = methods
            .iter()
            .zip(method_shapes.iter())
            .filter_map(|(method, shape)| {
                method
                    .local
                    .zip(local_names)
                    .map(|(local, local_names)| shape.wasm_local_method(local, local_names))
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
        let trait_object_tokens = if supports_trait_object {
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
    binding: &'lowered MethodDecl<S, TargetName>,
    local: Option<&'lowered CallbackLocalMethodDecl<S>>,
}

struct CallbackMethods<'lowered, S: SurfaceLower, TargetName> {
    methods: Vec<MethodPair<'lowered, S, TargetName>>,
}

impl<'lowered, S: SurfaceLower, TargetName> CallbackMethods<'lowered, S, TargetName> {
    fn new(
        source: &'lowered [MethodDef],
        binding: &'lowered [MethodDecl<S, TargetName>],
        local: Option<&'lowered [CallbackLocalMethodDecl<S>]>,
    ) -> Self {
        let methods = source
            .iter()
            .zip(binding)
            .enumerate()
            .map(|(index, (source, binding))| MethodPair {
                source,
                binding,
                local: local.and_then(|local| local.get(index)),
            })
            .collect();
        Self { methods }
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

struct MethodShape<'expansion, 'lowered, S: Target> {
    source: &'lowered MethodDef,
    callable: &'lowered Signature<S>,
    foreign: Parameters,
    local: Parameters,
    received: Incoming<'lowered, S>,
    expansion: &'expansion Expansion<'lowered, S>,
}

impl<'expansion, 'lowered, S> MethodShape<'expansion, 'lowered, S>
where
    S: Target,
{
    fn new(
        source: &'lowered MethodDef,
        callable: &'lowered Signature<S>,
        local_callable: Option<&'lowered Signature<S>>,
        expansion: &'expansion Expansion<'lowered, S>,
    ) -> Result<Self, Error> {
        if callable.is_async()
            && callable
                .params()
                .iter()
                .any(|parameter| parameter.crossing().class_handle().is_some())
        {
            return Err(Error::UnsupportedExpansion(
                "owned class parameters require a synchronous callback method",
            ));
        }
        let local_params = local_callable.map(Signature::params);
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
        let received = Incoming::new(callable, rust_api::Return::new(&source.returns))?;
        Ok(Self {
            source,
            callable,
            foreign,
            local,
            received,
            expansion,
        })
    }

    fn dart_shim_method(
        &self,
        slot: &VTableSlot,
    ) -> Result<super::dart_shim::DartShimMethod, Error> {
        let unanswered = match self.callable.error() {
            Some(_) => {
                quote! { ::boltffi::__private::FfiFallible::rejected() }
            }
            None => {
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
            returned: self.received.slot(),
            unanswered,
        })
    }

    fn native_vtable_field(&self, slot: &VTableSlot) -> Result<TokenStream, Error> {
        let slot = names::spelled(slot.as_str())?;
        let parameters = &self.foreign.ffi_types;
        if self.callable.is_async() {
            let completion = self.received.completion();
            return Ok(quote! {
                pub #slot: extern "C" fn(
                    handle: u64,
                    #(#parameters,)*
                    completion: #completion,
                    completion_data: *mut ::core::ffi::c_void
                )
            });
        }
        let return_type = self.received.arrow();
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
        let setup = &self.foreign.setup;
        let arguments = &self.foreign.arguments;
        if self.callable.is_async() {
            let call = quote! {
                ((*self.vtable).#slot)(
                    self.handle,
                    #(#arguments,)*
                    __boltffi_completion,
                    __boltffi_completion_data
                )
            };
            let body = self.received.awaited(call)?;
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
        let body = self.received.body(call)?;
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
        local: &'lowered CallbackLocalMethodDecl<S>,
        names: &LocalCallbackNames,
    ) -> Result<LocalNativeMethod, Error> {
        let slot_ident = names::spelled(slot.as_str())?;
        let function_ident = names::function(local.target())?;
        let returned = self.sent(local, &function_ident)?;
        let ffi_parameters = &self.local.ffi_parameters;
        let setup = self.local.received.iter().chain(&self.local.checked);
        let arguments = &self.local.arguments;
        let return_type = returned.return_type();
        let method_ident = names::spelled(self.source.name.spelling())?;
        let local_state_ident = &names.state_ident;
        let receiver_handle = Ident::new("handle", Span::mixed_site());
        let callback = Ident::new("callback", Span::mixed_site());
        let body = returned.body(quote! { #callback.#method_ident(#(#arguments),*) });
        let local_return_items = returned.items();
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
        if self.callable.is_async() {
            let ident = import.ident();
            return Ok(import.declaration(quote! {
                fn #ident(handle: u32, request_id: u32 #(, #import_parameters)*);
            }));
        }
        let return_type = self.received.arrow();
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
        let setup = &self.foreign.setup;
        let arguments = &self.foreign.arguments;
        if self.callable.is_async() {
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
            let body = self.received.completed(call)?;
            return Ok(quote! {
                async fn #method_ident(#receiver #(, #source_parameters)*) #return_signature {
                    #body
                }
            });
        }
        let call = quote! { #import(self.handle #(, #arguments)*) };
        let body = self.received.body(call)?;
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
        local: &'lowered CallbackLocalMethodDecl<S>,
        names: &LocalCallbackNames,
    ) -> Result<TokenStream, Error> {
        let function_ident = names::function(local.target())?;
        let returned = self.sent(local, &function_ident)?;
        let ffi_parameters = &self.local.ffi_parameters;
        let setup = self.local.received.iter().chain(&self.local.checked);
        let arguments = &self.local.arguments;
        let return_type = returned.return_type();
        let method_ident = names::spelled(self.source.name.spelling())?;
        let local_lookup_ident = &names.lookup_ident;
        let receiver_handle = Ident::new("handle", Span::mixed_site());
        let callback = Ident::new("callback", Span::mixed_site());
        let cfg = quote! { #[cfg(target_arch = "wasm32")] };
        let body = returned.body(quote! { #callback.#method_ident(#(#arguments),*) });
        let local_return_items = returned.items();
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

    fn sent(
        &self,
        local: &'lowered CallbackLocalMethodDecl<S>,
        owner: &Ident,
    ) -> Result<InvokeReturn, Error> {
        ReturnCrossing::new(
            local.callable().returns(),
            local.callable().error(),
            rust_api::Return::new(&self.source.returns),
            owner,
            self.expansion,
        )
        .map(InvokeReturn::new)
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
            Some(wasm32::AsyncProtocol::CallbackCompletion { complete }) => {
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
            Some(_) => Some(Err(Error::UnsupportedExpansion(
                "wasm callback async completion protocol",
            ))),
            None => None,
        }
    }
}

struct MethodParameter<'lowered, S: SurfaceLower> {
    binding: &'lowered Param<S>,
    local: Option<&'lowered Param<S>>,
    source: &'lowered ParameterDef,
}

impl<'lowered, S: Target> MethodParameter<'lowered, S> {
    fn new(
        binding: &'lowered Param<S>,
        local: Option<&'lowered Param<S>>,
        source: &'lowered ParameterDef,
    ) -> Self {
        Self {
            binding,
            local,
            source,
        }
    }

    fn tokens(self) -> Result<(Parameters, Parameters), Error> {
        Ok((self.foreign_tokens()?, self.local_tokens()?))
    }

    fn foreign_tokens(&self) -> Result<Parameters, Error> {
        match self.binding.crossing() {
            Crossing::Closure(closure) => S::foreign_closure_parameter_tokens(closure, self.source),
            crossing => self.foreign_value_tokens(crossing),
        }
    }

    fn foreign_value_tokens(&self, plan: &Crossing<S>) -> Result<Parameters, Error> {
        let crossing = match plan {
            Crossing::Custom { .. }
            | Crossing::Direct(_)
            | Crossing::DirectVec { .. }
            | Crossing::Encoded(_) => TypeCrossing::new(self.written_type()?),
            Crossing::ScalarOption { primitive, .. } => TypeCrossing::scalar_option(*primitive),
            Crossing::Handle {
                target: HandleTarget::Class(_),
                ..
            } => {
                if self.source.passing != ParameterPassing::Value {
                    return Err(Error::message(
                        "source class handle passing does not match binding receive mode",
                    ));
                }
                TypeCrossing::new(self.written_type()?)
            }
            Crossing::Handle {
                target: HandleTarget::Callback(_) | HandleTarget::Stream(_),
                ..
            }
            | Crossing::Closure(_) => {
                return Err(Error::UnsupportedExpansion(
                    "callback method parameter shape",
                ));
            }
        };
        Parameters::lent(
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

struct LocalNativeMethod {
    vtable_field: TokenStream,
    function: TokenStream,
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
