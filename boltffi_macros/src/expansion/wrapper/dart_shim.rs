//! Per-callback dual-path stubs compiled into the user's crate when
//! `cfg(boltffi_dart)` is set (`pack dart` / `build dart`).
//!
//! Each stub hands its arguments to the Dart runtime's `call`, which runs
//! the `fromFunction` pointer on the owning isolate's thread and otherwise
//! posts the listener and waits for Dart's answer.

use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::Ident;

/// One vtable slot a Dart callback object answers.
pub struct DartShimMethod {
    pub slot: Ident,
    pub parameters: Vec<(Ident, TokenStream)>,
    pub returned: Option<TokenStream>,
    pub unanswered: TokenStream,
}

impl DartShimMethod {
    fn lifecycle(slot: &str, returned: Option<TokenStream>, unanswered: TokenStream) -> Self {
        Self {
            slot: format_ident!("{slot}"),
            parameters: Vec::new(),
            returned,
            unanswered,
        }
    }

    fn fast(&self) -> Ident {
        format_ident!("{}_fast", self.slot)
    }

    fn listener(&self) -> Ident {
        format_ident!("{}_listener", self.slot)
    }

    fn arrow(&self) -> Option<TokenStream> {
        self.returned.as_ref().map(|ty| quote! { -> #ty })
    }

    fn fields(&self) -> [(Ident, TokenStream); 2] {
        let types = self.parameters.iter().map(|(_, ty)| ty).collect::<Vec<_>>();
        let arrow = self.arrow();
        let answer = self.returned.as_ref().map(|ty| quote! { , *mut #ty });
        [
            (
                self.fast(),
                quote! { unsafe extern "C" fn(u64 #(, #types)*) #arrow },
            ),
            (
                self.listener(),
                quote! { unsafe extern "C" fn(u64 #(, #types)*, *mut ::core::ffi::c_void #answer) },
            ),
        ]
    }

    fn stub(&self, prefix: &str, hooks: &Ident) -> TokenStream {
        let symbol = format_ident!("{prefix}_{}", self.slot);
        let fast = self.fast();
        let listener = self.listener();
        let names = self
            .parameters
            .iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>();
        let parameters = self
            .parameters
            .iter()
            .map(|(name, ty)| quote! { #name: #ty });
        let arrow = self.arrow();
        let (answer, posted_answer) = match self.returned {
            Some(_) => (quote! { answer }, quote! { , answer }),
            None => (quote! { _ }, TokenStream::new()),
        };
        let unanswered = &self.unanswered;
        quote! {
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn #symbol(handle: u64 #(, #parameters)*) #arrow {
                unsafe {
                    ::boltffi::__dart_runtime::call(
                        handle,
                        (#(#names,)*),
                        |hooks: &#hooks, (#(#names,)*)| (hooks.#fast)(handle #(, #names)*),
                        |hooks: &#hooks, (#(#names,)*), gate, #answer| {
                            (hooks.#listener)(handle #(, #names)*, gate #posted_answer)
                        },
                        || #unanswered,
                    )
                }
            }
        }
    }
}

pub fn render(
    register_symbol: &str,
    trait_name: &Ident,
    methods: Vec<DartShimMethod>,
) -> TokenStream {
    let path = register_symbol
        .strip_prefix("boltffi_register_callback_")
        .unwrap_or(register_symbol);
    let prefix = format!("BoltFFIDartShim_{path}");
    let register = format_ident!("{prefix}_register");
    let release = format_ident!("{prefix}_release");
    let hooks = format_ident!("__BoltffiDartHooks_{trait_name}");
    let slots = [
        DartShimMethod::lifecycle("free", None, quote! { () }),
        DartShimMethod::lifecycle("clone", Some(quote! { u64 }), quote! { 0 }),
    ]
    .into_iter()
    .chain(methods)
    .collect::<Vec<_>>();
    let (field_names, field_types): (Vec<_>, Vec<_>) =
        slots.iter().flat_map(DartShimMethod::fields).unzip();
    let stubs = slots.iter().map(|slot| slot.stub(&prefix, &hooks));

    quote! {
        #[allow(unexpected_cfgs)]
        const _: () = {
            #[cfg(boltffi_dart)]
            const _: () = {
                struct #hooks {
                    header: ::boltffi::__dart_runtime::HooksHeader,
                    #(#field_names: #field_types,)*
                }

                impl ::boltffi::__dart_runtime::Hooks for #hooks {
                    fn header(&self) -> &::boltffi::__dart_runtime::HooksHeader {
                        &self.header
                    }
                }

                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn #register(#(#field_names: #field_types),*) -> u64 {
                    ::std::boxed::Box::into_raw(::std::boxed::Box::new(#hooks {
                        header: ::boltffi::__dart_runtime::HooksHeader::new(),
                        #(#field_names,)*
                    })) as u64
                }

                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn #release(handle: u64) {
                    unsafe { ::boltffi::__dart_runtime::release::<#hooks>(handle) }
                }

                #(#stubs)*
            };
        };
    }
}
