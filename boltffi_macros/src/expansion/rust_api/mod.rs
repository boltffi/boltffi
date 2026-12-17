use boltffi_ast::Visibility;
use proc_macro2::TokenStream;
use quote::quote;

use super::error::Error;

mod callable;
mod closure;
mod ty;

pub use callable::{
    Callable, CallableOwner, CallbackCarrier, CallbackObject, CallbackReturn, MethodDeclarations,
    Parameter, Return,
};
pub use closure::{Closure, ClosureSourceForm};
pub use ty::{IncomingEncodedType, TypeTokens};

pub fn visibility(visibility: &Visibility) -> Result<TokenStream, Error> {
    match visibility {
        Visibility::Private => Ok(TokenStream::new()),
        Visibility::Public => Ok(quote! { pub }),
        Visibility::Restricted(path) => {
            let path = syn::parse_str::<syn::Path>(path)
                .map_err(|_| Error::message("source visibility path is not Rust path"))?;
            Ok(quote! { pub(in #path) })
        }
    }
}
