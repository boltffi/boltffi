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
    misplaced(STREAM_PLACEMENT, item)
}

const STREAM_PLACEMENT: &str = "`#[ffi_stream]` goes on a method of an `#[export] impl` block";

const DEFAULT_PLACEMENT: &str =
    "`#[boltffi::default]` goes on a parameter or on a field of a `#[data]` type";

/// Refuses a helper attribute that expanded on its own, so no BoltFFI marker read it.
fn misplaced(message: &str, item: TokenStream) -> TokenStream {
    let error = syn::Error::new(proc_macro2::Span::call_site(), message).to_compile_error();
    let item = proc_macro2::TokenStream::from(item);
    quote! { #error #item }.into()
}

/// Errors for `#[ffi_stream]` and `#[boltffi::default]` on `item` itself, where the marker
/// that expands first would drop them unread.
fn misplaced_helpers(item: &syn::Item) -> proc_macro2::TokenStream {
    let attrs = match item {
        syn::Item::Const(item) => &item.attrs,
        syn::Item::Enum(item) => &item.attrs,
        syn::Item::Fn(item) => &item.attrs,
        syn::Item::Impl(item) => &item.attrs,
        syn::Item::Struct(item) => &item.attrs,
        syn::Item::Trait(item) => &item.attrs,
        _ => return proc_macro2::TokenStream::new(),
    };
    attrs
        .iter()
        .filter(|attr| is_boltffi_helper_attr(attr))
        .filter_map(
            |attr| match attr.path().segments.last()?.ident.to_string().as_str() {
                "ffi_stream" => Some(syn::Error::new_spanned(attr, STREAM_PLACEMENT)),
                "default" => Some(syn::Error::new_spanned(attr, DEFAULT_PLACEMENT)),
                _ => None,
            },
        )
        .map(|error| error.to_compile_error())
        .collect()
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
    let parsed = syn::parse::<syn::Item>(item.clone()).ok();
    if attribute.to_string().trim() == "impl" {
        return invocation(invocation::Kind::DataImpl, attribute, item);
    }
    match parsed {
        Some(syn::Item::Impl(_)) => {
            let message = "`#[data]` on an `impl` block is written `#[data(impl)]`";
            let error = match attribute.is_empty() {
                true => syn::Error::new(proc_macro2::Span::call_site(), message),
                false => {
                    syn::Error::new_spanned(proc_macro2::TokenStream::from(attribute), message)
                }
            }
            .to_compile_error();
            let expanded = proc_macro2::TokenStream::from(invocation(
                invocation::Kind::DataImpl,
                quote!(impl).into(),
                item,
            ));
            quote! { #error #expanded }.into()
        }
        Some(mut parsed) => refuse_item(invocation::Kind::Data, &parsed, &item)
            .or_else(|| refuse_second_marker(invocation::Kind::Data, &attribute, &mut parsed))
            .unwrap_or_else(|| match attribute.is_empty() {
                true => invocation(invocation::Kind::Data, attribute, item),
                false => refuse_arguments(
                    invocation::Kind::Data,
                    proc_macro2::TokenStream::from(attribute),
                    TokenStream::new(),
                    item,
                    "`#[data]` takes no arguments; `#[data(impl)]` goes on a record's `impl` block",
                ),
            }),
        None => invocation(invocation::Kind::Data, attribute, item),
    }
}

fn refuse_arguments(
    kind: invocation::Kind,
    arguments: impl ToTokens,
    kept: TokenStream,
    item: TokenStream,
    message: impl std::fmt::Display,
) -> TokenStream {
    let error = syn::Error::new_spanned(arguments, message).to_compile_error();
    let expanded = proc_macro2::TokenStream::from(invocation(kind, kept, item));
    quote! { #error #expanded }.into()
}

fn unknown_class_argument(attribute: &TokenStream) -> Option<proc_macro2::TokenStream> {
    let attribute = proc_macro2::TokenStream::from(attribute.clone());
    let parser = syn::punctuated::Punctuated::<syn::Ident, syn::Token![,]>::parse_terminated;
    match syn::parse::Parser::parse2(parser, attribute.clone()) {
        Ok(arguments) => arguments
            .into_iter()
            .find(|argument| {
                !boltffi_scan::CLASS_EXPORT_ARGUMENTS
                    .iter()
                    .any(|known| argument == known)
            })
            .map(|argument| argument.to_token_stream()),
        Err(_) => Some(attribute),
    }
}

fn refuse_item(
    kind: invocation::Kind,
    parsed: &syn::Item,
    item: &TokenStream,
) -> Option<TokenStream> {
    let keyword = kind.keyword();
    let misplaced = |advice: &str| {
        syn::Error::new(
            proc_macro2::Span::call_site(),
            format!("`#[{keyword}]` declares a struct or enum; {advice}"),
        )
    };
    let error = match parsed {
        syn::Item::Fn(_) => misplaced("use `#[export]` on a function"),
        syn::Item::Trait(_) => misplaced("use `#[export]` on a trait"),
        syn::Item::Const(_) => misplaced("use `#[export]` on a constant"),
        syn::Item::Union(_) => misplaced("BoltFFI can't pass a union"),
        syn::Item::Enum(enumeration) if enumeration.variants.is_empty() => syn::Error::new_spanned(
            &enumeration.ident,
            format!("a `#[{keyword}]` enum needs at least one variant"),
        ),
        _ => return None,
    }
    .to_compile_error();
    let item = proc_macro2::TokenStream::from(strip_boltffi_attrs(item.clone()));
    Some(quote! { #error #item }.into())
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
            refuse_item(invocation::Kind::Error, &parsed, &item)
                .or_else(|| refuse_second_marker(invocation::Kind::Error, &attribute, &mut parsed))
        })
        .unwrap_or_else(|| match attribute.is_empty() {
            true => invocation(invocation::Kind::Error, attribute, item),
            false => refuse_arguments(
                invocation::Kind::Error,
                proc_macro2::TokenStream::from(attribute),
                TokenStream::new(),
                item,
                "`#[error]` takes no arguments",
            ),
        })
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
        syn::Item::Const(_) | syn::Item::Fn(_) | syn::Item::Trait(_) if !attribute.is_empty() => {
            let noun = match parsed {
                syn::Item::Const(_) => "constant",
                syn::Item::Fn(_) => "function",
                _ => "callback trait",
            };
            refuse_arguments(
                invocation::Kind::Export,
                proc_macro2::TokenStream::from(attribute),
                TokenStream::new(),
                item,
                format!("`#[export]` on a {noun} takes no arguments"),
            )
        }
        syn::Item::Enum(_) | syn::Item::Struct(_) => match unknown_class_argument(&attribute) {
            Some(argument) => refuse_arguments(
                invocation::Kind::Export,
                &argument,
                quote!(single_threaded).into(),
                item,
                format!(
                    "`{argument}` is not an `#[export]` argument; a class takes `single_threaded`"
                ),
            ),
            None => invocation(invocation::Kind::Export, attribute, item),
        },
        syn::Item::Const(_) | syn::Item::Fn(_) | syn::Item::Trait(_) => {
            invocation(invocation::Kind::Export, attribute, item)
        }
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
    let misplaced = parsed.as_ref().map(misplaced_helpers).unwrap_or_default();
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
    quote!(#misplaced #emitted #identity #described).into()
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
    misplaced(DEFAULT_PLACEMENT, item)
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
