use proc_macro2::TokenStream;
use quote::quote;
use syn::Type;

use crate::expansion::wrapper::projection::{Slot, TypeCrossing};

pub struct IncomingInput {
    rust_type: Type,
    value: TokenStream,
}

pub struct Received {
    slot: TokenStream,
    value: TokenStream,
}

impl IncomingInput {
    pub fn new(rust_type: Type, value: TokenStream) -> Self {
        Self { rust_type, value }
    }

    pub fn render(self) -> Received {
        let crossing = TypeCrossing::new(self.rust_type);
        let crosses = crossing.by_value();
        let value = self.value;
        Received {
            slot: crossing.slot(Slot::IntoRustReturn),
            value: quote! {
                match unsafe { #crosses::receive_return(#value) } {
                    Ok(value) => value,
                    Err(rejected) => panic!("optional scalar return was rejected: {rejected}"),
                }
            },
        }
    }
}

impl Received {
    pub fn slot(&self) -> &TokenStream {
        &self.slot
    }

    pub fn value(&self) -> &TokenStream {
        &self.value
    }
}
