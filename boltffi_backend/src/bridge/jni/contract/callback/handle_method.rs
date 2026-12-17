use crate::{
    bridge::{
        c::{self, ArgumentList, Expression, Identifier, TypeFragment},
        jni::{
            CallbackCompletionPayload, ClosureRegistration, JniSymbolName, JvmClassPath,
            NativeParameter, NativeReturn,
        },
    },
    core::{Error, Result},
};

use crate::bridge::jni::JNI_BRIDGE;
use crate::bridge::jni::contract::CParameter;

/// A JNI native method that invokes one Rust-owned callback handle slot.
///
/// The method is Java-visible but Rust-owned: Java passes a `jlong` handle, the
/// generated C source recovers the stored callback object, and the call goes
/// through the native callback vtable.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct CallbackHandleMethod {
    symbol: JniSymbolName,
    method: Identifier,
    vtable_type: Identifier,
    slot: Identifier,
    returns: NativeReturn,
    parameters: Vec<NativeParameter>,
}

/// Completion callback used by an async Rust-owned callback handle method.
///
/// The native handle method cannot return the async result directly. It gives
/// Rust a completion function and context, and Rust calls that function later
/// with either a success payload or a failure status.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub struct CallbackHandleCompletion {
    function: Identifier,
    context: Identifier,
    success_method: Identifier,
    success_method_id: Identifier,
    success_signature: String,
    failure_method: Identifier,
    failure_method_id: Identifier,
    payload: Option<CallbackCompletionPayload>,
    fallible: Option<TypeFragment>,
}

/// Closure returned by a Rust-owned callback handle method.
///
/// The Rust callback vtable returns one `FfiClosure` value. The JNI method
/// wraps it with the shared closure-handle allocator and returns the resulting
/// `jlong` to Java.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub struct CallbackHandleClosureReturn {
    carrier: TypeFragment,
    local: Identifier,
    new_handle: Identifier,
}

impl CallbackHandleMethod {
    /// One method per vtable slot of `callback`, for callbacks Rust hands to the JVM as handles.
    pub fn from_callback(
        class: &JvmClassPath,
        callback: &c::Callback,
        callbacks: &[c::Callback],
        closures: &[ClosureRegistration],
    ) -> Result<Vec<Self>> {
        callback
            .methods()
            .iter()
            .map(|slot| Self::from_slot(class, callback, slot, callbacks, closures))
            .collect()
    }

    fn from_slot(
        class: &JvmClassPath,
        callback: &c::Callback,
        slot: &c::CallbackSlot,
        callbacks: &[c::Callback],
        closures: &[ClosureRegistration],
    ) -> Result<Self> {
        let completion = slot.completion();
        let name = callback
            .create_handle()
            .name()
            .strip_prefix("boltffi_create_callback_")
            .unwrap_or_else(|| callback.create_handle().name());
        let function = c::Function::new(
            format!("boltffi_callback_handle_{name}_{slot}", slot = slot.name()),
            slot.params().to_vec(),
            match completion {
                Some(_) => c::Type::Void,
                None => slot.returns().clone(),
            },
        )?;
        let returns = match (completion, slot.returned_closure()) {
            (Some(completion), None) => NativeReturn::Deferred(Box::new(
                CallbackHandleCompletion::from_parameter(callback, slot, completion, callbacks)?,
            )),
            (None, Some(returned)) => {
                NativeReturn::Closure(CallbackHandleClosureReturn::from_call(returned, closures)?)
            }
            (None, None) => NativeReturn::from_c_type(function.returns())?,
            (Some(_), Some(_)) => {
                return Err(Error::BrokenBridgeContract {
                    bridge: JNI_BRIDGE,
                    invariant: "callback handle method has completion and closure return groups",
                });
            }
        };
        Ok(Self {
            symbol: JniSymbolName::native_method(class, function.name())?,
            vtable_type: Identifier::parse(callback.vtable().name())?,
            slot: slot.name().clone(),
            parameters: NativeParameter::from_c_function(&function, callbacks, closures)?,
            method: Identifier::parse(function.name())?,
            returns,
        })
    }

    /// Returns the exported JNI symbol for this handle method.
    pub fn symbol(&self) -> &JniSymbolName {
        &self.symbol
    }

    /// Returns the JVM native method name.
    pub fn method(&self) -> &Identifier {
        &self.method
    }

    /// Returns the C callback vtable type.
    pub fn vtable_type(&self) -> &Identifier {
        &self.vtable_type
    }

    /// Returns the callback vtable slot name.
    pub fn slot(&self) -> &Identifier {
        &self.slot
    }

    /// Returns parameters after `JNIEnv*`, `jclass`, and callback handle.
    pub fn parameters(&self) -> &[NativeParameter] {
        &self.parameters
    }

    /// How the slot's result reaches the JVM: its C return value, a closure stored behind a
    /// handle, or nothing when the slot completes through a completion function.
    pub fn returns(&self) -> &NativeReturn {
        &self.returns
    }

    /// Returns the async completion contract when the vtable slot completes later.
    pub fn completion(&self) -> Option<&CallbackHandleCompletion> {
        match &self.returns {
            NativeReturn::Deferred(completion) => Some(completion),
            _ => None,
        }
    }

    /// The `Java_*` parameters that follow the callback handle.
    pub fn jni_parameters(&self) -> impl Iterator<Item = CParameter> {
        self.parameters
            .iter()
            .flat_map(NativeParameter::jni_parameters)
    }

    /// The expression the generated function returns, built from its `__boltffi_result` local.
    pub fn returned(&self) -> Result<Expression> {
        self.returns
            .return_expression(Expression::identifier(Identifier::parse(
                "__boltffi_result",
            )?))
    }

    /// The generated function's C return type; `void` when the slot completes later.
    pub fn jni_type(&self) -> TypeFragment {
        self.returns.jni_type()
    }

    /// The C type of the local that holds the slot's raw result before it is converted for the
    /// JVM.
    pub fn c_result_type(&self) -> Result<TypeFragment> {
        self.returns.c_result_type()
    }

    /// Returns the C arguments passed to the callback vtable slot.
    pub fn arguments(&self) -> Result<ArgumentList> {
        Ok(ArgumentList::from_iter(
            std::iter::once(Expression::new("callback_handle->handle"))
                .chain(
                    self.parameters
                        .iter()
                        .map(NativeParameter::c_arguments)
                        .collect::<Result<Vec<_>>>()?
                        .into_iter()
                        .flatten(),
                )
                .chain(
                    self.completion()
                        .into_iter()
                        .flat_map(CallbackHandleCompletion::c_arguments),
                ),
        ))
    }
}

impl CallbackHandleCompletion {
    /// Returns the generated C completion callback function.
    pub fn function(&self) -> &Identifier {
        &self.function
    }

    /// Returns the JNI method parameter carrying callback completion data.
    pub fn context(&self) -> &Identifier {
        &self.context
    }

    /// Returns the JVM static success method.
    pub fn success_method(&self) -> &Identifier {
        &self.success_method
    }

    /// Returns the cached success method id symbol.
    pub fn success_method_id(&self) -> &Identifier {
        &self.success_method_id
    }

    /// Returns the JVM success method descriptor.
    pub fn success_signature(&self) -> &str {
        &self.success_signature
    }

    /// Returns the JVM static failure method.
    pub fn failure_method(&self) -> &Identifier {
        &self.failure_method
    }

    /// Returns the cached failure method id symbol.
    pub fn failure_method_id(&self) -> &Identifier {
        &self.failure_method_id
    }

    /// Returns the success payload carried by this completion.
    pub fn payload(&self) -> Option<&CallbackCompletionPayload> {
        self.payload.as_ref()
    }

    /// Returns the C `FfiFallible_T` payload when the completed method returns a `Result`.
    pub fn fallible(&self) -> Option<&TypeFragment> {
        self.fallible.as_ref()
    }

    /// Builds the completion contract from the slot's `completion` parameter. The JVM reports
    /// the outcome through generated `complete_*` and `fail_*` methods.
    pub fn from_parameter(
        callback: &c::Callback,
        slot: &c::CallbackSlot,
        completion: &c::Parameter,
        callbacks: &[c::Callback],
    ) -> Result<Self> {
        let stem = callback.vtable().name();
        let payload = match completion.kind() {
            c::ParameterKind::CallbackCompletion { payload } => payload.as_ref(),
            _ => {
                return Err(Error::BrokenBridgeContract {
                    bridge: JNI_BRIDGE,
                    invariant: "callback handle completion is not a completion parameter",
                });
            }
        };
        let (fallible, payload) = CallbackCompletionPayload::from_completion(payload, callbacks)?;
        Ok(Self {
            function: Identifier::parse(format!(
                "{stem}_{slot}_handle_completion",
                slot = slot.name()
            ))?,
            context: Identifier::parse("callback_data")?,
            success_method: Identifier::parse(format!("complete_{slot}", slot = slot.name()))?,
            success_method_id: Identifier::parse(format!(
                "g_{stem}_{slot}_success_method",
                slot = slot.name()
            ))?,
            success_signature: Self::method_signature(payload.as_ref()),
            failure_method: Identifier::parse(format!("fail_{slot}", slot = slot.name()))?,
            failure_method_id: Identifier::parse(format!(
                "g_{stem}_{slot}_failure_method",
                slot = slot.name()
            ))?,
            payload,
            fallible,
        })
    }

    fn method_signature(payload: Option<&CallbackCompletionPayload>) -> String {
        format!(
            "(J{})V",
            payload
                .map(CallbackCompletionPayload::jni_signature)
                .unwrap_or_default()
        )
    }

    /// The completion function and context pointer passed to the vtable slot in place of a
    /// result.
    pub fn c_arguments(&self) -> [Expression; 2] {
        [
            Expression::identifier(self.function.clone()),
            Expression::cast(
                TypeFragment::new("void *"),
                Expression::cast(
                    TypeFragment::new("uintptr_t"),
                    Expression::identifier(self.context.clone()),
                ),
            ),
        ]
    }
}

impl CallbackHandleClosureReturn {
    /// Returns the `FfiClosure_*` type the callback slot returns.
    pub fn carrier(&self) -> &TypeFragment {
        &self.carrier
    }

    /// Returns the local closure-return storage identifier.
    pub fn local(&self) -> &Identifier {
        &self.local
    }

    /// Returns the shared closure-handle allocation helper.
    pub fn new_handle(&self) -> &Identifier {
        &self.new_handle
    }

    /// Finds the handle allocator of the closure the slot returns. Fails when that closure has
    /// no registration.
    pub fn from_call(returned: &c::ClosureCall, closures: &[ClosureRegistration]) -> Result<Self> {
        let registration = closures
            .iter()
            .find(|registration| registration.signature() == returned.signature())
            .ok_or(Error::BrokenBridgeContract {
                bridge: JNI_BRIDGE,
                invariant: "callback handle closure return has no JNI closure registration",
            })?;
        let handle = registration
            .callback_handle()
            .ok_or(Error::BrokenBridgeContract {
                bridge: JNI_BRIDGE,
                invariant: "callback handle closure return has no closure handle registration",
            })?;
        Ok(Self {
            carrier: TypeFragment::anonymous(returned.carrier())?,
            local: Identifier::parse("__boltffi_return")?,
            new_handle: handle.new_function().clone(),
        })
    }

    /// Stores the returned closure behind a new JNI handle, which is what the JVM receives.
    pub fn handle_expression(&self) -> Expression {
        Expression::call(
            self.new_handle.clone(),
            ArgumentList::from_iter([
                Expression::new("env"),
                Expression::identifier(self.local.clone()),
            ]),
        )
    }
}
