use proc_macro2::TokenStream;
use quote::quote;
use syn::{ImplItem, ItemImpl};

use super::crossing;

pub fn tokens(item: &ItemImpl) -> Option<TokenStream> {
    let repr = item.items.iter().find_map(|member| match member {
        ImplItem::Type(associated) if associated.ident == "FfiRepr" => Some(&associated.ty),
        _ => None,
    })?;
    let custom = &item.self_ty;
    let convertible = quote! { ::boltffi::CustomFfiConvertible };
    let crossing = crossing::tokens(custom, repr);
    Some(quote! {
        impl ::boltffi::__private::CustomType<crate::BoltffiScaffolding> for #custom {
            type Repr = #repr;
            type Error = <#custom as #convertible>::Error;

            fn into_ffi(value: &Self) -> Self::Repr {
                <#custom as #convertible>::into_ffi(value)
            }

            fn try_from_ffi(repr: Self::Repr) -> ::core::result::Result<Self, Self::Error> {
                <#custom as #convertible>::try_from_ffi(repr)
            }
        }

        #crossing
    })
}
