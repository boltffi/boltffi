use boltffi_ast::SourceName;
use boltffi_binding::{CallbackLocalFunction, NativeSymbol};
use proc_macro2::Span;
use quote::format_ident;
use syn::{Ident, parse_str};

use crate::expansion::error::Error;

pub fn symbol(symbol: &NativeSymbol) -> Ident {
    format_ident!("{}", symbol.name().as_str())
}

pub fn source(name: &SourceName, mismatch: &'static str) -> Result<Ident, Error> {
    parse_str(name.spelling()).map_err(|_| Error::SourceSyntaxMismatch(mismatch))
}

pub fn spelled(spelling: &str) -> Result<Ident, Error> {
    parse_str(spelling)
        .map_err(|_| Error::SourceSyntaxMismatch("generated identifier is not a Rust identifier"))
}

pub fn function(function: &CallbackLocalFunction) -> Result<Ident, Error> {
    function
        .segments()
        .last()
        .ok_or(Error::SourceSyntaxMismatch(
            "callback local function path is empty",
        ))
        .and_then(|segment| spelled(segment.as_str()))
}

pub fn local(role: &str, span: Span) -> Ident {
    Ident::new(&format!("__boltffi_{role}"), span)
}

pub fn derived(base: &Ident, role: &str) -> Ident {
    let base_text = base.to_string();
    let stem = base_text.strip_prefix("__boltffi_").unwrap_or(&base_text);
    Ident::new(&format!("__boltffi_{stem}_{role}"), base.span())
}

pub fn parameter(base: &Ident, role: &str) -> Ident {
    let base_text = base.to_string();
    let unraw = base_text.strip_prefix("r#").unwrap_or(&base_text);
    let stem = unraw.trim_start_matches('_');
    let leading_underscores = &unraw[..unraw.len() - stem.len()];
    Ident::new(
        &format!("{leading_underscores}__boltffi_{stem}_{role}"),
        Span::mixed_site().located_at(base.span()),
    )
}

pub fn indexed(prefix: &str, index: usize) -> Ident {
    format_ident!("__boltffi_{prefix}{index}")
}
