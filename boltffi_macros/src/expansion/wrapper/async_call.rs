use boltffi_binding::NativeSymbol;
use syn::Ident;

use crate::expansion::wrapper::names;

pub struct FutureExports {
    pub poll: Ident,
    pub complete: Ident,
    pub cancel: Ident,
    pub free: Ident,
    pub panic_message: Ident,
}

impl FutureExports {
    pub fn new(
        poll: &NativeSymbol,
        complete: &NativeSymbol,
        cancel: &NativeSymbol,
        free: &NativeSymbol,
        panic_message: &NativeSymbol,
    ) -> Self {
        let ident = |symbol| names::symbol(symbol);
        Self {
            poll: ident(poll),
            complete: ident(complete),
            cancel: ident(cancel),
            free: ident(free),
            panic_message: ident(panic_message),
        }
    }
}
