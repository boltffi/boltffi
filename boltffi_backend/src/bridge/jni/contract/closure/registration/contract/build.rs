use std::collections::{BTreeMap, BTreeSet};

use boltffi_binding::CallbackId;

use crate::{
    bridge::{
        c,
        jni::{CallbackClosureHandle, JvmClassPath, JvmMethodReturn},
    },
    core::{Error, Result},
};

use super::super::super::names::ClosureNames;
use super::ClosureRegistration;

use crate::bridge::jni::JNI_BRIDGE;
use crate::bridge::jni::contract::{UpcallArgument, UpcallKind};

impl ClosureRegistration {
    /// Builds unique closure registrations from C functions and callback slots.
    pub fn from_c_bridge(
        class: &JvmClassPath,
        functions: &[c::Function],
        callbacks: &[c::Callback],
        returned_callbacks: &BTreeSet<CallbackId>,
    ) -> Result<Vec<Self>> {
        let from_functions = functions
            .iter()
            .flat_map(|function| function.params())
            .filter_map(closure_call)
            .map(|call| (call, false));
        let from_callbacks = callbacks.iter().flat_map(|callback| {
            let returned = returned_callbacks.contains(&callback.id());
            callback.methods().iter().flat_map(move |slot| {
                slot.params()
                    .iter()
                    .filter_map(closure_call)
                    .map(|call| (call, true))
                    .chain(slot.returned_closure().map(|call| (call, returned)))
            })
        });
        let mut reachable = Vec::new();
        from_functions
            .chain(from_callbacks)
            .for_each(|(call, handle)| expand(call, handle, &mut reachable));
        reachable
            .into_iter()
            .fold(
                BTreeMap::<_, (&c::ClosureCall, bool)>::new(),
                |mut merged, (call, handle)| {
                    merged
                        .entry(call.signature().clone())
                        .or_insert((call, false))
                        .1 |= handle;
                    merged
                },
            )
            .into_values()
            .map(|(call, handle)| Self::new(class, call, handle, callbacks))
            .collect()
    }

    fn new(
        class: &JvmClassPath,
        closure: &c::ClosureCall,
        callback_handle: bool,
        callbacks: &[c::Callback],
    ) -> Result<Self> {
        let arguments = closure
            .parameters()
            .iter()
            .map(|parameter| {
                UpcallArgument::new(parameter, callbacks).and_then(|argument| {
                    match argument.kind() {
                        UpcallKind::Callback { .. } | UpcallKind::Completion(_) => {
                            Err(Error::UnsupportedBridge {
                                bridge: JNI_BRIDGE,
                                shape: "callback handle or async completion in a closure call",
                            })
                        }
                        _ => Ok(argument),
                    }
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Self::from_c_group(class, closure, callback_handle, callbacks, arguments)
    }

    fn from_c_group(
        class: &JvmClassPath,
        closure: &c::ClosureCall,
        callback_argument: bool,
        callbacks: &[c::Callback],
        arguments: Vec<UpcallArgument>,
    ) -> Result<Self> {
        let signature = closure.signature();
        let c::Type::FunctionPointer { returns, params } = closure.call_type() else {
            return Err(Error::BrokenBridgeContract {
                bridge: "jni",
                invariant: "closure call parameter is not a function pointer",
            });
        };
        if !matches!(
            params.first(),
            Some(c::Type::MutPointer(inner)) if matches!(inner.as_ref(), c::Type::Void)
        ) {
            return Err(Error::BrokenBridgeContract {
                bridge: "jni",
                invariant: "closure call parameter does not start with void context",
            });
        }
        let (value, fallible) = match returns.as_ref() {
            c::Type::Fallible(success) => {
                (success.as_ref(), Some(c::TypeFragment::anonymous(returns)?))
            }
            value => (value, None),
        };
        if matches!(value, c::Type::Closure { .. }) {
            return Err(Error::UnsupportedBridge {
                bridge: "jni",
                shape: "closure returned from a closure",
            });
        }
        let names = ClosureNames::new(signature);
        Ok(Self {
            signature: signature.clone(),
            class: class.closure_class(signature)?,
            global_class: names.global_class()?,
            call_method: names.call_method()?,
            free_method: names.free_method()?,
            load: names.load()?,
            unload: names.unload()?,
            call: names.call()?,
            release: names.release()?,
            callback_handle: callback_argument
                .then(|| CallbackClosureHandle::new(class, closure))
                .transpose()?,
            returns: JvmMethodReturn::from_c_type(value, callbacks, None)?,
            arguments,
            fallible,
        })
    }
}

fn closure_call(parameter: &c::Parameter) -> Option<&c::ClosureCall> {
    match parameter.kind() {
        c::ParameterKind::Closure { call, .. } => Some(call),
        _ => None,
    }
}

fn expand<'bridge>(
    call: &'bridge c::ClosureCall,
    handle: bool,
    reachable: &mut Vec<(&'bridge c::ClosureCall, bool)>,
) {
    reachable.push((call, handle));
    call.parameters()
        .iter()
        .filter_map(closure_call)
        .for_each(|nested| expand(nested, true, reachable));
}
