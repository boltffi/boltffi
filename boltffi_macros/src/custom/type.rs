use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::parse::Parse;

pub struct CustomTypeSpec {
    pub name: syn::Ident,
    pub remote: syn::Type,
    repr: syn::Type,
    error: syn::Type,
    into_ffi: syn::Expr,
    try_from_ffi: syn::Expr,
}

pub fn parse_spec(item: TokenStream) -> syn::Result<CustomTypeSpec> {
    syn::parse(item)
}

impl Parse for CustomTypeSpec {
    fn parse(input: syn::parse::ParseStream) -> syn::Result<Self> {
        input.parse::<syn::Visibility>()?;
        let name: syn::Ident = input.parse()?;
        input.parse::<syn::Token![,]>()?;

        let mut remote: Option<syn::Type> = None;
        let mut repr: Option<syn::Type> = None;
        let mut error: Option<syn::Type> = None;
        let mut into_ffi: Option<syn::Expr> = None;
        let mut try_from_ffi: Option<syn::Expr> = None;

        while !input.is_empty() {
            let key: syn::Ident = input.parse()?;
            input.parse::<syn::Token![=]>()?;
            match key.to_string().as_str() {
                "remote" => {
                    remote = Some(input.parse()?);
                }
                "repr" => {
                    repr = Some(input.parse()?);
                }
                "error" => {
                    error = Some(input.parse()?);
                }
                "into_ffi" => {
                    into_ffi = Some(input.parse()?);
                }
                "try_from_ffi" => {
                    try_from_ffi = Some(input.parse()?);
                }
                _ => {
                    let _: syn::Expr = input.parse()?;
                }
            }

            if input.peek(syn::Token![,]) {
                input.parse::<syn::Token![,]>()?;
            }
        }

        let remote = remote.ok_or_else(|| input.error("custom_type!: missing `remote = ...`"))?;
        let repr = repr.ok_or_else(|| input.error("custom_type!: missing `repr = ...`"))?;
        let error =
            error.unwrap_or_else(|| syn::parse_quote!(::boltffi::CustomTypeConversionError));
        let into_ffi =
            into_ffi.ok_or_else(|| input.error("custom_type!: missing `into_ffi = ...`"))?;
        let try_from_ffi = try_from_ffi
            .ok_or_else(|| input.error("custom_type!: missing `try_from_ffi = ...`"))?;

        if crosses_already(&remote) {
            return Err(syn::Error::new_spanned(
                &remote,
                format!(
                    "custom_type!: `{}` already crosses on its own, so it cannot also be a custom type; wrap it in a newtype and declare the newtype instead",
                    quote!(#remote).to_string().replace(' ', "")
                ),
            ));
        }

        Ok(Self {
            name,
            remote,
            repr,
            error,
            into_ffi,
            try_from_ffi,
        })
    }
}

fn crosses_already(remote: &syn::Type) -> bool {
    match boltffi_scan::known_type(remote) {
        Some(boltffi_scan::KnownType::Always) => true,
        Some(boltffi_scan::KnownType::Builtin(builtin)) => match builtin {
            boltffi_ast::BuiltinType::Duration => cfg!(feature = "duration"),
            boltffi_ast::BuiltinType::SystemTime => cfg!(feature = "system-time"),
            boltffi_ast::BuiltinType::Uuid => cfg!(feature = "uuid"),
            boltffi_ast::BuiltinType::Url => cfg!(feature = "url"),
        },
        None => false,
    }
}

pub fn custom_type_impl(item: TokenStream) -> TokenStream {
    let spec = syn::parse_macro_input!(item as CustomTypeSpec);
    render(spec).into()
}

fn render(spec: CustomTypeSpec) -> proc_macro2::TokenStream {
    let CustomTypeSpec {
        name,
        remote,
        repr,
        error,
        into_ffi,
        try_from_ffi,
    } = spec;

    let crossing = super::crossing::tokens(&remote, &repr);
    let snake = boltffi_ast::CanonicalName::from(name.to_string().as_str()).to_string();
    let into_fn_name = format_ident!("__boltffi_custom_type_{}_into_ffi", snake);
    let try_from_fn_name = format_ident!("__boltffi_custom_type_{}_try_from_ffi", snake);

    quote! {
        #[doc(hidden)]
        pub fn #into_fn_name(value: &#remote) -> #repr {
            (#into_ffi)(value)
        }

        #[doc(hidden)]
        pub fn #try_from_fn_name(value: #repr) -> ::core::result::Result<#remote, #error> {
            (#try_from_ffi)(value)
        }

        impl ::boltffi::__private::CustomType<crate::BoltffiScaffolding> for #remote {
            type Repr = #repr;
            type Error = #error;

            fn into_ffi(value: &Self) -> Self::Repr {
                #into_fn_name(value)
            }

            fn try_from_ffi(repr: Self::Repr) -> ::core::result::Result<Self, Self::Error> {
                #try_from_fn_name(repr)
            }
        }

        #crossing
    }
}
