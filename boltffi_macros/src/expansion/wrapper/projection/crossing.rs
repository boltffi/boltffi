use boltffi_binding::Primitive;
use proc_macro2::TokenStream;
use quote::quote;
use syn::{Type, parse_quote};

use crate::expansion::wrapper;

pub struct TypeCrossing {
    written: Type,
}

#[derive(Clone, Copy)]
pub enum Slot {
    IntoRustParam,
    IntoRustRefParam,
    IntoRustMutParam,
    OutOfRustReturn,
    OutOfRustParam,
    OutOfRustRefParam,
    IntoRustReturn,
}

impl TypeCrossing {
    pub fn new(written: Type) -> Self {
        Self { written }
    }

    pub fn scalar_option(primitive: Primitive) -> Self {
        let number = wrapper::type_ref::primitive(primitive);
        Self::new(parse_quote! { ::core::option::Option<#number> })
    }

    pub fn received_or(
        received: TokenStream,
        subject: TokenStream,
        failure: &TokenStream,
    ) -> TokenStream {
        quote! {
            match #received {
                Ok(value) => value,
                Err(rejected) => {
                    rejected.record(#subject);
                    #failure
                }
            }
        }
    }

    pub fn by_value(&self) -> TokenStream {
        self.role(quote! { Crosses })
    }

    pub fn by_ref(&self) -> TokenStream {
        self.role(quote! { CrossesByRef })
    }

    pub fn by_mut(&self) -> TokenStream {
        self.role(quote! { CrossesByMut })
    }

    pub fn slot(&self, slot: Slot) -> TokenStream {
        let crossing = Self::crossing();
        let written = &self.written;
        let alias = slot.alias();
        let role = slot.role();
        quote! { #crossing::#alias<#written, { <#written as #crossing::#role<_>>::KIND }> }
    }

    fn role(&self, role: TokenStream) -> TokenStream {
        let crossing = Self::crossing();
        let written = &self.written;
        quote! { <#written as #crossing::#role<_>> }
    }

    fn crossing() -> TokenStream {
        quote! { ::boltffi::__private::crossing }
    }
}

impl Slot {
    fn role(self) -> TokenStream {
        match self {
            Self::IntoRustRefParam | Self::OutOfRustRefParam => quote! { CrossesByRef },
            Self::IntoRustMutParam => quote! { CrossesByMut },
            Self::IntoRustParam
            | Self::OutOfRustReturn
            | Self::OutOfRustParam
            | Self::IntoRustReturn => quote! { Crosses },
        }
    }

    fn alias(self) -> TokenStream {
        match self {
            Self::IntoRustParam => quote! { IntoRustParam },
            Self::IntoRustRefParam => quote! { IntoRustRefParam },
            Self::IntoRustMutParam => quote! { IntoRustMutParam },
            Self::OutOfRustReturn => quote! { OutOfRustReturn },
            Self::OutOfRustParam => quote! { OutOfRustParam },
            Self::OutOfRustRefParam => quote! { OutOfRustRefParam },
            Self::IntoRustReturn => quote! { IntoRustReturn },
        }
    }
}
