use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};

use boltffi_ast::{BuiltinType, EnumId, PackageInfo, RecordId, SourceContract};
use boltffi_binding::{
    MethodsTarget, Native, RawSourceRecord, SELF_ID, SourceFragment, Wasm32, aggregate_signature,
    lower_invocation,
};
use boltffi_scan::SlotSource;
use proc_macro2::{Group, Ident, Span, TokenStream, TokenTree};
use quote::{ToTokens, format_ident, quote, quote_spanned};

use crate::capture::{self, Capture, Fragments};
use crate::expansion::{
    contract::Expansion,
    error::Error,
    expander::{ExpandedSurface, Expander},
    location,
};

pub static NUMBERING: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Kind {
    Data,
    Error,
    Export,
    ExportMethods,
    DataImpl,
    CustomFfi,
    CustomType,
    Pool,
}

impl Kind {
    pub const fn keyword(self) -> &'static str {
        match self {
            Self::Data => "data",
            Self::Error => "error",
            Self::Export => "export",
            Self::ExportMethods => "export_methods",
            Self::DataImpl => "data_impl",
            Self::CustomFfi => "custom_ffi",
            Self::CustomType => "custom_type",
            Self::Pool => "pool",
        }
    }

    pub fn parse(keyword: &str) -> Option<Self> {
        [
            Self::Data,
            Self::Error,
            Self::Export,
            Self::ExportMethods,
            Self::DataImpl,
            Self::CustomFfi,
            Self::CustomType,
            Self::Pool,
        ]
        .into_iter()
        .find(|kind| kind.keyword() == keyword)
    }

    pub fn capture(self, attribute: &TokenStream) -> Capture {
        match self {
            Self::Export => Capture::Class(attribute.clone()),
            Self::DataImpl => Capture::Methods,
            Self::ExportMethods => Capture::ClassMethods,
            _ => Capture::Item,
        }
    }

    const fn methods_target(self) -> Option<MethodsTarget> {
        match self {
            Self::ExportMethods => Some(MethodsTarget::Class),
            Self::DataImpl => Some(MethodsTarget::Data),
            _ => None,
        }
    }

    const fn expands(self) -> bool {
        !matches!(self, Self::CustomFfi | Self::CustomType | Self::Pool)
    }
}

const SOURCE_RECORDS_ENV: &str = "BOLTFFI_SOURCE_RECORDS";

#[derive(Clone, Copy, Eq, PartialEq)]
enum Build {
    SourceRecords,
    Wrappers,
}

impl Build {
    fn current() -> Self {
        match std::env::var_os(SOURCE_RECORDS_ENV) {
            Some(value) if value == "1" => Self::SourceRecords,
            _ => Self::Wrappers,
        }
    }
}

pub fn start(
    kind: Kind,
    item: TokenStream,
    captured: &Result<Fragments, syn::Error>,
) -> TokenStream {
    let parsed = syn::parse2::<syn::Item>(item.clone()).ok();
    let declared = declared_name(kind, parsed.as_ref(), &item);
    if let Some(name) = declared.as_ref().filter(|name| is_builtin_name(name)) {
        return syn::Error::new(
            name.span(),
            format!(
                "BoltFFI: a declared type named `{name}` shadows the builtin `{name}`, which every \
                 signature spelling `{name}` crosses as; rename the type"
            ),
        )
        .to_compile_error();
    }
    let scaffolded = (kind != Kind::Pool).then(|| {
        quote! {
            const _: ::core::marker::PhantomData<crate::BoltffiScaffolding> = ::core::marker::PhantomData;
        }
    });
    let unique = declared.as_ref().map(unique_name_marker);
    if Build::current() == Build::SourceRecords {
        let codecs = match kind {
            Kind::Data | Kind::Error => records_build_codecs(&item),
            _ => TokenStream::new(),
        };
        return quote! {
            #scaffolded
            #unique
            #codecs
        };
    }
    let expanded = match (kind.expands(), captured) {
        (_, Err(error)) => error.to_compile_error(),
        (true, Ok(fragments)) => expand(kind, fragments, parsed.as_ref())
            .unwrap_or_else(|message| compile_error(&message)),
        (false, Ok(_)) => TokenStream::new(),
    };
    quote! {
        #scaffolded
        #unique
        #expanded
    }
}

pub fn fragments(
    kind: Kind,
    attribute: &TokenStream,
    item: &TokenStream,
) -> Result<Fragments, syn::Error> {
    match kind {
        Kind::Pool => boltffi_scan::capture_interned_string_pool(item.clone())
            .map(|pool| {
                vec![(
                    SourceFragment::InternedStringPool {
                        id: format!("{SELF_ID}::{}", pool.name),
                        values: pool.values,
                    },
                    Vec::new(),
                )]
            })
            .map_err(|error| refusal(&error)),
        Kind::CustomType => boltffi_scan::capture_custom(item.clone())
            .map(|captured| vec![(SourceFragment::Custom(captured.def), captured.slots)])
            .map_err(|error| refusal(&error)),
        Kind::CustomFfi => {
            let item = syn::parse2::<syn::ItemImpl>(item.clone()).map_err(prefixed)?;
            boltffi_scan::capture_custom_ffi(&item)
                .map(|captured| vec![(SourceFragment::Custom(captured.def), captured.slots)])
                .map_err(|error| refusal(&error))
        }
        _ => {
            let parsed = syn::parse2::<syn::Item>(item.clone()).map_err(prefixed)?;
            capture::fragments(&parsed, &kind.capture(attribute), kind == Kind::Error)
                .map_err(|error| refusal(&error))
        }
    }
}

fn expand(
    kind: Kind,
    fragments: &Fragments,
    parsed: Option<&syn::Item>,
) -> Result<TokenStream, String> {
    let krate = crate_name()?;
    let package = PackageInfo::new(
        krate.clone(),
        std::env::var("CARGO_PKG_VERSION")
            .ok()
            .filter(|version| !version.is_empty()),
    );
    let records = fragments
        .iter()
        .map(|(fragment, slots)| {
            Ok(RawSourceRecord {
                package: package.clone(),
                module: krate.clone(),
                slots: slots
                    .iter()
                    .map(|slot| stand_in_descriptor(slot, &krate))
                    .collect(),
                json: serde_json::to_vec(fragment).map_err(|error| error.to_string())?,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let contract = aggregate_signature(&records, package, kind.methods_target())
        .map_err(|error| error.to_string())?;
    let selections = fragments
        .iter()
        .filter_map(|(fragment, slots)| {
            let id = selected_id(fragment, &krate, || {
                slots.first().map(|target| stand_in_id(target, &krate))
            })?;
            Some((id, fragment))
        })
        .flat_map(|(id, fragment)| {
            let streams = match fragment {
                SourceFragment::Methods { streams, .. } => streams.as_slice(),
                _ => &[],
            };
            let streams = streams
                .iter()
                .map(|stream| (format!("{id}::{}", stream.name.spelling()), false))
                .collect::<Vec<_>>();
            let methods = matches!(fragment, SourceFragment::Methods { .. });
            std::iter::once((id, methods)).chain(streams)
        })
        .collect::<Vec<_>>();
    let selected = selections
        .iter()
        .map(|(id, _)| id.clone())
        .collect::<Vec<_>>();
    let shallow = selections
        .iter()
        .filter(|(_, methods)| *methods)
        .map(|(id, _)| id.clone())
        .collect::<HashSet<_>>();
    let rendered = render(kind, &contract, &selected, &shallow, parsed)?;
    let data_check = parsed
        .filter(|_| kind == Kind::DataImpl)
        .map(declared_data_check)
        .unwrap_or_default();
    Ok(quote! {
        #rendered
        #data_check
    })
}

fn stand_in_descriptor(slot: &SlotSource, krate: &str) -> String {
    serde_json::json!({ "id": stand_in_id(slot, krate) }).to_string()
}

fn stand_in_id(slot: &SlotSource, krate: &str) -> String {
    let path = match slot {
        SlotSource::Type(ty) => match &**ty {
            syn::Type::Path(path) => &path.path,
            other => return format!("{krate}::{}", other.to_token_stream()),
        },
        SlotSource::TraitValue(path) => path,
    };
    let name = path
        .segments
        .last()
        .map(|segment| segment.ident.to_string())
        .unwrap_or_default();
    let owner = match (path.leading_colon, path.segments.first()) {
        (Some(_), Some(first)) if path.segments.len() > 1 => first.ident.to_string(),
        _ => krate.to_owned(),
    };
    format!("{owner}::{name}")
}

fn selected_id(
    fragment: &SourceFragment,
    krate: &str,
    target: impl FnOnce() -> Option<String>,
) -> Option<String> {
    let id = match fragment {
        SourceFragment::Record(def) => def.id.as_str(),
        SourceFragment::Enum(def) => def.id.as_str(),
        SourceFragment::Function(def) => def.id.as_str(),
        SourceFragment::Class(def) => def.id.as_str(),
        SourceFragment::Trait(def) => def.id.as_str(),
        SourceFragment::Stream(def) => def.id.as_str(),
        SourceFragment::Constant(def) => def.id.as_str(),
        SourceFragment::Custom(def) => def.id.as_str(),
        SourceFragment::Methods { .. } => return target(),
        SourceFragment::InternedStringPool { .. }
        | SourceFragment::RecordCrossing { .. }
        | SourceFragment::Unsupported { .. } => {
            return None;
        }
    };
    id.strip_prefix(SELF_ID)
        .map(|rest| format!("{krate}{rest}"))
}

fn declared_data_check(item: &syn::Item) -> TokenStream {
    let syn::Item::Impl(item) = item else {
        return TokenStream::new();
    };
    let facade = capture::facade();
    let target = &item.self_ty;
    quote! {
        #[allow(deprecated)]
        const _: fn() = || {
            fn declared<Target: #facade::__private::DeclaredData + ?Sized>() {}
            declared::<#target>();
        };
    }
}

fn records_build_codecs(item: &TokenStream) -> TokenStream {
    let Ok(item) = syn::parse2::<syn::DeriveInput>(item.clone()) else {
        return TokenStream::new();
    };
    let facade = capture::facade();
    let name = &item.ident;
    let (impl_generics, type_generics, where_clause) = item.generics.split_for_impl();
    let never_runs = quote! { ::core::unreachable!("a BoltFFI records build never runs") };
    quote! {
        #[allow(deprecated)]
        const _: () = {
            impl #impl_generics #facade::__private::wire::WireEncode for #name #type_generics
            #where_clause
            {
                fn wire_size(&self) -> usize {
                    #never_runs
                }

                fn encode_to(&self, _: &mut [u8]) -> usize {
                    #never_runs
                }
            }

            impl #impl_generics #facade::__private::wire::WireDecode for #name #type_generics
            #where_clause
            {
                fn decode_from(_: &[u8]) -> #facade::__private::wire::DecodeResult<Self> {
                    #never_runs
                }
            }
        };
    }
}

fn declared_name(kind: Kind, item: Option<&syn::Item>, tokens: &TokenStream) -> Option<syn::Ident> {
    match (kind, item) {
        (Kind::CustomType, _) => crate::custom::r#type::parse_spec(tokens.clone().into())
            .ok()
            .map(|spec| spec.name),
        (Kind::Pool, _) => syn::parse2::<crate::interned_string::PoolSpec>(tokens.clone())
            .ok()
            .map(|spec| spec.name),
        (Kind::DataImpl | Kind::ExportMethods, _) => None,
        (_, Some(syn::Item::Struct(item))) => Some(item.ident.clone()),
        (_, Some(syn::Item::Enum(item))) => Some(item.ident.clone()),
        (_, Some(syn::Item::Trait(item))) => Some(item.ident.clone()),
        (Kind::CustomFfi, Some(syn::Item::Impl(item))) => match &*item.self_ty {
            syn::Type::Path(path) => path
                .path
                .segments
                .last()
                .map(|segment| segment.ident.clone()),
            _ => None,
        },
        _ => None,
    }
}

fn unique_name_marker(name: &syn::Ident) -> TokenStream {
    let bare = name.to_string().trim_start_matches("r#").to_owned();
    let marker = format_ident!("{bare}_is_declared_twice_for_BoltFFI");
    quote! {
        #[doc(hidden)]
        #[allow(non_local_definitions)]
        #[macro_export]
        macro_rules! #marker { () => {} }
    }
}

fn is_builtin_name(name: &syn::Ident) -> bool {
    BuiltinType::ALL
        .iter()
        .any(|builtin| name == builtin.type_id())
}

fn render(
    kind: Kind,
    contract: &SourceContract,
    selected: &[String],
    shallow: &HashSet<String>,
    item: Option<&syn::Item>,
) -> Result<TokenStream, String> {
    let surfaces = render_surface::<Native>(kind, contract, selected, shallow).and_then(|native| {
        render_surface::<Wasm32>(kind, contract, selected, shallow).map(|wasm32| (native, wasm32))
    });
    let (native, wasm32) = match surfaces {
        Ok(surfaces) => surfaces,
        Err(error) => return Ok(location::compile_error(item, &error)),
    };
    let Some(module) = item.and_then(|item| invocation_module(kind, item)) else {
        return Ok(quote! {
            #[cfg(any(not(target_arch = "wasm32"), target_os = "wasi"))]
            #[allow(deprecated)]
            const _: () = {
                #native
            };
            #[cfg(all(target_arch = "wasm32", not(target_os = "wasi")))]
            #[allow(deprecated)]
            const _: () = {
                #wasm32
            };
        });
    };
    let native = one_module_deeper(native);
    let wasm32 = one_module_deeper(wasm32);
    let target = item
        .zip(shallow.iter().next())
        .and_then(|(item, target)| methods_target_import(kind, item, target));
    Ok(quote! {
        #[doc(hidden)]
        #[allow(non_snake_case, unused_imports, deprecated)]
        #[cfg(any(not(target_arch = "wasm32"), target_os = "wasi"))]
        pub mod #module {
            use super::*;
            #target
            #native
        }
        #[doc(hidden)]
        #[allow(non_snake_case, unused_imports, deprecated)]
        #[cfg(all(target_arch = "wasm32", not(target_os = "wasi")))]
        pub mod #module {
            use super::*;
            #target
            #wasm32
        }
        #[doc(hidden)]
        #[allow(unused_imports)]
        pub use #module::*;
    })
}

fn invocation_module(kind: Kind, item: &syn::Item) -> Option<syn::Ident> {
    let (family, name) = match (kind, item) {
        (Kind::Export, syn::Item::Fn(item)) => ("fn", item.sig.ident.to_string()),
        (Kind::Export, syn::Item::Const(item)) => ("const", item.ident.to_string()),
        (Kind::Export, syn::Item::Trait(item)) => ("trait", item.ident.to_string()),
        (
            Kind::Export,
            syn::Item::Struct(syn::ItemStruct { ident, .. })
            | syn::Item::Enum(syn::ItemEnum { ident, .. }),
        ) => ("class", ident.to_string()),
        (Kind::ExportMethods | Kind::DataImpl, syn::Item::Impl(item)) => {
            let syn::Type::Path(path) = &*item.self_ty else {
                return None;
            };
            ("methods", path.path.segments.last()?.ident.to_string())
        }
        _ => return None,
    };
    let name = name.trim_start_matches("r#");
    Some(match kind {
        Kind::DataImpl | Kind::ExportMethods => format_ident!(
            "__boltffi_{family}_{name}_{}",
            NUMBERING.fetch_add(1, Ordering::Relaxed)
        ),
        _ => format_ident!("__boltffi_{family}_{name}"),
    })
}

fn methods_target_import(kind: Kind, item: &syn::Item, target: &str) -> Option<TokenStream> {
    let (Kind::DataImpl | Kind::ExportMethods, syn::Item::Impl(item)) = (kind, item) else {
        return None;
    };
    let syn::Type::Path(path) = &*item.self_ty else {
        return None;
    };
    let declared = syn::parse_str::<syn::Ident>(target.rsplit("::").next()?).ok()?;
    let mut path = path.path.clone();
    if path.leading_colon.is_none()
        && path.segments.len() == 1
        && path.segments[0].ident == declared
    {
        return None;
    }
    path.segments
        .iter_mut()
        .for_each(|segment| segment.arguments = syn::PathArguments::None);
    let rooted = path.leading_colon.is_some()
        || ["crate", "self", "super"]
            .iter()
            .any(|root| path.segments[0].ident == root);
    let path = match rooted {
        true => one_module_deeper(path.to_token_stream()),
        false => quote! { super::#path },
    };
    Some(quote! { use #path as #declared; })
}

fn one_module_deeper(tokens: TokenStream) -> TokenStream {
    let tokens = tokens.into_iter().collect::<Vec<_>>();
    let token = |index: Option<usize>| index.and_then(|index| tokens.get(index));
    let path_separator = |first: Option<usize>, second: Option<usize>| {
        [token(first), token(second)]
            .iter()
            .all(|token| matches!(token, Some(TokenTree::Punct(punct)) if punct.as_char() == ':'))
    };
    tokens
        .iter()
        .enumerate()
        .map(|(index, tree)| {
            let leads_path = !path_separator(index.checked_sub(1), index.checked_sub(2))
                && path_separator(Some(index + 1), Some(index + 2));
            match tree {
                TokenTree::Ident(ident) if leads_path && ident == "self" => {
                    Ident::new("super", ident.span()).into_token_stream()
                }
                TokenTree::Ident(ident) if leads_path && ident == "super" => {
                    quote_spanned!(ident.span() => super::#ident)
                }
                TokenTree::Group(group) => {
                    let mut deeper =
                        Group::new(group.delimiter(), one_module_deeper(group.stream()));
                    deeper.set_span(group.span());
                    TokenTree::Group(deeper).into()
                }
                _ => tree.clone().into(),
            }
        })
        .collect()
}

fn render_surface<S: ExpandedSurface>(
    kind: Kind,
    contract: &SourceContract,
    selected: &[String],
    shallow: &HashSet<String>,
) -> Result<TokenStream, Error> {
    let selection = selected.iter().cloned().collect::<HashSet<_>>();
    let lowered = lower_invocation::<S>(contract, &selection, shallow)?;
    let expansion = Expansion::invocation(&lowered).with_lookup_traits(contract);
    let expander = Expander::invocation(contract, selected.iter().cloned());
    let expander = match kind {
        Kind::ExportMethods => expander.extending_classes(),
        _ => expander,
    };
    match kind {
        Kind::Data | Kind::Error => selected
            .iter()
            .map(|id| {
                let runtime = if contract
                    .records
                    .iter()
                    .any(|record| record.id.as_str() == id)
                {
                    expander.record_runtime(&RecordId::new(id.clone()), &expansion)
                } else {
                    expander.enumeration_runtime(&EnumId::new(id.clone()), &expansion)
                };
                runtime.map_err(|error| error.in_declaration(id))
            })
            .collect(),
        Kind::Export | Kind::ExportMethods | Kind::DataImpl => expander.surface(&expansion),
        Kind::CustomFfi | Kind::CustomType | Kind::Pool => Ok(TokenStream::new()),
    }
}

fn crate_name() -> Result<String, String> {
    std::env::var("CARGO_CRATE_NAME").map_err(|_| "`CARGO_CRATE_NAME` is not set".to_owned())
}

fn compile_error(message: &str) -> TokenStream {
    let message = format!("BoltFFI: {message}");
    quote_spanned! { Span::call_site() => compile_error!(#message); }
}

fn refusal(error: &boltffi_scan::ScanError) -> syn::Error {
    let message = format!("BoltFFI: {error}");
    match error.location() {
        Some(location) => syn::Error::new_spanned(location.tokens(), message),
        None => syn::Error::new(Span::call_site(), message),
    }
}

fn prefixed(error: syn::Error) -> syn::Error {
    syn::Error::new(error.span(), format!("BoltFFI: {error}"))
}
