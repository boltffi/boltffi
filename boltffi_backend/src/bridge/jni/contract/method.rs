use boltffi_binding::SymbolId;

use crate::{
    bridge::{
        c::{self, ArgumentList, Expression, Identifier, TypeFragment},
        jni::{ClosureRegistration, JniSymbolName, JvmClassPath, NativeParameter, NativeReturn},
    },
    core::{Error, Result},
};

use crate::bridge::jni::JNI_BRIDGE;
use crate::bridge::jni::contract::CParameter;

/// Native method exported to the JVM by a generated JNI source file.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct NativeMethod {
    source_symbol: SymbolId,
    c_function: c::Function,
    symbol: JniSymbolName,
    returns: NativeReturn,
    parameters: Vec<NativeParameter>,
}

impl NativeMethod {
    /// Creates a JNI native method from a C function declaration.
    pub fn new(
        class: &JvmClassPath,
        function: &c::Function,
        callbacks: &[c::Callback],
        closures: &[ClosureRegistration],
    ) -> Result<Self> {
        let source_symbol = function
            .source_symbol()
            .ok_or(Error::BrokenBridgeContract {
                bridge: JNI_BRIDGE,
                invariant: "JNI native method has no source symbol",
            })?;
        Ok(Self {
            source_symbol,
            symbol: JniSymbolName::native_method(class, function.name())?,
            returns: NativeReturn::from_c_function(function)?,
            parameters: NativeParameter::from_c_function(function, callbacks, closures)?,
            c_function: function.clone(),
        })
    }

    /// Returns the source native symbol id.
    pub const fn source_symbol(&self) -> SymbolId {
        self.source_symbol
    }

    /// Returns the C bridge function this method calls.
    pub fn c_function(&self) -> &c::Function {
        &self.c_function
    }

    /// Returns the JNI exported C symbol.
    pub fn symbol(&self) -> &JniSymbolName {
        &self.symbol
    }

    /// The generated function's C return type.
    pub fn jni_type(&self) -> TypeFragment {
        self.returns.jni_type()
    }

    /// The C type of the local holding the bridge function's raw result.
    pub fn c_result_type(&self) -> Result<TypeFragment> {
        self.returns.c_result_type()
    }

    /// The expression the generated function returns, built from its `__boltffi_result` local.
    pub fn returned(&self) -> Result<Expression> {
        self.returns
            .return_expression(Expression::identifier(Identifier::parse(
                "__boltffi_result",
            )?))
    }

    /// The generated function's parameters after `JNIEnv *` and `jclass`. One C parameter can
    /// take several, such as a buffer and its length.
    pub fn jni_parameters(&self) -> impl Iterator<Item = CParameter> {
        self.parameters
            .iter()
            .flat_map(NativeParameter::jni_parameters)
    }

    /// Whether the function borrows Java memory that a failing path must release through the
    /// shared cleanup label.
    pub fn has_error_label(&self) -> bool {
        NativeParameter::borrows(&self.parameters)
    }

    /// The calls that release owned class handles the function was given, run when it fails
    /// before handing them to Rust.
    pub fn owned_class_cleanup(&self) -> Result<Vec<Expression>> {
        self.c_function
            .params()
            .iter()
            .filter_map(|parameter| {
                parameter.class_release().map(|release| {
                    Ok(Expression::call(
                        release.clone(),
                        ArgumentList::from_iter([Expression::identifier(Identifier::parse(
                            parameter.name(),
                        )?)]),
                    ))
                })
            })
            .collect()
    }

    /// Returns the JNI return type.
    pub fn returns(&self) -> &NativeReturn {
        &self.returns
    }

    /// Returns parameters after `JNIEnv*` and `jclass`.
    pub fn parameters(&self) -> &[NativeParameter] {
        &self.parameters
    }

    /// Returns whether this method passes bridge-owned status storage.
    pub fn checks_completion_status(&self) -> bool {
        self.c_function
            .params()
            .iter()
            .any(|parameter| matches!(parameter.kind(), c::ParameterKind::StatusOut))
    }

    /// Returns the C bridge arguments passed by this native method.
    pub fn arguments(&self) -> Result<ArgumentList> {
        let mut parameters = self.parameters.iter();
        self.c_function
            .params()
            .iter()
            .map(|parameter| match parameter.kind() {
                c::ParameterKind::StatusOut => Ok(vec![Expression::address_of(
                    Expression::identifier(Identifier::parse("__boltffi_status")?),
                )]),
                _ => parameters
                    .next()
                    .ok_or(Error::BrokenBridgeContract {
                        bridge: JNI_BRIDGE,
                        invariant: "JNI native method is missing a parameter for a C parameter",
                    })
                    .and_then(NativeParameter::c_arguments),
            })
            .collect::<Result<Vec<_>>>()
            .map(|arguments| ArgumentList::from_iter(arguments.into_iter().flatten()))
    }
}
