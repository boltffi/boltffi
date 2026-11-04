use boltffi_ast::ClassDef;
use boltffi_binding::{ClassDecl, ClassThreadSafety, NativeSymbol};
use proc_macro2::TokenStream;
use quote::{quote, quote_spanned};
use syn::{Ident, parse_quote};

use crate::expansion::{
    contract::{DeclarationPair, Expansion},
    error::Error,
    rust_api,
    wrapper::{
        export::{Export, ExportSurface},
        names,
    },
};

pub struct Class<'expansion, 'lowered, S: boltffi_binding::SurfaceLower> {
    pair: DeclarationPair<'lowered, ClassDef, ClassDecl<S>>,
    expansion: &'expansion Expansion<'lowered, S>,
    extending: bool,
}

impl<'expansion, 'lowered, S: boltffi_binding::SurfaceLower> Class<'expansion, 'lowered, S> {
    pub fn new(
        pair: DeclarationPair<'lowered, ClassDef, ClassDecl<S>>,
        expansion: &'expansion Expansion<'lowered, S>,
    ) -> Self {
        Self {
            pair,
            expansion,
            extending: false,
        }
    }

    pub fn extending(mut self, extending: bool) -> Self {
        self.extending = extending;
        self
    }
}

impl<'expansion, 'lowered, S: ExportSurface> Class<'expansion, 'lowered, S> {
    pub fn render(self) -> Result<TokenStream, Error> {
        let source = self.pair.source();
        let binding = self.pair.binding();
        let class = names::source(&source.name, "source class name is not a Rust identifier")?;
        let class_type = quote! { #class };
        let exports = Export::associated(
            rust_api::CallableOwner::Class(source),
            parse_quote! { #class },
            binding.initializers(),
            binding.methods(),
            self.expansion,
        )?;
        let thread_safety = self.thread_safety(binding, &class, &class_type);
        if self.extending {
            return Ok(quote! {
                #thread_safety
                #exports
            });
        }
        let release = Self::release(binding.release(), binding.handle(), &class_type)?;

        Ok(quote! {
            #thread_safety
            #release
            #exports
        })
    }

    fn release(
        symbol: &'lowered NativeSymbol,
        handle: S::HandleCarrier,
        class_type: &TokenStream,
    ) -> Result<TokenStream, Error> {
        let symbol = names::symbol(symbol);
        let handle_type = quote! { ::boltffi::__private::Instance::<#class_type> };
        let carrier = S::handle_carrier(handle)?;
        let ty = carrier.ty();
        let zero = carrier.zero();
        Ok(quote! {
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn #symbol(handle: #ty) {
                if handle != #zero {
                    unsafe {
                        #handle_type::release(handle as usize as *mut #handle_type);
                    }
                }
            }
        })
    }
}

impl<'expansion, 'lowered, S: boltffi_binding::SurfaceLower> Class<'expansion, 'lowered, S> {
    fn thread_safety(
        &self,
        binding: &ClassDecl<S>,
        class: &Ident,
        class_type: &TokenStream,
    ) -> TokenStream {
        let single_threaded = quote! { ::boltffi::__private::SingleThreadedClass };
        match (self.extending, binding.thread_safety()) {
            (true, _) if binding.borrows_mutably() => quote_spanned! {class.span()=>
                const _: fn() = || {
                    fn single_threaded<Class: #single_threaded + ?Sized>() {}
                    single_threaded::<#class_type>();
                };
            },
            (true, _) => TokenStream::new(),
            (false, ClassThreadSafety::UnsafeSingleThreaded) => quote! {
                impl #single_threaded for #class_type {}
            },
            (false, ClassThreadSafety::RequireSendSync) => quote_spanned! {class.span()=>
                #[allow(dead_code, clippy::missing_safety_doc)]
                const _: () = {
                    #[diagnostic::on_unimplemented(
                        message = "BoltFFI: `{Self}` must be thread-safe (Send + Sync)",
                        note = "exported types can be accessed from any thread in the foreign language",
                        note = "add #[export(single_threaded)] to the struct or enum if you guarantee single-threaded access"
                    )]
                    trait BoltFFIThreadSafe: Send + Sync {}
                    impl<T: Send + Sync> BoltFFIThreadSafe for T {}
                    fn _assert<T: BoltFFIThreadSafe>() {}
                    fn _check() { _assert::<#class_type>(); }
                };
            },
        }
    }
}
