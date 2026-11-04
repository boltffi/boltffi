use proc_macro::TokenStream;
use quote::{ToTokens, quote};
use syn::{DeriveInput, parse_macro_input};

mod capture;
mod cfg_eval;
mod custom;
mod data;
mod expansion;
mod interned_string;
mod invocation;

#[proc_macro_derive(FfiType)]
pub fn derive_ffi_type(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let has_repr_c = input.attrs.iter().any(|attribute| {
        attribute.path().is_ident("repr")
            && attribute
                .parse_args::<syn::Ident>()
                .is_ok_and(|identifier| identifier == "C")
    });
    if has_repr_c {
        TokenStream::new()
    } else {
        syn::Error::new_spanned(&input, "FfiType requires #[repr(C)]")
            .to_compile_error()
            .into()
    }
}

#[proc_macro_attribute]
pub fn ffi_stream(_attribute: TokenStream, item: TokenStream) -> TokenStream {
    item
}

#[proc_macro_attribute]
pub fn custom_ffi(attribute: TokenStream, item: TokenStream) -> TokenStream {
    let crossing = syn::parse::<syn::ItemImpl>(item.clone())
        .ok()
        .and_then(|parsed| custom::convertible::tokens(&parsed))
        .unwrap_or_default();
    append_capture(
        invocation(invocation::Kind::CustomFfi, attribute, item),
        crossing,
    )
}

#[proc_macro]
pub fn custom_type(item: TokenStream) -> TokenStream {
    let described = described(
        invocation::Kind::CustomType,
        proc_macro2::TokenStream::new(),
        item.clone().into(),
    );
    append_capture(custom::r#type::custom_type_impl(item), described)
}

#[proc_macro]
pub fn interned_string_pool(item: TokenStream) -> TokenStream {
    let described = described(
        invocation::Kind::Pool,
        proc_macro2::TokenStream::new(),
        item.clone().into(),
    );
    append_capture(interned_string::interned_string_pool_impl(item), described)
}

#[proc_macro_attribute]
pub fn data(attribute: TokenStream, item: TokenStream) -> TokenStream {
    if attribute.to_string().trim() == "impl" {
        return invocation(invocation::Kind::DataImpl, attribute, item);
    }
    syn::parse::<syn::Item>(item.clone())
        .ok()
        .and_then(|mut parsed| {
            refuse_second_marker(invocation::Kind::Data, &attribute, &mut parsed)
        })
        .unwrap_or_else(|| invocation(invocation::Kind::Data, attribute, item))
}

const TYPE_MARKERS: [&str; 3] = ["data", "error", "export"];

fn refuse_second_marker(
    kind: invocation::Kind,
    attribute: &TokenStream,
    item: &mut syn::Item,
) -> Option<TokenStream> {
    let own = match kind {
        invocation::Kind::Data => "data",
        invocation::Kind::Error => "error",
        _ => "export",
    };
    let (noun, attrs) = match item {
        syn::Item::Struct(item) => ("struct", &mut item.attrs),
        syn::Item::Enum(item) => ("enum", &mut item.attrs),
        _ => return None,
    };
    let position = attrs
        .iter()
        .position(|attr| type_marker(attr).is_some_and(|marker| marker != own))?;
    let other = type_marker(&attrs[position])?;
    let marker = attrs.remove(position);
    let role = |marker: &str| match (marker, noun) {
        ("data", "struct") => "a `#[data]` record".to_owned(),
        ("data", _) => "a `#[data]` enum".to_owned(),
        ("error", _) => format!("an `#[error]` {noun}"),
        _ => "an `#[export]` class".to_owned(),
    };
    let rank = |marker: &str| TYPE_MARKERS.iter().position(|name| *name == marker);
    let (first, second) = match rank(own) < rank(other) {
        true => (own, other),
        false => (other, own),
    };
    let article = match noun {
        "enum" => "an",
        _ => "a",
    };
    let error = syn::Error::new_spanned(
        marker,
        format!(
            "{article} {noun} is either {} or {}, not both",
            role(first),
            role(second)
        ),
    )
    .to_compile_error();
    let expanded = proc_macro2::TokenStream::from(invocation(
        kind,
        attribute.clone(),
        item.to_token_stream().into(),
    ));
    Some(quote! { #error #expanded }.into())
}

fn type_marker(attr: &syn::Attribute) -> Option<&'static str> {
    let path = attr.path();
    if !is_boltffi_helper_path(path) {
        return None;
    }
    let ident = &path.segments.last()?.ident;
    let message = path.get_ident().is_some() && matches!(attr.meta, syn::Meta::List(_));
    TYPE_MARKERS
        .into_iter()
        .find(|marker| ident == marker && !(message && *marker == "error"))
}

#[proc_macro_attribute]
pub fn error(attribute: TokenStream, item: TokenStream) -> TokenStream {
    syn::parse::<syn::Item>(item.clone())
        .ok()
        .and_then(|mut parsed| {
            refuse_second_marker(invocation::Kind::Error, &attribute, &mut parsed)
        })
        .unwrap_or_else(|| invocation(invocation::Kind::Error, attribute, item))
}

#[proc_macro_attribute]
pub fn export(attribute: TokenStream, item: TokenStream) -> TokenStream {
    let mut parsed = match syn::parse::<syn::Item>(item.clone()) {
        Ok(parsed) => parsed,
        Err(error) => return error.to_compile_error().into(),
    };
    if let Some(refused) = refuse_second_marker(invocation::Kind::Export, &attribute, &mut parsed) {
        return refused;
    }
    match parsed {
        syn::Item::Impl(block) if !attribute.is_empty() => {
            let attribute = proc_macro2::TokenStream::from(attribute);
            let name = match &*block.self_ty {
                syn::Type::Path(path) => path
                    .path
                    .segments
                    .last()
                    .map(|segment| segment.ident.to_string()),
                _ => None,
            }
            .unwrap_or_else(|| block.self_ty.to_token_stream().to_string());
            let advice = match syn::parse2::<syn::Ident>(attribute.clone()) {
                Ok(argument) if argument == "single_threaded" => format!(
                    "; write `#[export(single_threaded)]` on `{name}`, which declares the class"
                ),
                Ok(argument) if argument == "methods" => format!(
                    "; every `#[export] impl` adds methods to the class that `#[export]` on \
                     `{name}` declares"
                ),
                _ => String::new(),
            };
            syn::Error::new_spanned(
                &attribute,
                format!("`#[export] impl` takes no arguments{advice}"),
            )
            .to_compile_error()
            .into()
        }
        syn::Item::Impl(_) => invocation(invocation::Kind::ExportMethods, attribute, item),
        syn::Item::Const(_)
        | syn::Item::Enum(_)
        | syn::Item::Fn(_)
        | syn::Item::Struct(_)
        | syn::Item::Trait(_) => invocation(invocation::Kind::Export, attribute, item),
        item => syn::Error::new_spanned(
            item,
            "export can only be applied to const, enum, fn, impl, struct, or trait",
        )
        .to_compile_error()
        .into(),
    }
}

#[doc(hidden)]
#[proc_macro_derive(CfgEval, attributes(boltffi_cfg_eval))]
pub fn cfg_eval(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    match cfg_eval::evaluate(input) {
        Ok(evaluated) => {
            let item = &evaluated.item;
            let item = quote!(#item);
            described(evaluated.kind, evaluated.attribute, item).into()
        }
        Err(error) => error.to_compile_error().into(),
    }
}

fn invocation(kind: invocation::Kind, attribute: TokenStream, item: TokenStream) -> TokenStream {
    let parsed = syn::parse::<syn::Item>(item.clone()).ok();
    let emitted = match kind {
        invocation::Kind::Data | invocation::Kind::Error => {
            strip_boltffi_attrs(data::repr::materialize(item.clone()))
        }
        _ => strip_boltffi_attrs(item.clone()),
    };
    let emitted = proc_macro2::TokenStream::from(emitted);
    let identity = match &parsed {
        Some(syn::Item::Trait(item)) => capture::trait_identity_tokens(item),
        _ => proc_macro2::TokenStream::new(),
    };
    let attribute = proc_macro2::TokenStream::from(attribute);
    let described = match &parsed {
        Some(parsed) if cfg_eval::is_conditional(parsed) => {
            cfg_eval::defer(kind, attribute, item.into(), parsed)
        }
        _ => described(kind, attribute, item.into()),
    };
    quote!(#emitted #identity #described).into()
}

fn described(
    kind: invocation::Kind,
    attribute: proc_macro2::TokenStream,
    item: proc_macro2::TokenStream,
) -> proc_macro2::TokenStream {
    let captured = invocation::fragments(kind, &attribute, &item);
    let frames = match kind {
        invocation::Kind::Data
        | invocation::Kind::Error
        | invocation::Kind::Export
        | invocation::Kind::DataImpl
        | invocation::Kind::ExportMethods => {
            capture::item_tokens(&item, kind.capture(&attribute), &captured)
        }
        invocation::Kind::CustomFfi => capture::custom_ffi_tokens(&item, &captured),
        invocation::Kind::CustomType => capture::custom_type_tokens(&item, &captured),
        invocation::Kind::Pool => capture::interned_string_pool_tokens(&captured),
    };
    let invoked = invocation::start(kind, item, &captured);
    quote!(#frames #invoked)
}

#[doc(hidden)]
#[proc_macro]
pub fn builtin_crossings(root: TokenStream) -> TokenStream {
    expansion::crossing::builtin_impls(&root.into()).into()
}

#[proc_macro]
pub fn scaffolding(item: TokenStream) -> TokenStream {
    if !item.is_empty() {
        return syn::Error::new(
            proc_macro2::Span::call_site(),
            "boltffi::scaffolding! takes no arguments",
        )
        .to_compile_error()
        .into();
    }
    capture::scaffolding_tokens().into()
}

fn append_capture(expanded: TokenStream, captured: proc_macro2::TokenStream) -> TokenStream {
    let expanded = proc_macro2::TokenStream::from(expanded);
    quote!(#expanded #captured).into()
}

#[proc_macro_attribute]
pub fn skip(_attribute: TokenStream, item: TokenStream) -> TokenStream {
    item
}

#[proc_macro_attribute]
pub fn name(_attribute: TokenStream, item: TokenStream) -> TokenStream {
    item
}

#[proc_macro_attribute]
pub fn default(_attribute: TokenStream, item: TokenStream) -> TokenStream {
    item
}

fn strip_boltffi_attrs(item: TokenStream) -> TokenStream {
    let Ok(mut item) = syn::parse::<syn::Item>(item.clone()) else {
        return item;
    };
    strip_item_attrs(&mut item);
    TokenStream::from(quote!(#item))
}

fn strip_item_attrs(item: &mut syn::Item) {
    match item {
        syn::Item::Const(item) => strip_attrs(&mut item.attrs),
        syn::Item::Enum(item) => {
            strip_attrs(&mut item.attrs);
            item.variants.iter_mut().for_each(|variant| {
                strip_attrs(&mut variant.attrs);
                strip_fields_attrs(&mut variant.fields);
            });
        }
        syn::Item::Fn(item) => {
            strip_attrs(&mut item.attrs);
            strip_signature_attrs(&mut item.sig);
        }
        syn::Item::Impl(item) => {
            strip_attrs(&mut item.attrs);
            item.items.iter_mut().for_each(strip_impl_item_attrs);
        }
        syn::Item::Struct(item) => {
            strip_attrs(&mut item.attrs);
            strip_fields_attrs(&mut item.fields);
        }
        syn::Item::Trait(item) => {
            strip_attrs(&mut item.attrs);
            item.items.iter_mut().for_each(strip_trait_item_attrs);
        }
        _ => {}
    }
}

fn strip_fields_attrs(fields: &mut syn::Fields) {
    match fields {
        syn::Fields::Named(fields) => fields
            .named
            .iter_mut()
            .for_each(|field| strip_attrs(&mut field.attrs)),
        syn::Fields::Unnamed(fields) => fields
            .unnamed
            .iter_mut()
            .for_each(|field| strip_attrs(&mut field.attrs)),
        syn::Fields::Unit => {}
    }
}

fn strip_impl_item_attrs(item: &mut syn::ImplItem) {
    match item {
        syn::ImplItem::Const(item) => strip_attrs(&mut item.attrs),
        syn::ImplItem::Fn(item) => {
            strip_attrs(&mut item.attrs);
            strip_signature_attrs(&mut item.sig);
        }
        syn::ImplItem::Type(item) => strip_attrs(&mut item.attrs),
        _ => {}
    }
}

fn strip_trait_item_attrs(item: &mut syn::TraitItem) {
    match item {
        syn::TraitItem::Const(item) => strip_attrs(&mut item.attrs),
        syn::TraitItem::Fn(item) => {
            strip_attrs(&mut item.attrs);
            strip_signature_attrs(&mut item.sig);
        }
        syn::TraitItem::Type(item) => strip_attrs(&mut item.attrs),
        _ => {}
    }
}

fn strip_signature_attrs(signature: &mut syn::Signature) {
    signature.inputs.iter_mut().for_each(|input| match input {
        syn::FnArg::Receiver(receiver) => strip_attrs(&mut receiver.attrs),
        syn::FnArg::Typed(argument) => strip_attrs(&mut argument.attrs),
    });
}

fn strip_attrs(attributes: &mut Vec<syn::Attribute>) {
    attributes.retain(|attribute| !is_boltffi_helper_attr(attribute));
}

fn is_boltffi_helper_attr(attribute: &syn::Attribute) -> bool {
    let path = attribute.path();
    if !is_boltffi_helper_path(path) {
        return false;
    }
    match path.segments.last().map(|segment| &segment.ident) {
        Some(identifier)
            if identifier == "skip" || identifier == "name" || identifier == "ffi_stream" =>
        {
            true
        }
        Some(identifier) if identifier == "default" => {
            path.segments.len() == 2 || matches!(attribute.meta, syn::Meta::List(_))
        }
        _ => false,
    }
}

fn is_boltffi_helper_path(path: &syn::Path) -> bool {
    match path.segments.len() {
        1 => true,
        2 => path
            .segments
            .first()
            .is_some_and(|segment| segment.ident == "boltffi"),
        _ => false,
    }
}
