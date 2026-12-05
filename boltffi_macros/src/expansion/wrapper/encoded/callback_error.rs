use proc_macro2::TokenStream;
use quote::quote;
use syn::Type;

pub fn callback_error_value(
    error_type: &Type,
    raised: TokenStream,
    declared_error: TokenStream,
) -> TokenStream {
    quote! {
        ::boltffi::__private::callback_error!(#error_type, #raised, #declared_error)
    }
}
