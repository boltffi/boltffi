use boltffi_binding::{Closure as BindingClosure, HandlePresence, Native};

use boltffi_binding::CanonicalName;

use crate::{
    bridge::c::{CBridgeContract, ClosureCall, Type as CBridgeType},
    core::{Error, HelperId, RenderContext, Result},
};

use super::{
    callback::{
        method::{
            exceptional_return_value, public_return_type, render_fallible_entry_return,
            render_infallible_entry_return,
        },
        parameter::CallbackParameter,
    },
    indent,
};
use crate::target::dart::{
    name_style::Name,
    native::{NativeFunctionSignature, slot_positions},
    syntax::{Identifier, Parameter, TypeFragment},
    type_name,
};

pub struct ClosureArgument {
    pub name: Identifier,
    pub public_type: TypeFragment,
    pub setup: Vec<String>,
    pub arguments: Vec<String>,
    pub helper: Option<(HelperId, String)>,
}

impl ClosureArgument {
    pub fn from_declaration(
        source_name: &boltffi_binding::CanonicalName,
        closure: &BindingClosure<Native>,
        call: &ClosureCall,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let source = Name::new(source_name).lower_camel()?;
        let invoke = closure.invoke();
        let parameters = invoke
            .params()
            .iter()
            .zip(
                call.parameters()
                    .iter()
                    .zip(slot_positions(call.parameters(), 0)),
            )
            .map(|(parameter, (c_parameter, position))| {
                if parameter.crossing().as_closure().is_some() {
                    return super::super::unsupported("nested closure parameter");
                }
                CallbackParameter::from_declaration(
                    parameter,
                    c_parameter,
                    position,
                    bridge,
                    context,
                )
            })
            .collect::<Result<Vec<_>>>()?;

        let call_pointer = call.call_type();
        let signature = NativeFunctionSignature::from_pointer(call_pointer)?;

        let public_return = public_return_type(invoke.returns(), context)?;
        let closure_type = TypeFragment::function(
            public_return,
            parameters
                .iter()
                .map(|parameter| parameter.public_type().clone()),
        );
        let presence = closure.presence();
        let public_type = match presence {
            HandlePresence::Nullable => closure_type.optional(),
            _ => closure_type,
        };

        let native_signature = TypeFragment::new(signature.native());
        let native_parameters = native_parameters(call, &signature)?;
        let invocation_arguments = parameters
            .iter()
            .map(CallbackParameter::entry_argument)
            .collect::<Vec<_>>()
            .join(", ");
        let source_call = match presence {
            HandlePresence::Nullable => format!("implementation!({invocation_arguments})"),
            _ => format!("implementation({invocation_arguments})"),
        };
        let mut invoke_body = parameters
            .iter()
            .flat_map(|parameter| parameter.entry_setup().iter().cloned())
            .collect::<Vec<_>>();
        match invoke.error() {
            None => invoke_body.extend(render_infallible_entry_return(
                invoke.returns(),
                &source_call,
                bridge,
                context,
            )?),
            Some(encoded) => invoke_body.extend(render_fallible_entry_return(
                invoke.returns(),
                encoded.ty(),
                encoded.write(),
                call.returns(),
                &source_call,
                bridge,
                context,
            )?),
        }

        let returns = native_return(call_pointer)?;
        let missing = super::callback::method::native_default(returns)?;
        let missing_return = if missing.is_empty() {
            "return;".to_owned()
        } else {
            format!("return {missing};")
        };
        let invoke_body = format!(
            "final implementation = _map[_p$context.address];\n  if (implementation == null) {missing_return}\n{}",
            indent(&invoke_body.join("\n"), 2)
        );
        let error_key = match invoke.error() {
            None => "infallible".to_owned(),
            Some(encoded) => type_name::type_ref(encoded.ty(), context)?.to_string(),
        };
        let class = helper_class_name(&format!(
            "{}__{}__{}",
            public_type.as_str(),
            signature.native(),
            error_key
        ));
        let helper_id = HelperId::new(CanonicalName::single(class.clone()));
        let exceptional = exceptional_return_value(returns)?;
        let exceptional_clause = exceptional
            .as_deref()
            .map(|value| format!(", {value}"))
            .unwrap_or_default();
        let invoke_params = native_parameters
            .iter()
            .map(|parameter| parameter.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let helper = format!(
            "final class {class} {{\n  static final _map = <int, {public_inner}>{{}};\n  static int _n = 1;\n\n  static int insert({public_inner} value) {{\n    final handle = _n += 2;\n    _map[handle] = value;\n    return handle;\n  }}\n\n  static {invoke_ret} call({invoke_params}) {{\n    {invoke_body}\n  }}\n\n  static void release($$ffi.Pointer<$$ffi.Void> _p$context) {{\n    _map.remove(_p$context.address);\n  }}\n\n  static final callPtr = $$ffi.Pointer.fromFunction<{native_signature}>(call{exceptional_clause});\n  static final _releaseCallable = _$$boltTrackListener($$ffi.NativeCallable<$$ffi.Void Function($$ffi.Pointer<$$ffi.Void>)>.listener(release));\n  static final releasePtr = _releaseCallable.nativeFunction;\n}}\n",
            public_inner = public_type.as_str().trim_end_matches('?'),
            invoke_ret = signature.returns().dart(),
        );
        let handle = format!("_l${source}Handle");
        let present = format!(
            "_$$BoltFFIClosure.of({class}.callPtr.cast<$$ffi.Void>(), $$ffi.Pointer<$$ffi.Void>.fromAddress({handle}), {class}.releasePtr.cast<$$ffi.Void>())"
        );
        let (setup, argument) = match presence {
            HandlePresence::Nullable => (
                format!("final {handle} = {source} == null ? 0 : {class}.insert({source});"),
                format!(
                    "{handle} == 0 ? _$$BoltFFIClosure.of($$ffi.nullptr, $$ffi.nullptr, $$ffi.nullptr) : {present}"
                ),
            ),
            _ => (
                format!("final {handle} = {class}.insert({source});"),
                present,
            ),
        };
        Ok(Self {
            name: source,
            public_type,
            setup: vec![setup],
            arguments: vec![argument],
            helper: Some((helper_id, helper)),
        })
    }
}

fn helper_class_name(signature: &str) -> String {
    let sanitized = signature
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' })
        .collect::<String>();
    format!("_Cl${sanitized}")
}

fn native_parameters(
    closure: &ClosureCall,
    signature: &NativeFunctionSignature,
) -> Result<Vec<Parameter>> {
    let names = std::iter::once(Identifier::parse("_p$context"))
        .chain(closure.slots().iter().map(|slot| {
            crate::target::dart::native::parameter_name(slot.name()).and_then(Identifier::parse)
        }))
        .collect::<Result<Vec<_>>>()?;
    signature
        .parameters()
        .iter()
        .zip(names)
        .map(|(ty, name)| Ok(Parameter::new(name, TypeFragment::new(ty.dart()))))
        .collect()
}

fn native_return(call_pointer: &CBridgeType) -> Result<&CBridgeType> {
    match call_pointer {
        CBridgeType::FunctionPointer { returns, .. } => Ok(returns),
        _ => broken("Dart closure call lane is not a C function pointer"),
    }
}

fn broken<T>(invariant: &'static str) -> Result<T> {
    Err(Error::BrokenBridgeContract {
        bridge: "c",
        invariant,
    })
}
