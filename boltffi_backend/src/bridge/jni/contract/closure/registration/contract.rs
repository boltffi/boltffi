mod build;

use boltffi_binding::ClosureSignature;

use crate::bridge::jni::contract::{CParameter, UpcallArgument};
use crate::bridge::{
    c::{ArgumentList, Expression, Identifier, TypeFragment},
    jni::{CallbackClosureHandle, JvmClassPath, JvmMethodReturn},
};

/// A JNI trampoline registration for one inline closure signature.
///
/// The registration owns the generated JVM class, cached method ids, C call and
/// release symbols, argument conversions, return conversion, and optional handle
/// helpers for callbacks that carry Rust-owned closures back to Java.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct ClosureRegistration {
    signature: ClosureSignature,
    class: JvmClassPath,
    global_class: Identifier,
    call_method: Identifier,
    free_method: Identifier,
    load: Identifier,
    unload: Identifier,
    call: Identifier,
    release: Identifier,
    callback_handle: Option<CallbackClosureHandle>,
    returns: JvmMethodReturn,
    fallible: Option<TypeFragment>,
    arguments: Vec<UpcallArgument>,
}

impl ClosureRegistration {
    /// Returns the C `FfiFallible_T` type when the closure returns a `Result`.
    pub fn fallible(&self) -> Option<&TypeFragment> {
        self.fallible.as_ref()
    }

    /// Returns the closure invocation signature.
    pub fn signature(&self) -> &ClosureSignature {
        &self.signature
    }

    /// Returns the JVM closure bridge class.
    pub fn class(&self) -> &JvmClassPath {
        &self.class
    }

    /// Returns the global class reference symbol.
    pub fn global_class(&self) -> &Identifier {
        &self.global_class
    }

    /// Returns the cached static `call` method id symbol.
    pub fn call_method(&self) -> &Identifier {
        &self.call_method
    }

    /// Returns the cached static `free` method id symbol.
    pub fn free_method(&self) -> &Identifier {
        &self.free_method
    }

    /// Returns the load hook called from `JNI_OnLoad`.
    pub fn load(&self) -> &Identifier {
        &self.load
    }

    /// Returns the unload hook called from `JNI_OnUnload`.
    pub fn unload(&self) -> &Identifier {
        &self.unload
    }

    /// Returns the generated C closure invoke function.
    pub fn call(&self) -> &Identifier {
        &self.call
    }

    /// Returns the generated C closure release function.
    pub fn release(&self) -> &Identifier {
        &self.release
    }

    /// Returns the Rust-owned closure handle contract for callback arguments.
    pub fn callback_handle(&self) -> Option<&CallbackClosureHandle> {
        self.callback_handle.as_ref()
    }

    /// Returns the C return type for the closure invoke function.
    pub fn c_return_type(&self) -> &TypeFragment {
        self.fallible.as_ref().unwrap_or(self.returns.c_type())
    }

    /// What the static JVM `call` method returns, and so how the trampoline converts it back
    /// to C.
    pub fn returns(&self) -> &JvmMethodReturn {
        &self.returns
    }

    /// Returns the JNI method descriptor.
    pub fn method_signature(&self) -> String {
        format!(
            "(J{}){}",
            UpcallArgument::signature(&self.arguments),
            self.returns.signature()
        )
    }

    /// Returns generated C closure arguments.
    pub fn arguments(&self) -> &[UpcallArgument] {
        &self.arguments
    }

    /// The C parameters of the trampoline after its `user_data` pointer.
    pub fn c_parameters(&self) -> impl Iterator<Item = &CParameter> {
        UpcallArgument::c_parameters(&self.arguments)
    }

    /// The `Java_*` parameters of the entry point through which the JVM calls a Rust-owned
    /// closure, after the closure handle.
    pub fn handle_parameters(&self) -> impl Iterator<Item = CParameter> {
        self.arguments
            .iter()
            .flat_map(UpcallArgument::handle_parameters)
    }

    /// The arguments of the static JVM `call`, starting with the closure handle held in
    /// `user_data`.
    pub fn jni_arguments(&self) -> ArgumentList {
        ArgumentList::from_iter(
            std::iter::once(Expression::new("handle")).chain(
                self.arguments
                    .iter()
                    .flat_map(UpcallArgument::jvm_arguments),
            ),
        )
    }

    /// The arguments the entry point forwards to the Rust closure once converted from their
    /// JVM form.
    pub fn rust_arguments(&self) -> ArgumentList {
        UpcallArgument::rust_list(&self.arguments)
    }
}
