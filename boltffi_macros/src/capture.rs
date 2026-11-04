//! Per-invocation capture: every `#[data]`/`#[export]` expansion appends its own source
//! record, so binding discovery reads what the compiler compiled instead of re-scanning
//! source. Invocations the capture cannot describe yet emit an unsupported marker, which
//! makes bindgen refuse the crate rather than ship a partial contract.

use boltffi_ast::RecordDef;
use boltffi_binding::SourceFragment;
use boltffi_scan::{
    ClassDeclaration, capture_class, capture_class_methods, capture_constant, capture_enum,
    capture_error_enum, capture_error_struct, capture_function, capture_methods, capture_struct,
    capture_trait,
};
use proc_macro2::{Literal, TokenStream};
use quote::{format_ident, quote};

use crate::expansion::crossing::{record_fields, record_repr};

pub(crate) fn facade() -> TokenStream {
    let name = format_ident!("{}", facade_name());
    quote! { ::#name }
}

pub(crate) fn facade_name() -> String {
    match proc_macro_crate::crate_name("boltffi") {
        Ok(proc_macro_crate::FoundCrate::Name(name)) => name,
        _ => "boltffi".to_owned(),
    }
}

pub(crate) enum Capture {
    Item,
    Class(TokenStream),
    Methods,
    ClassMethods,
}

pub(crate) fn item_tokens(
    item: &TokenStream,
    capture: Capture,
    captured: &Result<Fragments, String>,
) -> TokenStream {
    let Ok(item) = syn::parse2::<syn::Item>(item.clone()) else {
        return TokenStream::new();
    };
    let name = match &item {
        syn::Item::Struct(item) => item.ident.to_string(),
        syn::Item::Enum(item) => item.ident.to_string(),
        syn::Item::Impl(item) => type_leaf_name(&item.self_ty).unwrap_or_else(|| "impl".to_owned()),
        syn::Item::Fn(item) => item.sig.ident.to_string(),
        syn::Item::Trait(item) => item.ident.to_string(),
        syn::Item::Const(item) => item.ident.to_string(),
        _ => return TokenStream::new(),
    };
    let identity = match (&item, &capture) {
        (
            syn::Item::Struct(syn::ItemStruct { ident, .. })
            | syn::Item::Enum(syn::ItemEnum { ident, .. }),
            Capture::Class(_),
        ) => {
            let identity = local_identity_tokens(ident, &name);
            let class = class_identity_tokens(ident);
            Some(quote! { #identity #class })
        }
        (
            syn::Item::Struct(syn::ItemStruct { ident, .. })
            | syn::Item::Enum(syn::ItemEnum { ident, .. }),
            _,
        ) => Some(local_identity_tokens(ident, &name)),
        (syn::Item::Impl(item), capture) => {
            matches!(capture, Capture::ClassMethods).then(|| exported_class_tokens(&item.self_ty))
        }
        _ => None,
    };
    let frames = frames(captured, &name);
    quote! {
        #identity
        #frames
    }
}

fn frames(captured: &Result<Fragments, String>, name: &str) -> TokenStream {
    match captured {
        Ok(fragments) => fragments
            .iter()
            .map(|(fragment, slots)| match fragment {
                SourceFragment::Record(record) => {
                    let crossing = record_crossing_tokens(record);
                    let record = record_tokens(fragment, slots);
                    quote! {
                        #record
                        #crossing
                    }
                }
                _ => record_tokens(fragment, slots),
            })
            .collect(),
        Err(reason) => unsupported_tokens(name, reason),
    }
}

pub(crate) type Fragments = Vec<(SourceFragment, Vec<boltffi_scan::SlotSource>)>;

pub(crate) fn fragments(
    item: &syn::Item,
    capture: &Capture,
    error: bool,
) -> Result<Fragments, String> {
    let failed = |error: boltffi_scan::ScanError| error.to_string();
    if let (Some(declaration), Capture::Class(marker_args)) = (ClassDeclaration::of(item), capture)
    {
        return capture_class(declaration, marker_args.clone())
            .map(|captured| vec![(SourceFragment::Class(captured.def), captured.slots)])
            .map_err(failed);
    }
    match item {
        syn::Item::Struct(item) if error => capture_error_struct(item)
            .map(|captured| vec![(SourceFragment::Record(captured.def), captured.slots)])
            .map_err(failed),
        syn::Item::Enum(item) if error => capture_error_enum(item)
            .map(|captured| vec![(SourceFragment::Enum(captured.def), captured.slots)])
            .map_err(failed),
        syn::Item::Struct(item) => capture_struct(item)
            .map(|captured| vec![(SourceFragment::Record(captured.def), captured.slots)])
            .map_err(failed),
        syn::Item::Enum(item) => capture_enum(item)
            .map(|captured| vec![(SourceFragment::Enum(captured.def), captured.slots)])
            .map_err(failed),
        syn::Item::Fn(item) => capture_function(item)
            .map(|captured| vec![(SourceFragment::Function(captured.def), captured.slots)])
            .map_err(failed),
        syn::Item::Trait(item) => capture_trait(item)
            .map(|captured| vec![(SourceFragment::Trait(captured.def), captured.slots)])
            .map_err(failed),
        syn::Item::Const(item) => capture_constant(item)
            .map(|captured| vec![(SourceFragment::Constant(captured.def), captured.slots)])
            .map_err(failed),
        syn::Item::Impl(item) => {
            let captured = match capture {
                Capture::ClassMethods => capture_class_methods(item),
                _ => capture_methods(item),
            }
            .map_err(failed)?;
            Ok(vec![(
                SourceFragment::Methods {
                    target: captured.target,
                    spelling: captured.spelling,
                    methods: captured.methods,
                    constants: captured.constants,
                    streams: captured.streams,
                    doc: captured.doc,
                },
                captured.slots,
            )])
        }
        _ => Ok(Vec::new()),
    }
}

pub(crate) fn interned_string_pool_tokens(captured: &Result<Fragments, String>) -> TokenStream {
    if proc_macro_crate::crate_name("boltffi").is_err() {
        return TokenStream::new();
    }
    let pool = captured
        .iter()
        .flatten()
        .find_map(|(fragment, _)| match fragment {
            SourceFragment::InternedStringPool { id, .. } => id
                .strip_prefix(boltffi_binding::SELF_ID)?
                .strip_prefix("::"),
            _ => None,
        });
    let identity = pool.map(|pool| local_identity_tokens(&format_ident!("{}", pool), pool));
    let frames = frames(captured, "interned_string_pool");
    quote! {
        #identity
        #frames
    }
}

pub(crate) fn unsupported_tokens(name: &str, reason: &str) -> TokenStream {
    record_tokens(
        &SourceFragment::Unsupported {
            name: name.to_owned(),
            reason: reason.to_owned(),
        },
        &[],
    )
}

pub(crate) fn scaffolding_tokens() -> TokenStream {
    let facade = facade();
    let linkage = match std::env::var("CARGO_CRATE_NAME") {
        Ok(crate_name) => {
            let anchor = format_ident!("{}", boltffi_binding::linkage_anchor(&crate_name));
            quote! {
                #facade::__private::source_record! {
                    const _: () = {
                        #[unsafe(no_mangle)]
                        pub extern "C" fn #anchor() {}
                    };
                }
            }
        }
        Err(_) => quote! {
            ::core::compile_error!("BoltFFI: `CARGO_CRATE_NAME` is not set");
        },
    };
    quote! {
        #[doc(hidden)]
        pub enum __BoltffiTag {}
        #[doc(hidden)]
        pub struct __BoltffiCustom<ReprHome: ?::core::marker::Sized>(
            ::core::marker::PhantomData<ReprHome>,
        );
        #linkage
    }
}

fn record_crossing_tokens(record: &RecordDef) -> TokenStream {
    let facade = facade();
    let fields = match record_fields(record) {
        Ok(fields) => fields,
        Err(error) => return unsupported_tokens(record.id.as_str(), &error.to_string()),
    };
    let repr = record_repr(record);
    let id = record.id.as_str();
    let crossing = quote! { #facade::__private::crossing };
    frame_tokens(
        quote! {
            (&#facade::__private::capture::DescBuf::record_crossing(
                #id,
                #crossing::MemoryLayout::of(#repr, #fields),
            ))
                .as_bytes()
        },
        &[],
    )
}

fn record_tokens(fragment: &SourceFragment, slots: &[boltffi_scan::SlotSource]) -> TokenStream {
    let Ok(json) = serde_json::to_vec(fragment) else {
        return TokenStream::new();
    };
    let json = Literal::byte_string(&json);
    frame_tokens(quote! { #json }, slots)
}

fn frame_tokens(json: TokenStream, slots: &[boltffi_scan::SlotSource]) -> TokenStream {
    let facade = facade();
    let prefixed = |value: String| {
        let mut bytes = (value.len() as u16).to_le_bytes().to_vec();
        bytes.extend(value.into_bytes());
        (Literal::byte_string(&bytes), bytes.len())
    };
    let (package, package_len) = prefixed(std::env::var("CARGO_PKG_NAME").unwrap_or_default());
    let (version, version_len) = prefixed(std::env::var("CARGO_PKG_VERSION").unwrap_or_default());
    let slot_count = slots.len() as u16;
    let descs = slots
        .iter()
        .enumerate()
        .map(|(index, source)| {
            let ident = format_ident!("SLOT_{index}");
            let desc = match source {
                boltffi_scan::SlotSource::Type(ty) => quote! {
                    <#ty as #facade::__private::capture::TypeDesc<_>>::DESC
                },
                boltffi_scan::SlotSource::TraitValue(path) => quote! {
                    #facade::__private::capture::trait_desc(&#path)
                },
            };
            quote! {
                const #ident: &[u8] = (&#desc).as_bytes();
            }
        })
        .collect::<Vec<_>>();
    let slot_fields = (0..slots.len())
        .map(|index| {
            let len = format_ident!("slot_{index}_len");
            let bytes = format_ident!("slot_{index}");
            let source = format_ident!("SLOT_{index}");
            quote! { #len: [u8; 2], #bytes: [u8; #source.len()], }
        })
        .collect::<Vec<_>>();
    let slot_values = (0..slots.len())
        .map(|index| {
            let len = format_ident!("slot_{index}_len");
            let bytes = format_ident!("slot_{index}");
            let source = format_ident!("SLOT_{index}");
            quote! {
                #len: (#source.len() as u16).to_le_bytes(),
                #bytes: *#source.first_chunk().unwrap(),
            }
        })
        .collect::<Vec<_>>();

    let record = quote! {
        #[allow(deprecated)]
        const _: () = {
            #(#descs)*
            const MODULE: &[u8] = ::core::module_path!().as_bytes();
            const JSON: &[u8] = #json;
            #[repr(C)]
            struct Record {
                magic: [u8; 8],
                payload: [u8; 8],
                package: [u8; #package_len],
                version: [u8; #version_len],
                module_len: [u8; 2],
                module: [u8; MODULE.len()],
                slot_count: [u8; 2],
                #(#slot_fields)*
                json_len: [u8; 4],
                json: [u8; JSON.len()],
            }
            #[cfg_attr(
                target_vendor = "apple",
                unsafe(link_section = "__DATA,__boltffisrc")
            )]
            #[cfg_attr(
                not(target_vendor = "apple"),
                unsafe(link_section = ".boltffisrc")
            )]
            #[used]
            static RECORD: Record = Record {
                magic: #facade::__private::capture::SOURCE_RECORD_MAGIC,
                payload: ((::core::mem::size_of::<Record>() - 16) as u64).to_le_bytes(),
                package: *#package,
                version: *#version,
                module_len: (MODULE.len() as u16).to_le_bytes(),
                module: *MODULE.first_chunk().unwrap(),
                slot_count: #slot_count.to_le_bytes(),
                #(#slot_values)*
                json_len: (JSON.len() as u32).to_le_bytes(),
                json: *JSON.first_chunk().unwrap(),
            };
        };
    };
    quote! {
        #facade::__private::source_record! { #record }
    }
}

pub(crate) fn custom_ffi_tokens(
    item: &TokenStream,
    captured: &Result<Fragments, String>,
) -> TokenStream {
    let Ok(item) = syn::parse2::<syn::ItemImpl>(item.clone()) else {
        return unsupported_tokens("custom_ffi", "custom_ffi impl did not parse");
    };
    let self_ty = &*item.self_ty;
    let name = type_leaf_name(self_ty).unwrap_or_else(|| "custom_ffi".to_owned());
    let identity = local_identity_tokens(self_ty, &name);
    let frames = frames(captured, &name);
    quote! {
        #identity
        #frames
    }
}

pub(crate) fn custom_type_tokens(
    item: &TokenStream,
    captured: &Result<Fragments, String>,
) -> TokenStream {
    let Ok(spec) = crate::custom::r#type::parse_spec(item.clone().into()) else {
        return unsupported_tokens("custom_type!", "custom_type! spec did not parse");
    };
    let remote = &spec.remote;
    let name = spec.name.to_string();
    let facade = facade();
    let frames = frames(captured, &name);
    quote! {
        #[allow(deprecated)]
        const _: () = {
            impl #facade::__private::capture::TypeInfo<crate::__BoltffiTag> for #remote {
                const MODULE: &'static str = ::core::module_path!();
                const NAME: &'static str = #name;
            }

            impl #facade::__private::capture::TypeDesc<crate::__BoltffiTag> for #remote {
                const DESC: #facade::__private::capture::DescBuf =
                    #facade::__private::capture::DescBuf::declared(::core::module_path!(), #name);
            }
        };
        #frames
    }
}

pub(crate) fn trait_identity_tokens(item: &syn::ItemTrait) -> TokenStream {
    let vis = &item.vis;
    let ident = &item.ident;
    let marker = trait_marker(ident);
    let name = ident.to_string();
    let facade = facade();
    quote! {
        #[doc(hidden)]
        #[allow(non_camel_case_types)]
        #[derive(Clone, Copy)]
        #vis struct #marker;

        impl #facade::__private::capture::TraitDesc for #marker {
            const DESC: #facade::__private::capture::DescBuf =
                #facade::__private::capture::DescBuf::declared(::core::module_path!(), #name);
        }

        #[doc(hidden)]
        #[allow(non_upper_case_globals)]
        #vis const #ident: #marker = #marker;
    }
}

pub(crate) fn trait_marker(trait_ident: &syn::Ident) -> syn::Ident {
    format_ident!("__BoltffiTrait{}", trait_ident)
}

fn local_identity_tokens<T: quote::ToTokens>(self_ty: &T, name: &str) -> TokenStream {
    let facade = facade();
    let module = quote! {
        <#self_ty as #facade::__private::capture::TypeInfo<#self_ty>>::MODULE
    };
    let named = quote! {
        <#self_ty as #facade::__private::capture::TypeInfo<#self_ty>>::NAME
    };
    let desc = quote! {
        #facade::__private::capture::DescBuf::declared(#module, #named)
    };
    quote! {
        #[allow(deprecated)]
        const _: () = {
            impl<__BoltffiAnyTag> #facade::__private::capture::TypeInfo<__BoltffiAnyTag> for #self_ty {
                const MODULE: &'static str = ::core::module_path!();
                const NAME: &'static str = #name;
            }

            impl #facade::__private::capture::TypeDesc<#self_ty> for #self_ty {
                const DESC: #facade::__private::capture::DescBuf = #desc;
            }
        };
    }
}

fn class_identity_tokens<T: quote::ToTokens>(self_ty: &T) -> TokenStream {
    let facade = facade();
    quote! {
        #[allow(deprecated)]
        const _: () = {
            impl<__BoltffiAnyTag> #facade::__private::capture::ClassDesc<__BoltffiAnyTag> for #self_ty {
                const DESC: #facade::__private::capture::DescBuf =
                    <#self_ty as #facade::__private::capture::TypeDesc<#self_ty>>::DESC;
            }
        };
    }
}

fn exported_class_tokens(self_ty: &syn::Type) -> TokenStream {
    let facade = facade();
    quote! {
        #[allow(deprecated)]
        const _: fn() = || {
            fn exported<Class: ?::core::marker::Sized + #facade::__private::capture::ClassDesc<()>>() {}
            exported::<#self_ty>();
        };
    }
}

fn type_leaf_name(ty: &syn::Type) -> Option<String> {
    match ty {
        syn::Type::Path(path) => path
            .path
            .segments
            .last()
            .map(|segment| segment.ident.to_string()),
        _ => None,
    }
}

#[cfg(test)]
pub(crate) fn with_trait_identities(code: TokenStream) -> TokenStream {
    let identities = syn::parse2::<syn::File>(code.clone())
        .map(|file| {
            file.items
                .iter()
                .filter_map(|item| match item {
                    syn::Item::Trait(item) => Some(trait_identity_tokens(item)),
                    _ => None,
                })
                .collect::<TokenStream>()
        })
        .unwrap_or_default();
    quote! {
        #code
        #identities
    }
}
