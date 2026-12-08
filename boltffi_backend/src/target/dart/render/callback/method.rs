use askama::Template;
use boltffi_binding::{
    DirectValueType, DirectVectorElementType, EnumDecl, ErrorDecl, ExecutionDecl, HandlePresence,
    HandleTarget, ImportedMethodDecl, IntoRust, Native, ReturnPlan, TypeRef, VTableSlot, WritePlan,
};

use crate::{
    bridge::c::{
        CBridgeContract, CallbackCompletionParameter, CallbackSlot, ParameterGroup,
        Type as CBridgeType,
    },
    core::{Error, RenderContext, Result},
};

use super::super::super::{
    codec::{
        Reader, Sizer, ValueScope, WriteStatement, Writer, primitive_size, primitive_write_method,
    },
    name_style::Name,
    native::{self, NativeType},
    render::direct_vector::PrimitiveVector,
    syntax::{Expression, Identifier, Parameter, TypeFragment},
    type_name,
};
use super::super::class::OwnedCallTemplate;
use super::super::function::{error_throw, outcome_check};
use super::super::shim;
use super::super::{Documentation, indent};
use super::parameter::{CallbackParameter, ReceivedClass, group_indices};

#[derive(Template)]
#[template(path = "target/dart/callback_class_arguments.dart", escape = "none")]
struct ReceivedClassesTemplate<'call> {
    classes: Vec<&'call ReceivedClass>,
    body: &'call str,
}

#[derive(Template)]
#[template(path = "target/dart/callback_argument.dart", escape = "none")]
struct ArgumentBindingTemplate<'argument> {
    name: &'argument Identifier,
    ty: &'argument TypeFragment,
    value: &'argument str,
}

#[derive(Template)]
#[template(path = "target/dart/callback_interface_method.dart", escape = "none")]
struct InterfaceMethodTemplate<'a> {
    documentation: &'a Documentation,
    return_type: &'a TypeFragment,
    name: &'a Identifier,
    parameters: &'a [Parameter],
}

#[derive(Template)]
#[template(path = "target/dart/callback_proxy_method.dart", escape = "none")]
struct ProxyMethodTemplate<'a> {
    members: &'a str,
    documentation: &'a Documentation,
    return_type: &'a TypeFragment,
    name: &'a Identifier,
    parameters: &'a [Parameter],
    body: &'a str,
}

#[derive(Template)]
#[template(path = "target/dart/callback_entry.dart", escape = "none")]
struct CallbackEntryTemplate<'a> {
    return_type: &'a TypeFragment,
    name: &'a Identifier,
    parameters: &'a [Parameter],
    asynchronous: bool,
    body: &'a str,
}

#[derive(Template)]
#[template(path = "target/dart/callback_callable.dart", escape = "none")]
struct CallbackCallableTemplate<'a> {
    signature: &'a TypeFragment,
    name: &'a Identifier,
    entry: &'a Identifier,
}

pub struct CallbackMethod {
    interface: String,
    proxy: String,
    entry: String,
    callable: Option<String>,
    vtable_initializer: String,
    /// Present only for a synchronous method that uses shim dispatch.
    shim_wiring: Option<ShimWiring>,
}

struct ShimWiring {
    fast_declaration: String,
    listener_declaration: String,
    register_arguments: String,
    register_argument_types: (String, String),
}

impl CallbackMethod {
    pub fn new(
        declaration: &ImportedMethodDecl<Native, VTableSlot>,
        slot: &CallbackSlot,
        callback_name: &Identifier,
        vtable_name: &str,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        if declaration.callable().params().len() != slot.source_parameter_groups().len() {
            return broken("Dart callback source parameter count disagrees with the C bridge");
        }
        let parameters = declaration
            .callable()
            .params()
            .iter()
            .zip(slot.source_parameter_groups())
            .map(|(parameter, group)| {
                CallbackParameter::from_declaration(parameter, group, slot, bridge, context)
            })
            .collect::<Result<Vec<_>>>()?;
        let name = Name::new(declaration.name()).lower_camel()?;
        let asynchronous = matches!(
            declaration.callable().execution(),
            ExecutionDecl::Asynchronous(_)
        );
        let public_return = public_return_type(declaration.callable().returns().plan(), context)?;
        let declared_return = match asynchronous {
            true => public_return.clone().future(),
            false => public_return,
        };
        let public_parameters = parameters
            .iter()
            .map(|parameter| parameter.signature().clone())
            .collect::<Vec<_>>();
        let documentation = Documentation::new(declaration.meta().doc(), 0);
        let interface = InterfaceMethodTemplate {
            documentation: &documentation,
            return_type: &declared_return,
            name: &name,
            parameters: &public_parameters,
        }
        .render()
        .expect("rendering an in-memory Dart callback interface method cannot fail");

        let (proxy_members, proxy_body) = match asynchronous {
            true => render_async_proxy(declaration, slot, &parameters, bridge, context)?,
            false => render_sync_proxy(declaration, slot, &parameters, bridge, context)?,
        };
        let proxy_body = indent(&proxy_body, 2);
        let proxy = ProxyMethodTemplate {
            members: &proxy_members,
            documentation: &documentation,
            return_type: &declared_return,
            name: &name,
            parameters: &public_parameters,
            body: &proxy_body,
        }
        .render()
        .expect("rendering an in-memory Dart callback proxy method cannot fail");

        let native_return = TypeFragment::new(NativeType::from_c(slot.returns())?.dart());
        let native_parameters = slot
            .parameters()
            .iter()
            .map(|parameter| {
                NativeType::from_c(parameter.ty()).and_then(|ty| {
                    native::parameter_name(parameter.name()).and_then(|name| {
                        Identifier::parse(name)
                            .map(|name| Parameter::new(name, TypeFragment::new(ty.dart())))
                    })
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let entry_body = match asynchronous {
            true => render_async_entry(declaration, slot, &parameters, bridge, context)?,
            false => render_sync_entry(declaration, slot, &parameters, bridge, context)?,
        };
        let entry_name = Identifier::parse(format!("_m${name}"))?;
        let entry_body = indent(&entry_body, 2);
        let entry = CallbackEntryTemplate {
            return_type: &native_return,
            name: &entry_name,
            parameters: &native_parameters,
            asynchronous,
            body: &entry_body,
        }
        .render()
        .expect("rendering an in-memory Dart callback entry cannot fail");

        let native_signature = TypeFragment::new(native_function_signature(slot)?);
        let (callable, vtable_initializer, shim_wiring) = if asynchronous {
            let callable_name = Identifier::parse(format!("_k${name}Callable"))?;
            (
                Some(
                    CallbackCallableTemplate {
                        signature: &native_signature,
                        name: &callable_name,
                        entry: &entry_name,
                    }
                    .render()
                    .expect("rendering an in-memory Dart callback callable cannot fail"),
                ),
                format!("..{} = {callable_name}.nativeFunction", slot.name()),
                None,
            )
        } else {
            let exceptional = native_exceptional_return(slot.returns())?;
            let fast_source = (
                None,
                format!(
                    "$$ffi.Pointer.fromFunction<{native_signature}>(_{callback_name}Bridge.{entry_name}{exceptional})"
                ),
            );
            let fast_declaration = format!(
                "static final _k${name}Fast = {fast_ptr};",
                fast_ptr = fast_source.1
            );
            let symbol = shim::method_symbol(vtable_name, slot.name().as_str());
            let native_return = NativeType::from_c(slot.returns())?.dart().to_owned();
            let native_params = slot
                .parameters()
                .iter()
                .map(|parameter| {
                    NativeType::from_c(parameter.ty()).and_then(|ty| {
                        native::parameter_name(parameter.name())
                            .map(|name| format!("{} {name}", ty.dart()))
                    })
                })
                .collect::<Result<Vec<_>>>()?
                .join(", ");
            let symbol_fn_name = Identifier::parse(format!("_f${symbol}"))?;
            let symbol_declaration = format!(
                "@$$ffi.Native<{native_signature}>(symbol: '{symbol}')\n  external static {native_return} {symbol_fn_name}({native_params});"
            );
            let vtable_initializer = format!(
                "..{} = $$ffi.Native.addressOf<$$ffi.NativeFunction<{native_signature}>>({symbol_fn_name})",
                slot.name()
            );
            let listener_entry_name = Identifier::parse(format!("_m${name}Listener"))?;
            let listener_signature = shim_listener_native_signature(slot)?;
            let listener_entry_body =
                render_shim_listener_entry(slot, &entry_name, &listener_entry_name)?;
            let listener_declaration = format!(
                "{symbol_declaration}\n  {listener_entry_body}\n  static final _k${name}Listener = _$$boltTrackListener($$ffi.NativeCallable<{listener_signature}>.listener({listener_entry_name}));"
            );
            (
                fast_source.0,
                vtable_initializer,
                Some(ShimWiring {
                    fast_declaration,
                    listener_declaration,
                    register_arguments: format!("_k${name}Fast, _k${name}Listener.nativeFunction"),
                    register_argument_types: (
                        format!("$$ffi.Pointer<$$ffi.NativeFunction<{native_signature}>>"),
                        format!("$$ffi.Pointer<$$ffi.NativeFunction<{listener_signature}>>"),
                    ),
                }),
            )
        };

        Ok(Self {
            interface,
            proxy,
            entry,
            callable,
            vtable_initializer,
            shim_wiring,
        })
    }

    pub fn interface(&self) -> &str {
        &self.interface
    }

    pub fn proxy(&self) -> &str {
        &self.proxy
    }

    pub fn entry(&self) -> &str {
        &self.entry
    }

    pub fn callable(&self) -> Option<&str> {
        self.callable.as_deref()
    }

    pub fn vtable_initializer(&self) -> Result<String> {
        Ok(self.vtable_initializer.clone())
    }

    /// The static declarations (fast-path pointer + listener-based
    /// `NativeCallable`) this method needs at the `Bridge` class level, if
    /// it qualified for shim dispatch. `None` otherwise (async methods, and
    /// any shape not yet covered -- see `render::shim`'s module docs).
    pub fn shim_declarations(&self) -> Option<String> {
        self.shim_wiring.as_ref().map(|wiring| {
            format!(
                "{}\n  {}",
                wiring.fast_declaration, wiring.listener_declaration
            )
        })
    }

    /// This method's two-argument contribution (fast pointer, listener
    /// pointer) to the per-callback hooks registration call, if it
    /// qualified for shim dispatch.
    pub fn shim_register_arguments(&self) -> Option<&str> {
        self.shim_wiring
            .as_ref()
            .map(|wiring| wiring.register_arguments.as_str())
    }

    /// This method's (fast pointer, listener pointer) native types, paired
    /// with [`shim_register_arguments`]'s values in the same order.
    pub fn shim_register_argument_types(&self) -> Option<(&str, &str)> {
        self.shim_wiring.as_ref().map(|wiring| {
            (
                wiring.register_argument_types.0.as_str(),
                wiring.register_argument_types.1.as_str(),
            )
        })
    }
}

fn c_abi_scalar_return(ty: &CBridgeType) -> bool {
    matches!(
        ty,
        CBridgeType::Bool
            | CBridgeType::Int8
            | CBridgeType::Uint8
            | CBridgeType::Int16
            | CBridgeType::Uint16
            | CBridgeType::Int32
            | CBridgeType::Uint32
            | CBridgeType::Int64
            | CBridgeType::Uint64
            | CBridgeType::Float32
            | CBridgeType::Float64
            | CBridgeType::SignedPointerWidth
            | CBridgeType::PointerWidth
            | CBridgeType::CStyleEnum { .. }
    )
}

/// The `NativeCallable<Sig>.listener` signature for a shimmed method's
/// listener entry: the fast path's parameters, plus a trailing gate
/// pointer, plus (if non-void) a trailing out-pointer.
fn shim_listener_native_signature(slot: &CallbackSlot) -> Result<String> {
    let mut params = slot
        .parameters()
        .iter()
        .map(|parameter| NativeType::from_c(parameter.ty()).map(|ty| ty.native().to_owned()))
        .collect::<Result<Vec<_>>>()?;
    params.push("$$ffi.Pointer<$$ffi.Void>".to_owned());
    if !matches!(slot.returns(), CBridgeType::Void) {
        let native_return = NativeType::from_c(slot.returns())?.native().to_owned();
        params.push(format!("$$ffi.Pointer<{native_return}>"));
    }
    Ok(format!("$$ffi.Void Function({})", params.join(", ")))
}

/// Forwards to the existing fast-path entry so async completion pointers,
/// wire encoding, and struct returns stay correct. The gate only means the
/// entry has been invoked (async work may still be in flight).
fn render_shim_listener_entry(
    slot: &CallbackSlot,
    fast_entry: &Identifier,
    listener_name: &Identifier,
) -> Result<String> {
    let native_parameters = slot
        .parameters()
        .iter()
        .map(|parameter| {
            NativeType::from_c(parameter.ty()).and_then(|ty| {
                native::parameter_name(parameter.name()).map(|name| format!("{} {name}", ty.dart()))
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let arg_names = slot
        .parameters()
        .iter()
        .map(|parameter| native::parameter_name(parameter.name()))
        .collect::<Result<Vec<_>>>()?
        .join(", ");

    let mut params = native_parameters.join(", ");
    params.push_str(", $$ffi.Pointer<$$ffi.Void> _l$gate");
    let call = format!("{fast_entry}({arg_names})");
    let assign = if matches!(slot.returns(), CBridgeType::Void) {
        format!("{call};")
    } else {
        let native_return = NativeType::from_c(slot.returns())?.native().to_owned();
        params.push_str(&format!(", $$ffi.Pointer<{native_return}> _l$out"));
        if c_abi_scalar_return(slot.returns()) {
            format!("_l$out.value = {call};")
        } else {
            format!("_l$out.ref = {call};")
        }
    };

    Ok(format!(
        "static void {listener_name}({params}) {{\n  try {{\n    {assign}\n    _f$signal_gate_ok(_l$gate);\n  }} catch (_) {{\n    _f$signal_gate_error(_l$gate);\n  }}\n}}"
    ))
}

fn render_sync_entry(
    declaration: &ImportedMethodDecl<Native, VTableSlot>,
    slot: &CallbackSlot,
    parameters: &[CallbackParameter],
    bridge: &CBridgeContract,
    context: &RenderContext<Native>,
) -> Result<String> {
    let method = Name::new(declaration.name()).lower_camel()?;
    let handle = native::parameter_name(
        slot.parameters()
            .first()
            .ok_or(Error::BrokenBridgeContract {
                bridge: "c",
                invariant: "Dart callback slot has no handle parameter",
            })?
            .name(),
    )?;
    let mut setup = vec![format!("final implementation = _k$handles.get({handle});")];
    setup.push(format!(
        "if (implementation == null) return {};",
        native_default(slot.returns())?
    ));
    setup.extend(
        parameters
            .iter()
            .flat_map(|parameter| parameter.entry_setup().iter().cloned()),
    );
    let classes = parameters
        .iter()
        .filter_map(CallbackParameter::received_class)
        .collect::<Vec<_>>();
    let arguments = if classes.is_empty() {
        parameters
            .iter()
            .map(|parameter| parameter.entry_argument().to_owned())
            .collect::<Vec<_>>()
    } else {
        let arguments = parameters
            .iter()
            .enumerate()
            .map(|(index, parameter)| {
                let name = Identifier::parse(format!("_l$argument{index}"))?;
                setup.push(
                    ArgumentBindingTemplate {
                        name: &name,
                        ty: parameter.public_type(),
                        value: parameter.entry_argument(),
                    }
                    .render()?,
                );
                Ok(name.to_string())
            })
            .collect::<Result<Vec<_>>>()?;
        setup.push("_l$classesDelivered = true;".to_owned());
        arguments
    }
    .join(", ");
    let call = format!("implementation.{method}({arguments})");
    match declaration.callable().error() {
        ErrorDecl::None(_) => setup.extend(render_infallible_entry_return(
            declaration.callable().returns().plan(),
            &call,
            bridge,
            context,
        )?),
        ErrorDecl::EncodedViaReturnSlot { ty, codec, .. } => {
            setup.extend(render_fallible_entry_return(
                declaration.callable().returns().plan(),
                ty,
                codec,
                slot.returns(),
                &call,
                bridge,
                context,
            )?)
        }
    }
    let body = setup.join("\n");
    if classes.is_empty() {
        Ok(body)
    } else {
        Ok(ReceivedClassesTemplate {
            classes,
            body: &body,
        }
        .render()?)
    }
}

pub fn render_infallible_entry_return(
    plan: &ReturnPlan<Native, IntoRust>,
    call: &str,
    bridge: &CBridgeContract,
    context: &RenderContext<Native>,
) -> Result<Vec<String>> {
    let plan = plan.crossing();
    Ok(match plan {
        ReturnPlan::Void => vec![format!("{call};")],
        ReturnPlan::DirectViaReturnSlot { ty } => {
            vec![format!(
                "return {};",
                direct_into_native(ty, call, context)?
            )]
        }
        ReturnPlan::EncodedViaReturnSlot { codec, .. } => {
            let mut statements = vec![format!("final _l$value = {call};")];
            statements.extend(encode_value(
                codec,
                "_l$value",
                "_l$return",
                bridge,
                context,
            )?);
            statements.push("return _l$returnBuffer;".to_owned());
            statements
        }
        ReturnPlan::ScalarOptionViaReturnSlot { primitive, .. } => vec![format!(
            "return {};",
            NativeType::from_c(&CBridgeType::option(*primitive)?)?.lent_option(0, call)
        )],
        ReturnPlan::DirectVecViaReturnSlot { element } => {
            let mut statements = encode_direct_vector(call, element, "_l$return", bridge, context)?;
            statements.push("return _l$returnBuffer;".to_owned());
            statements
        }
        ReturnPlan::HandleViaReturnSlot {
            target, presence, ..
        } => vec![format!(
            "return {};",
            handle_into_native(target, *presence, call, context)?
        )],
        _ => return super::unsupported("Dart infallible callback return"),
    })
}

pub fn render_fallible_entry_return(
    plan: &ReturnPlan<Native, IntoRust>,
    error_type: &TypeRef,
    error_codec: &WritePlan,
    outcome: &CBridgeType,
    call: &str,
    bridge: &CBridgeContract,
    context: &RenderContext<Native>,
) -> Result<Vec<String>> {
    let plan = plan.crossing();
    let CBridgeType::Fallible(_) = outcome else {
        return broken("Dart fallible callback does not return an outcome");
    };
    let fallible = NativeType::from_c(outcome)?;
    let fallible = fallible.native();
    let mut success = vec![format!(
        "final _l$fallible = $$ffi.Struct.create<{fallible}>();"
    )];
    match plan {
        ReturnPlan::Void => success.push(format!("{call};")),
        ReturnPlan::DirectViaReturnSlot { ty } => success.push(format!(
            "_l$fallible.success = {};",
            direct_into_native(ty, call, context)?
        )),
        ReturnPlan::EncodedViaReturnSlot { codec, .. } => {
            success.push(format!("final _l$value = {call};"));
            success.extend(encode_value(
                codec,
                "_l$value",
                "_l$success",
                bridge,
                context,
            )?);
            success.push("_l$fallible.success = _l$successBuffer;".to_owned());
        }
        ReturnPlan::HandleViaReturnSlot {
            target, presence, ..
        } => success.push(format!(
            "_l$fallible.success = {};",
            handle_into_native(target, *presence, call, context)?
        )),
        _ => return super::unsupported("Dart fallible callback success return"),
    }
    success.push("return _l$fallible;".to_owned());

    let failed = |error: &str| format!("{}\nreturn _l$failed;", failed_outcome(fallible, error));
    let error_binding = error_catch_binding(error_type, context)?;
    let mut failure = encode_value(
        error_codec,
        error_binding.value.as_str(),
        "_l$error",
        bridge,
        context,
    )?;
    failure.push(failed("_l$errorBuffer"));
    let on_catch = format!(
        "on {} catch ({}) {{\n{}\n}}",
        error_binding.ty,
        error_binding.name,
        indent(&failure.join("\n"), 2),
    );
    let catches = if error_binding.ty.as_str() == "Object" {
        on_catch
    } else {
        format!(
            "{on_catch} catch (_l$unexpectedError) {{\n{}\n}}",
            indent(
                &failed("_f$encodeUnexpectedCallbackError(_l$unexpectedError)"),
                2
            )
        )
    };
    Ok(vec![format!(
        "try {{\n{}\n}} {catches}",
        indent(&success.join("\n"), 2),
    )])
}

fn render_sync_proxy(
    declaration: &ImportedMethodDecl<Native, VTableSlot>,
    slot: &CallbackSlot,
    parameters: &[CallbackParameter],
    bridge: &CBridgeContract,
    context: &RenderContext<Native>,
) -> Result<(String, String)> {
    let mut statements =
        vec!["if (_handle.handle == 0) throw StateError('callback has been disposed');".to_owned()];
    statements.extend(parameters.iter().flat_map(|parameter| {
        parameter
            .proxy_setup()
            .iter()
            .filter(|line| !line.is_empty())
            .cloned()
    }));
    let mut arguments = vec![None; slot.parameters().len()];
    arguments[0] = Some("_handle.handle".to_owned());
    populate_source_arguments(&mut arguments, slot, parameters)?;

    let owned = parameters
        .iter()
        .filter_map(CallbackParameter::owned_class)
        .collect::<Vec<_>>();
    let error = declaration.callable().error();
    let returns_value = match error {
        ErrorDecl::None(_) => !matches!(slot.returns(), CBridgeType::Void),
        ErrorDecl::EncodedViaReturnSlot { .. } => true,
    };
    let arguments = complete_arguments(arguments)?;
    let invocation = format!("_v${}({})", slot.name(), arguments.join(", "));
    let invocation = if owned.is_empty() {
        invocation
    } else {
        OwnedCallTemplate {
            owned,
            invocation,
            returns_value,
        }
        .render()?
    };
    let plan = declaration.callable().returns().plan();
    let call = match error {
        ErrorDecl::None(_) => render_infallible_proxy_return(plan, &invocation, bridge, context)?,
        ErrorDecl::EncodedViaReturnSlot { ty, codec, .. } => {
            render_fallible_proxy_return(plan, ty, codec, &invocation, bridge, context)?
        }
    };
    statements.extend(released(call, parameters));
    Ok((invoker(slot)?, statements.join("\n")))
}

fn released(call: Vec<String>, parameters: &[CallbackParameter]) -> Vec<String> {
    let cleanup = parameters
        .iter()
        .flat_map(|parameter| parameter.proxy_cleanup().iter().cloned())
        .collect::<Vec<_>>();
    match cleanup.is_empty() {
        true => call,
        false => vec![format!(
            "try {{\n{}\n}} finally {{\n{}\n}}",
            indent(&call.join("\n"), 2),
            indent(&cleanup.join("\n"), 2)
        )],
    }
}

fn invoker(slot: &CallbackSlot) -> Result<String> {
    Ok(format!(
        "late final _v${0} = _vtable.{0}.asFunction<{1}>();",
        slot.name(),
        dart_function_signature(slot)?
    ))
}

pub fn render_infallible_proxy_return(
    plan: &ReturnPlan<Native, IntoRust>,
    call: &str,
    bridge: &CBridgeContract,
    context: &RenderContext<Native>,
) -> Result<Vec<String>> {
    let plan = plan.crossing();
    Ok(match plan {
        ReturnPlan::Void => vec![format!("{call};")],
        ReturnPlan::DirectViaReturnSlot { ty } => {
            vec![format!(
                "return {};",
                direct_from_native(ty, call, context)?
            )]
        }
        ReturnPlan::EncodedViaReturnSlot { codec, .. } => {
            decode_buffer_return(codec, call, "_l$return", bridge, context)?
        }
        ReturnPlan::ScalarOptionViaReturnSlot { .. } => vec![
            format!("final _l$returnOption = {call};"),
            format!("return {};", NativeType::option_value("_l$returnOption")),
        ],
        ReturnPlan::DirectVecViaReturnSlot { element } => {
            decode_direct_vector_return(element, call, "_l$return", bridge, context)?
        }
        ReturnPlan::HandleViaReturnSlot {
            target, presence, ..
        } => vec![format!(
            "return {};",
            handle_from_native(target, *presence, call, context)?
        )],
        _ => return super::unsupported("Dart infallible callback proxy return"),
    })
}

pub fn render_fallible_proxy_return(
    plan: &ReturnPlan<Native, IntoRust>,
    error_type: &TypeRef,
    error_codec: &WritePlan,
    invocation: &str,
    bridge: &CBridgeContract,
    context: &RenderContext<Native>,
) -> Result<Vec<String>> {
    let plan = plan.crossing();
    let mut statements = vec![format!("final _l$fallible = {invocation};")];
    statements.push(
        outcome_check(
            "_l$fallible",
            error_type,
            &error_codec.read_plan(),
            "callback",
            bridge,
            context,
        )?
        .join("\n"),
    );
    match plan {
        ReturnPlan::Void => {}
        ReturnPlan::DirectViaReturnSlot { ty } => statements.push(format!(
            "return {};",
            direct_from_native(ty, "_l$fallible.success", context)?
        )),
        ReturnPlan::EncodedViaReturnSlot { codec, .. } => {
            statements.extend(decode_buffer_return(
                codec,
                "_l$fallible.success",
                "_l$success",
                bridge,
                context,
            )?);
        }
        ReturnPlan::HandleViaReturnSlot {
            target, presence, ..
        } => statements.push(format!(
            "return {};",
            handle_from_native(target, *presence, "_l$fallible.success", context)?
        )),
        _ => return super::unsupported("Dart fallible callback proxy success"),
    }
    Ok(statements)
}

fn render_async_entry(
    declaration: &ImportedMethodDecl<Native, VTableSlot>,
    slot: &CallbackSlot,
    parameters: &[CallbackParameter],
    bridge: &CBridgeContract,
    context: &RenderContext<Native>,
) -> Result<String> {
    let completion = completion_group(slot)?;
    let complete_parameter = slot.parameter(completion.callback());
    let CBridgeType::FunctionPointer {
        params: completion_parameters,
        ..
    } = complete_parameter.ty()
    else {
        return broken("Dart callback completion is not a function pointer");
    };
    let completion_signature = dart_callback_signature(complete_parameter.ty())?;
    let complete = native::parameter_name(complete_parameter.name())?;
    let completion_context = native::parameter_name(slot.parameter(completion.context()).name())?;
    let handle = native::parameter_name(slot.parameters()[0].name())?;
    let method = Name::new(declaration.name()).lower_camel()?;
    let (fallible, value_type) = match completion_parameters.get(2) {
        Some(outcome @ CBridgeType::Fallible(success)) => (
            Some(NativeType::from_c(outcome)?.native().to_owned()),
            (success.as_ref() != &CBridgeType::Void).then_some(success.as_ref()),
        ),
        payload => (None, payload),
    };
    let complete_failed = |error: &str| -> Result<String> {
        let fallible = fallible.as_deref().map_or_else(
            || broken("Dart fallible callback completes without an outcome"),
            Ok,
        )?;
        Ok(format!(
            "{}\n{}",
            failed_outcome(fallible, error),
            completion_call(&completion_context, 0, Some("_l$failed"))
        ))
    };
    let missing_implementation = match (&fallible, completion_parameters.get(2)) {
        (Some(_), _) => complete_failed(
            "_f$encodeUnexpectedCallbackError(StateError('invalid callback handle'))",
        )?,
        (None, Some(payload)) => format!(
            "_l$complete({completion_context}, $$ffi.Struct.create<_$$BoltFFIStatus>()..code = 100, {});",
            native_default(payload)?
        ),
        (None, None) => format!(
            "_l$complete({completion_context}, $$ffi.Struct.create<_$$BoltFFIStatus>()..code = 100);"
        ),
    };
    let mut statements = vec![
        format!("final _l$complete = {complete}.asFunction<{completion_signature}>();"),
        format!("final implementation = _k$handles.get({handle});"),
        format!(
            "if (implementation == null) {{\n{}\n  return;\n}}",
            indent(&missing_implementation, 2)
        ),
    ];
    statements.extend(
        parameters
            .iter()
            .flat_map(|parameter| parameter.entry_setup().iter().cloned()),
    );
    let owned_arguments = parameters
        .iter()
        .enumerate()
        .map(|(index, parameter)| {
            let local = format!("_l$arg{index}");
            statements.push(format!("final {local} = {};", parameter.entry_argument()));
            local
        })
        .collect::<Vec<_>>();
    let call = format!(
        "await implementation.{method}({})",
        owned_arguments.join(", ")
    );
    let mut success = async_success_payload(
        declaration.callable().returns().plan(),
        &call,
        value_type,
        bridge,
        context,
    )?;
    let value = value_type.map(|value_type| match value_type {
        CBridgeType::Buffer => "_l$payloadBuffer",
        _ => "_l$payload",
    });
    match &fallible {
        Some(fallible) => {
            success.push(format!(
                "final _l$fallible = $$ffi.Struct.create<{fallible}>();"
            ));
            success.extend(value.map(|value| format!("_l$fallible.success = {value};")));
            success.push(completion_call(&completion_context, 0, Some("_l$fallible")));
        }
        None => success.push(completion_call(&completion_context, 0, value)),
    }

    let mut catches = Vec::new();
    if let ErrorDecl::EncodedViaReturnSlot { ty, codec, .. } = declaration.callable().error() {
        let binding = error_catch_binding(ty, context)?;
        let c_style_repr = match ty {
            TypeRef::Enum(id) => match context.enumeration(*id) {
                Some(EnumDecl::CStyle(decl)) => Some(decl.repr()),
                _ => None,
            },
            _ => None,
        };
        let mut body = if let Some(repr) = c_style_repr {
            let primitive = repr.primitive();
            let size = primitive_size(primitive);
            let write_method = primitive_write_method(primitive);
            vec![
                format!("final _l$errorStorage = _$$BoltCallocPtr<$$ffi.Uint8>.alloc({size});"),
                format!(
                    "_$$BoltWireEncoder(_$$BoltBufWriter.fromSpan(_l$errorStorage.ptr, _l$errorStorage.len)).{write_method}({}.value);",
                    binding.name
                ),
                format!(
                    "final _l$errorBuffer = _f${}(_l$errorStorage.ptr, {size});",
                    bridge.support().buffer_from_bytes()?.name()
                ),
            ]
        } else {
            encode_value(codec, binding.value.as_str(), "_l$error", bridge, context)?
        };
        body.push(complete_failed("_l$errorBuffer")?);
        let unexpected = complete_failed(&format!(
            "_f$encodeUnexpectedCallbackError({})",
            binding.name
        ))?;
        catches.push(format!(
            "catch ({}) {{\n  if ({} is {}) {{\n{}\n  }} else {{\n{}\n  }}\n}}",
            binding.name,
            binding.name,
            binding.ty,
            indent(&body.join("\n"), 4),
            indent(&unexpected, 4)
        ));
    } else {
        let unexpected = match completion_parameters.get(2) {
            Some(payload) => format!(
                "_l$complete({completion_context}, $$ffi.Struct.create<_$$BoltFFIStatus>()..code = 100, {});",
                native_default(payload)?
            ),
            None => format!(
                "_l$complete({completion_context}, $$ffi.Struct.create<_$$BoltFFIStatus>()..code = 100);"
            ),
        };
        catches.push(format!("catch (_l$caught) {{\n  {unexpected}\n}}"));
    }
    statements.push(format!(
        "try {{\n{}\n}} {}",
        indent(&success.join("\n"), 2),
        catches.join(" ")
    ));
    Ok(statements.join("\n"))
}

fn render_async_proxy(
    declaration: &ImportedMethodDecl<Native, VTableSlot>,
    slot: &CallbackSlot,
    parameters: &[CallbackParameter],
    bridge: &CBridgeContract,
    context: &RenderContext<Native>,
) -> Result<(String, String)> {
    let completion_group = completion_group(slot)?;
    let complete_parameter = slot.parameter(completion_group.callback());
    let CBridgeType::FunctionPointer {
        params: completion_parameters,
        ..
    } = complete_parameter.ty()
    else {
        return broken("Dart callback completion is not a function pointer");
    };
    let native_completion_signature = native_callback_signature(complete_parameter.ty())?;
    let dart_completion_parameters = completion_parameters
        .iter()
        .enumerate()
        .map(|(index, ty)| {
            NativeType::from_c(ty).map(|ty| format!("{} _p$value{index}", ty.dart()))
        })
        .collect::<Result<Vec<_>>>()?
        .join(", ");
    let public_return = public_return_type(declaration.callable().returns().plan(), context)?;
    let mut statements =
        vec!["if (_handle.handle == 0) throw StateError('callback has been disposed');".to_owned()];
    statements.extend(parameters.iter().flat_map(|parameter| {
        parameter
            .proxy_setup()
            .iter()
            .filter(|line| !line.is_empty())
            .cloned()
    }));
    statements.push(format!(
        "final _l$completer = $$async.Completer<{public_return}>();"
    ));
    let (fallible, value_type) = match completion_parameters.get(2) {
        Some(CBridgeType::Fallible(success)) => (
            true,
            (success.as_ref() != &CBridgeType::Void).then_some(success.as_ref()),
        ),
        payload => (false, payload),
    };
    let value = match fallible {
        true => "_p$value2.success",
        false => "_p$value2",
    };
    let success = async_proxy_success(
        declaration.callable().returns().plan(),
        value_type.map(|_| value),
        bridge,
        context,
    )?;
    let settled = match (declaration.callable().error(), fallible) {
        (ErrorDecl::None(_), false) => success,
        (ErrorDecl::EncodedViaReturnSlot { ty, codec, .. }, true) => {
            let decode = codec
                .read_plan()
                .render_with(&mut Reader::new("_l$errorReader", context))?
                .into_source();
            vec![format!(
                "if (_p$value2.outcome == 0) {{\n{}\n}} else {{\n  try {{\n    if (_p$value2.outcome != 1) {{ throw $$BoltException('BoltFFI rejected the callback arguments'); }}\n    final _l$errorReader = _$$BoltWireDecoder(_$$BoltBufReader.fromSpan(_p$value2.error.ptr, _p$value2.error.len));\n    _l$completer.completeError({});\n  }} catch (_l$rejected) {{\n    _l$completer.completeError(_l$rejected);\n  }} finally {{\n    _f${}(_p$value2.error);\n  }}\n}}",
                indent(&success.join("\n"), 2),
                error_throw(ty, &decode)?,
                bridge.support().buffer_free()?.name()
            )]
        }
        _ => {
            return broken(
                "Dart async callback completion payload does not match the error channel",
            );
        }
    };
    let pending = format!("_k${}$completions", slot.name());
    let completion = format!("_k${}$completion", slot.name());
    let complete = format!("_m${}$complete", slot.name());
    let mut completion_body = vec![
        format!("final _l$completer = {pending}.remove(_p$value0.address);"),
        "if (_l$completer == null) return;".to_owned(),
        format!("{completion}.keepIsolateAlive = {pending}.isNotEmpty;"),
        format!(
            "if (_p$value1.code == 0) {{\n{}\n}}",
            indent(&settled.join("\n"), 2)
        ),
        "else {\n  _l$completer.completeError($$BoltException('callback failed with status ${_p$value1.code}'));\n}"
            .to_owned(),
    ];
    let buffer_free = bridge.support().buffer_free()?.name().to_owned();
    match (value_type == Some(&CBridgeType::Buffer), fallible) {
        (false, _) => {}
        (true, false) => completion_body.push(format!(
            "if (_p$value2.ptr != $$ffi.nullptr) _f${buffer_free}(_p$value2);"
        )),
        (true, true) => completion_body.push(format!(
            "if (_p$value1.code == 0 && _p$value2.outcome == 0) _f${buffer_free}(_p$value2.success);"
        )),
    }
    let members = [
        invoker(slot)?,
        format!(
            "static final {pending} = _$$BoltFFIHandleMap<$$async.Completer<{public_return}>>();"
        ),
        format!(
            "static final {completion} = $$ffi.NativeCallable<{native_completion_signature}>.listener({complete})\n  ..keepIsolateAlive = false;"
        ),
        format!(
            "static void {complete}({dart_completion_parameters}) {{\n{}\n}}",
            indent(&completion_body.join("\n"), 2)
        ),
    ];
    statements.push(format!("final _l$id = {pending}.insert(_l$completer);"));
    statements.push(format!("{completion}.keepIsolateAlive = true;"));
    let mut arguments = vec![None; slot.parameters().len()];
    arguments[0] = Some("_handle.handle".to_owned());
    populate_source_arguments(&mut arguments, slot, parameters)?;
    arguments[completion_group.callback().position()] =
        Some(format!("{completion}.nativeFunction"));
    arguments[completion_group.context().position()] =
        Some("$$ffi.Pointer.fromAddress(_l$id)".to_owned());
    statements.extend(released(
        vec![format!(
            "_v${}({});",
            slot.name(),
            complete_arguments(arguments)?.join(", ")
        )],
        parameters,
    ));
    statements.push("return _l$completer.future;".to_owned());
    Ok((members.join("\n\n"), statements.join("\n")))
}

fn async_success_payload(
    plan: &ReturnPlan<Native, IntoRust>,
    call: &str,
    payload: Option<&CBridgeType>,
    bridge: &CBridgeContract,
    context: &RenderContext<Native>,
) -> Result<Vec<String>> {
    let plan = plan.crossing();
    let Some(payload) = payload else {
        return match plan {
            ReturnPlan::Void => Ok(vec![format!("{call};")]),
            _ => broken("Dart async callback payload is missing"),
        };
    };
    match (plan, payload) {
        (ReturnPlan::DirectViaReturnSlot { ty }, _) => Ok(vec![format!(
            "final _l$payload = {};",
            direct_into_native(ty, call, context)?
        )]),
        (ReturnPlan::EncodedViaReturnSlot { codec, .. }, CBridgeType::Buffer) => {
            let mut statements = vec![format!("final _l$value = {call};")];
            statements.extend(encode_value(
                codec,
                "_l$value",
                "_l$payload",
                bridge,
                context,
            )?);
            Ok(statements)
        }
        (ReturnPlan::ScalarOptionViaReturnSlot { .. }, option @ CBridgeType::Option(_)) => {
            Ok(vec![format!(
                "final _l$payload = {};",
                NativeType::from_c(option)?.lent_option(0, call)
            )])
        }
        (ReturnPlan::DirectVecViaReturnSlot { element }, CBridgeType::Buffer) => {
            encode_direct_vector(call, element, "_l$payload", bridge, context)
        }
        (
            ReturnPlan::HandleViaReturnSlot {
                target, presence, ..
            },
            _,
        ) => Ok(vec![format!(
            "final _l$payload = {};",
            handle_into_native(target, *presence, call, context)?
        )]),
        _ => super::unsupported("Dart async callback success payload"),
    }
}

fn async_proxy_success(
    plan: &ReturnPlan<Native, IntoRust>,
    payload: Option<&str>,
    bridge: &CBridgeContract,
    context: &RenderContext<Native>,
) -> Result<Vec<String>> {
    let plan = plan.crossing();
    let Some(payload) = payload else {
        return match plan {
            ReturnPlan::Void => Ok(vec!["_l$completer.complete();".to_owned()]),
            _ => broken("Dart async callback proxy payload is missing"),
        };
    };
    Ok(match plan {
        ReturnPlan::DirectViaReturnSlot { ty } => vec![format!(
            "_l$completer.complete({});",
            direct_from_native(ty, payload, context)?
        )],
        ReturnPlan::EncodedViaReturnSlot { codec, .. } => {
            let decode = codec
                .read_plan()
                .render_with(&mut Reader::new("_l$successReader", context))?
                .into_source();
            vec![
                format!(
                    "final _l$successReader = _$$BoltWireDecoder(_$$BoltBufReader.fromSpan({payload}.ptr, {payload}.len));"
                ),
                format!("_l$completer.complete({decode});"),
            ]
        }
        ReturnPlan::ScalarOptionViaReturnSlot { .. } => vec![format!(
            "_l$completer.complete({});",
            NativeType::option_value(payload)
        )],
        ReturnPlan::DirectVecViaReturnSlot { element } => {
            direct_vector_decode_statements(element, payload, "_l$decoded", bridge, context)?
                .into_iter()
                .chain(["_l$completer.complete(_l$decoded);".to_owned()])
                .collect()
        }
        ReturnPlan::HandleViaReturnSlot {
            target, presence, ..
        } => vec![format!(
            "_l$completer.complete({});",
            handle_from_native(target, *presence, payload, context)?
        )],
        ReturnPlan::Void => vec!["_l$completer.complete();".to_owned()],
        _ => return super::unsupported("Dart async callback proxy success"),
    })
}

fn encode_value(
    codec: &WritePlan,
    value: &str,
    prefix: &str,
    bridge: &CBridgeContract,
    context: &RenderContext<Native>,
) -> Result<Vec<String>> {
    let storage = format!("{prefix}Storage");
    let writer = format!("{prefix}Writer");
    let buffer = format!("{prefix}Buffer");
    let size = codec
        .size_with(&mut Sizer::new(ValueScope::current(value), context))?
        .into_source();
    let writes = codec
        .render_with(&mut Writer::new(
            &writer,
            ValueScope::current(value),
            context,
        ))
        .into_iter()
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .map(WriteStatement::into_source)
        .collect::<Vec<_>>();
    Ok(vec![
        format!("final {storage} = _$$BoltStoragePool.acquireStorage({size});"),
        format!(
            "final {writer} = _$$BoltWireEncoder(_$$BoltBufWriter.fromSpan({storage}.ptr, {storage}.len));"
        ),
        writes.join("\n"),
        format!("final {buffer} = _f$buffer_symbol({storage}.ptr, {writer}.len);").replace(
            "buffer_symbol",
            bridge.support().buffer_from_bytes()?.name(),
        ),
        format!("_$$BoltStoragePool.releaseStorage({storage});"),
    ])
}

fn encode_direct_vector(
    value: &str,
    element: &DirectVectorElementType,
    prefix: &str,
    bridge: &CBridgeContract,
    _context: &RenderContext<Native>,
) -> Result<Vec<String>> {
    let mut statements = vec![format!("final _l$value = {value};")];
    match element {
        DirectVectorElementType::Primitive(primitive) => {
            let primitive = primitive.primitive();
            let vector = PrimitiveVector::new(primitive)?;
            let native = vector.native();
            statements.push(format!(
                "final {prefix}Storage = _$$BoltCallocPtr<{}>.alloc($$ffi.sizeOf<{}>() * _l$value.length);",
                native.native(), native.native()
            ));
            statements.push(vector.populate(&format!("{prefix}Storage"), "_l$value")?);
            statements.push(format!(
                "final {prefix}Buffer = _f$buffer_symbol({prefix}Storage.ptr.cast<$$ffi.Uint8>(), _l$value.length * $$ffi.sizeOf<{}>());",
                native.native()
            ).replace("buffer_symbol", bridge.support().buffer_from_bytes()?.name()));
        }
        DirectVectorElementType::Record(record) => {
            let native = native::direct_record_struct(bridge, *record)?;
            statements.extend([
                format!("final {prefix}Storage = _$$BoltCallocPtr<{native}>.alloc($$ffi.sizeOf<{native}>() * _l$value.length);"),
                format!("for (var _l$index = 0; _l$index < _l$value.length; _l$index++) {{ _l$value[_l$index]._m$writeStruct(({prefix}Storage.ptr + _l$index)); }}"),
                format!("final {prefix}Buffer = _f$buffer_symbol({prefix}Storage.ptr.cast<$$ffi.Uint8>(), _l$value.length * $$ffi.sizeOf<{native}>());")
                    .replace("buffer_symbol", bridge.support().buffer_from_bytes()?.name()),
            ]);
        }
    }
    Ok(statements)
}

fn decode_buffer_return(
    codec: &WritePlan,
    call: &str,
    prefix: &str,
    bridge: &CBridgeContract,
    context: &RenderContext<Native>,
) -> Result<Vec<String>> {
    let decode = codec
        .read_plan()
        .render_with(&mut Reader::new(format!("{prefix}Reader"), context))?
        .into_source();
    Ok(vec![
        format!("final {prefix}Buffer = {call};"),
        format!(
            "try {{\n  final {prefix}Reader = _$$BoltWireDecoder(_$$BoltBufReader.fromSpan({prefix}Buffer.ptr, {prefix}Buffer.len));\n  return {decode};\n}} finally {{\n  _f${}({prefix}Buffer);\n}}",
            bridge.support().buffer_free()?.name()
        ),
    ])
}

fn decode_direct_vector_return(
    element: &DirectVectorElementType,
    call: &str,
    prefix: &str,
    bridge: &CBridgeContract,
    context: &RenderContext<Native>,
) -> Result<Vec<String>> {
    let mut statements = vec![format!("final {prefix}Buffer = {call};")];
    statements.push("try {".to_owned());
    statements.extend(
        direct_vector_decode_statements(
            element,
            &format!("{prefix}Buffer"),
            "_l$value",
            bridge,
            context,
        )?
        .into_iter()
        .map(|statement| format!("  {statement}")),
    );
    statements.push("  return _l$value;".to_owned());
    statements.push(format!(
        "}} finally {{\n  _f${}({prefix}Buffer);\n}}",
        bridge.support().buffer_free()?.name()
    ));
    Ok(statements)
}

fn direct_vector_decode_statements(
    element: &DirectVectorElementType,
    buffer: &str,
    value: &str,
    bridge: &CBridgeContract,
    context: &RenderContext<Native>,
) -> Result<Vec<String>> {
    Ok(match element {
        DirectVectorElementType::Primitive(primitive) => {
            let primitive = primitive.primitive();
            let vector = PrimitiveVector::new(primitive)?;
            let length = format!(
                "{buffer}.len ~/ $$ffi.sizeOf<{}>()",
                vector.native().native()
            );
            let expression = vector.copied_from(&format!("{buffer}.ptr"), &length)?;
            vec![format!("final {value} = {expression};")]
        }
        DirectVectorElementType::Record(record) => {
            let public = type_name::direct_value(&DirectValueType::Record(*record), context)?;
            let native = native::direct_record_struct(bridge, *record)?;
            vec![
                format!("final _l$count = {buffer}.len ~/ $$ffi.sizeOf<{native}>();"),
                format!(
                    "final {value} = List<{public}>.generate(_l$count, (_l$index) => {public}._m$fromStruct(({buffer}.ptr.cast<{native}>() + _l$index).ref));"
                ),
            ]
        }
    })
}

fn direct_into_native(
    ty: &DirectValueType,
    expression: &str,
    _context: &RenderContext<Native>,
) -> Result<String> {
    Ok(match ty {
        DirectValueType::Primitive(_) => expression.to_owned(),
        DirectValueType::Enum(_) => format!("({expression}).value"),
        DirectValueType::Record(_) => format!("({expression})._m$toStruct()"),
    })
}

fn direct_from_native(
    ty: &DirectValueType,
    expression: &str,
    context: &RenderContext<Native>,
) -> Result<String> {
    Ok(match ty {
        DirectValueType::Primitive(_) => expression.to_owned(),
        DirectValueType::Enum(_) => format!(
            "{}._m$fromDiscriminant({expression})",
            type_name::direct_value(ty, context)?
        ),
        DirectValueType::Record(_) => format!(
            "{}._m$fromStruct({expression})",
            type_name::direct_value(ty, context)?
        ),
    })
}

fn handle_into_native(
    target: &HandleTarget,
    presence: HandlePresence,
    expression: &str,
    context: &RenderContext<Native>,
) -> Result<String> {
    match target {
        HandleTarget::Class(_) => Ok(match presence {
            HandlePresence::Required => format!("({expression})._handle"),
            HandlePresence::Nullable => format!("({expression})?._handle ?? 0"),
        }),
        HandleTarget::Callback(id) => Ok(format!(
            "_{}Bridge.create({expression})",
            callback_type(*id, context)?
        )),
        HandleTarget::Stream(_) => super::unsupported("Dart callback stream return"),
    }
}

fn handle_from_native(
    target: &HandleTarget,
    presence: HandlePresence,
    expression: &str,
    context: &RenderContext<Native>,
) -> Result<String> {
    let required = type_name::handle(target, HandlePresence::Required, context)?;
    match target {
        HandleTarget::Class(_) => Ok(match presence {
            HandlePresence::Required => format!("{required}._({expression})"),
            HandlePresence::Nullable => {
                format!("{expression} == 0 ? null : {required}._({expression})")
            }
        }),
        HandleTarget::Callback(_) => Ok(match presence {
            HandlePresence::Required => format!("_{required}Bridge.wrap({expression})"),
            HandlePresence::Nullable => {
                format!("{expression}.handle == 0 ? null : _{required}Bridge.wrap({expression})")
            }
        }),
        HandleTarget::Stream(_) => super::unsupported("Dart callback stream proxy return"),
    }
}

pub fn public_return_type(
    plan: &ReturnPlan<Native, IntoRust>,
    context: &RenderContext<Native>,
) -> Result<TypeFragment> {
    if let ReturnPlan::Custom { id, .. } = plan {
        return type_name::type_ref(&TypeRef::Custom(*id), context);
    }
    Ok(match plan {
        ReturnPlan::Void => TypeFragment::new("void"),
        ReturnPlan::DirectViaReturnSlot { ty } => type_name::direct_value(ty, context)?,
        ReturnPlan::EncodedViaReturnSlot { ty, .. } => type_name::type_ref(ty, context)?,
        ReturnPlan::HandleViaReturnSlot {
            target, presence, ..
        } => type_name::handle(target, *presence, context)?,
        ReturnPlan::ScalarOptionViaReturnSlot { primitive, .. } => {
            type_name::primitive_type(*primitive)?.optional()
        }
        ReturnPlan::DirectVecViaReturnSlot { element } => {
            type_name::direct_vector(element, context)?
        }
        _ => return super::unsupported("Dart callback public return type"),
    })
}

fn populate_source_arguments(
    arguments: &mut [Option<String>],
    slot: &CallbackSlot,
    parameters: &[CallbackParameter],
) -> Result<()> {
    slot.source_parameter_groups()
        .iter()
        .zip(parameters)
        .try_for_each(|(group, parameter)| {
            let indices = group_indices(group)?;
            if indices.len() != parameter.proxy_arguments().len() {
                return broken("Dart callback source argument width disagrees with C bridge");
            }
            indices
                .into_iter()
                .zip(parameter.proxy_arguments())
                .for_each(|(index, argument)| arguments[index] = Some(argument.clone()));
            Ok(())
        })
}

fn complete_arguments(arguments: Vec<Option<String>>) -> Result<Vec<String>> {
    arguments
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or(Error::BrokenBridgeContract {
            bridge: "c",
            invariant: "Dart callback native argument is missing",
        })
}

fn native_function_signature(slot: &CallbackSlot) -> Result<String> {
    Ok(format!(
        "{} Function({})",
        NativeType::from_c(slot.returns())?.native(),
        slot.parameters()
            .iter()
            .map(|parameter| NativeType::from_c(parameter.ty()).map(|ty| ty.native().to_owned()))
            .collect::<Result<Vec<_>>>()?
            .join(", ")
    ))
}

fn dart_function_signature(slot: &CallbackSlot) -> Result<String> {
    Ok(format!(
        "{} Function({})",
        NativeType::from_c(slot.returns())?.dart(),
        slot.parameters()
            .iter()
            .map(|parameter| NativeType::from_c(parameter.ty()).map(|ty| ty.dart().to_owned()))
            .collect::<Result<Vec<_>>>()?
            .join(", ")
    ))
}

fn native_callback_signature(ty: &CBridgeType) -> Result<String> {
    NativeType::from_c(ty).and_then(|ty| {
        ty.native()
            .strip_prefix("$$ffi.Pointer<$$ffi.NativeFunction<")
            .and_then(|signature| signature.strip_suffix(">>"))
            .map(str::to_owned)
            .ok_or(Error::BrokenBridgeContract {
                bridge: "c",
                invariant: "Dart callback completion native signature is malformed",
            })
    })
}

fn dart_callback_signature(ty: &CBridgeType) -> Result<String> {
    let CBridgeType::FunctionPointer { returns, params } = ty else {
        return broken("Dart callback completion type");
    };
    Ok(format!(
        "{} Function({})",
        NativeType::from_c(returns)?.dart(),
        params
            .iter()
            .map(|parameter| NativeType::from_c(parameter).map(|ty| ty.dart().to_owned()))
            .collect::<Result<Vec<_>>>()?
            .join(", ")
    ))
}

fn completion_group(slot: &CallbackSlot) -> Result<&CallbackCompletionParameter> {
    match slot.parameter_groups().last() {
        Some(ParameterGroup::CallbackCompletion(completion)) => Ok(completion),
        _ => broken("Dart async callback completion group is missing"),
    }
}

fn failed_outcome(fallible: &str, error: &str) -> String {
    format!(
        "final _l$failed = $$ffi.Struct.create<{fallible}>();\n_l$failed.outcome = 1;\n_l$failed.error = {error};"
    )
}

fn completion_call(context: &str, status: i32, payload: Option<&str>) -> String {
    format!(
        "_l$complete({context}, $$ffi.Struct.create<_$$BoltFFIStatus>()..code = {status}{});",
        payload
            .map(|payload| format!(", {payload}"))
            .unwrap_or_default()
    )
}

fn native_exceptional_return(ty: &CBridgeType) -> Result<String> {
    Ok(match exceptional_return_value(ty)? {
        Some(value) => format!(", {value}"),
        None => String::new(),
    })
}

pub fn exceptional_return_value(ty: &CBridgeType) -> Result<Option<String>> {
    Ok(match ty {
        CBridgeType::Void
        | CBridgeType::Status
        | CBridgeType::Buffer
        | CBridgeType::String
        | CBridgeType::Span
        | CBridgeType::Option(_)
        | CBridgeType::Fallible(_)
        | CBridgeType::CallbackHandle(_)
        | CBridgeType::Named(_)
        | CBridgeType::DirectRecord(_)
        | CBridgeType::FutureHandle
        | CBridgeType::ConstPointer(_)
        | CBridgeType::MutPointer(_)
        | CBridgeType::FunctionPointer { .. } => None,
        _ => Some(native_default(ty)?),
    })
}

pub fn native_default(ty: &CBridgeType) -> Result<String> {
    Ok(match ty {
        CBridgeType::Void => String::new(),
        CBridgeType::Bool => "false".to_owned(),
        CBridgeType::Float32 | CBridgeType::Float64 => "0.0".to_owned(),
        CBridgeType::Int8
        | CBridgeType::Uint8
        | CBridgeType::Int16
        | CBridgeType::Uint16
        | CBridgeType::Int32
        | CBridgeType::Uint32
        | CBridgeType::Int64
        | CBridgeType::Uint64
        | CBridgeType::SignedPointerWidth
        | CBridgeType::PointerWidth
        | CBridgeType::StreamPollResult
        | CBridgeType::WaitResult
        | CBridgeType::CStyleEnum { .. } => "0".to_owned(),
        CBridgeType::FutureHandle
        | CBridgeType::ConstPointer(_)
        | CBridgeType::MutPointer(_)
        | CBridgeType::FunctionPointer { .. } => "$$ffi.nullptr".to_owned(),
        CBridgeType::Status => "$$ffi.Struct.create<_$$BoltFFIStatus>()".to_owned(),
        CBridgeType::Buffer => "$$ffi.Struct.create<_$$BoltFFIBuf>()".to_owned(),
        CBridgeType::String => "$$ffi.Struct.create<_$$BoltFFIString>()".to_owned(),
        CBridgeType::CallbackHandle(_) => "$$ffi.Struct.create<_$$BoltCallbackHandle>()".to_owned(),
        CBridgeType::Named(name) | CBridgeType::DirectRecord(name) => {
            format!("$$ffi.Struct.create<_$${}>()", name.as_str())
        }
        CBridgeType::Span | CBridgeType::SpanMut => {
            "$$ffi.Struct.create<_$$BoltFFISpan>()".to_owned()
        }
        CBridgeType::Writeback => "$$ffi.Struct.create<_$$BoltFFIWriteback>()".to_owned(),
        CBridgeType::Option(_) | CBridgeType::Fallible(_) | CBridgeType::Closure { .. } => format!(
            "$$ffi.Struct.create<{}>()",
            NativeType::from_c(ty)?.native()
        ),
    })
}

struct ErrorBinding {
    ty: TypeFragment,
    name: Identifier,
    value: Expression,
}

fn error_catch_binding(ty: &TypeRef, context: &RenderContext<Native>) -> Result<ErrorBinding> {
    Ok(match ty {
        TypeRef::String => ErrorBinding {
            ty: TypeFragment::new("Object"),
            name: Identifier::parse("_l$caught")?,
            value: Expression::new(
                "_l$caught is $$BoltException ? _l$caught.message : _l$caught.toString()",
            ),
        },
        TypeRef::Record(_) | TypeRef::Enum(_) => {
            let ty = type_name::type_ref(ty, context)?;
            ErrorBinding {
                ty,
                name: Identifier::parse("_l$caught")?,
                value: Expression::new("_l$caught"),
            }
        }
        _ => return super::unsupported("Dart callback error payload type"),
    })
}

fn callback_type(
    id: boltffi_binding::CallbackId,
    context: &RenderContext<Native>,
) -> Result<TypeFragment> {
    type_name::handle(
        &HandleTarget::Callback(id),
        HandlePresence::Required,
        context,
    )
}

fn broken<T>(invariant: &'static str) -> Result<T> {
    Err(Error::BrokenBridgeContract {
        bridge: "c",
        invariant,
    })
}
