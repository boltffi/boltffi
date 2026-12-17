mod slot;

use crate::bridge::jni::contract::{CParameter, UpcallArgument, UpcallKind};
use crate::bridge::{
    c::{ArgumentList, Expression, Identifier, TypeFragment},
    jni::{CallbackCompletionArgument, JvmMethodReturn},
};

/// JNI method dispatch for one callback vtable slot.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct CallbackMethod {
    function: Identifier,
    method: Identifier,
    method_id: Identifier,
    signature: String,
    returns: JvmMethodReturn,
    fallible: Option<TypeFragment>,
    arguments: Vec<UpcallArgument>,
}

impl CallbackMethod {
    /// Whether the slot hands the JVM owned class handles. When it does, the generated
    /// function appends a direct byte buffer through which the JVM acknowledges delivery;
    /// handles it never acknowledged are released on the Rust side.
    pub fn transfers_classes(&self) -> bool {
        self.c_parameters()
            .any(|parameter| parameter.class_release().is_some())
    }

    /// The slot's arguments in vtable order, starting with the callback handle.
    pub fn arguments(&self) -> &[UpcallArgument] {
        &self.arguments
    }

    /// The C parameters of the generated vtable function, one or more per argument.
    pub fn c_parameters(&self) -> impl Iterator<Item = &CParameter> {
        UpcallArgument::c_parameters(&self.arguments)
    }

    /// The arguments of the static JVM call, including the delivery buffer when classes are
    /// transferred.
    pub fn jni_arguments(&self) -> ArgumentList {
        ArgumentList::from_iter(
            self.arguments
                .iter()
                .flat_map(UpcallArgument::jvm_arguments)
                .chain(self.transfers_classes().then(|| {
                    Expression::identifier(
                        Identifier::parse("__boltffi_class_delivery")
                            .expect("generated delivery marker"),
                    )
                })),
        )
    }

    /// Returns async callback completion arguments.
    pub fn completions(&self) -> Vec<&CallbackCompletionArgument> {
        self.arguments
            .iter()
            .filter_map(|argument| match argument.kind() {
                UpcallKind::Completion(completion) => Some(completion),
                _ => None,
            })
            .collect()
    }

    /// Returns the C `FfiFallible_T` type when the vtable slot returns a `Result`.
    pub fn fallible(&self) -> Option<&TypeFragment> {
        self.fallible.as_ref()
    }

    /// Returns the generated C vtable method implementation.
    pub fn function(&self) -> &Identifier {
        &self.function
    }

    /// Returns the JVM static method name.
    pub fn method(&self) -> &Identifier {
        &self.method
    }

    /// Returns the cached JNI method id symbol.
    pub fn method_id(&self) -> &Identifier {
        &self.method_id
    }

    /// Returns the JNI method descriptor.
    pub fn signature(&self) -> &str {
        &self.signature
    }

    /// Returns the C return type for the vtable slot implementation.
    pub fn c_return_type(&self) -> &TypeFragment {
        self.fallible.as_ref().unwrap_or(self.returns.c_type())
    }

    /// What the static JVM method returns, and so how the vtable function converts it back to
    /// C.
    pub fn returns(&self) -> &JvmMethodReturn {
        &self.returns
    }
}
