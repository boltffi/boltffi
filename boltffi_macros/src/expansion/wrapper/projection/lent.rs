use boltffi_binding::Receive;
use proc_macro2::TokenStream;
use quote::quote;
use syn::Ident;

use crate::expansion::{error::Error, wrapper::names};

use super::crossing::{Slot, TypeCrossing};

#[derive(Default)]
pub struct Lent {
    pub items: Vec<TokenStream>,
    pub ffi_types: Vec<TokenStream>,
    pub setup: Vec<TokenStream>,
    pub arguments: Vec<TokenStream>,
}

impl Lent {
    pub fn new(ident: &Ident, crossing: &TypeCrossing, receive: Receive) -> Result<Self, Error> {
        let (crosses, slot) = match receive {
            Receive::ByValue => (crossing.by_value(), crossing.slot(Slot::OutOfRustParam)),
            Receive::ByRef => (crossing.by_ref(), crossing.slot(Slot::OutOfRustRefParam)),
            Receive::ByMutRef => {
                return Err(Error::UnsupportedExpansion(
                    "mutable borrowed argument lent to a foreign function",
                ));
            }
        };
        let lent = names::parameter(ident, "lent");
        Ok(Self {
            ffi_types: vec![slot],
            setup: vec![quote! { let #lent = #crosses::lend(#ident); }],
            arguments: vec![quote! { #crosses::lent_param(&#lent) }],
            ..Self::default()
        })
    }
}

impl Extend<Lent> for Lent {
    fn extend<I: IntoIterator<Item = Lent>>(&mut self, lent: I) {
        lent.into_iter().for_each(|argument| {
            self.items.extend(argument.items);
            self.ffi_types.extend(argument.ffi_types);
            self.setup.extend(argument.setup);
            self.arguments.extend(argument.arguments);
        });
    }
}

impl FromIterator<Lent> for Lent {
    fn from_iter<I: IntoIterator<Item = Lent>>(lent: I) -> Self {
        let mut merged = Self::default();
        merged.extend(lent);
        merged
    }
}
