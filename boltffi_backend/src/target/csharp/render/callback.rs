use askama::Template;
use boltffi_binding::{
    CallbackDecl, CanonicalName, Crossing, DirectValueType, DirectVectorElementType, EnumDecl,
    HandlePresence, HandleTarget, MethodDecl, Native, Primitive, Receive, TypeRef, VTableSlot,
    native,
};

use crate::{
    bridge::c::{self as c, CBridgeContract, CallbackSlot, ParameterKind, Type as CBridgeType},
    core::{AuxChunk, Emitted, Error, HelperId, Result},
};

use super::super::{
    codec::{ReadExpression, Reader, Writer, primitive_write_method},
    name_style::{Name, Namespace},
    syntax::{Expression, Identifier, Statement, TypeFragment},
    type_name,
};
use super::Context;
use super::{
    CopyBufferTemplate, FreeBufferTemplate, OwnedArgument, OwnedCallTemplate, Runtime, direct_type,
    direct_vector_element_type, element_requires_alignment, lent_elements_reader, primitive_type,
};

#[derive(Template)]
#[template(path = "target/csharp/callback.cs", escape = "none")]
struct CallbackTemplate<'callback> {
    callback: &'callback Callback,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::target::csharp) struct Callback {
    namespace: Namespace,
    name: Identifier,
    proxy_name: Identifier,
    bridge_name: Identifier,
    register_entry: String,
    create_entry: String,
    methods: Vec<CallbackMethod>,
    requires_wire_runtime: bool,
    requires_async_runtime: bool,
    vtable_read: String,
    vtable_size: String,
    clone_delegate: String,
    free_delegate: String,
    free_buffer_entry: super::super::syntax::Literal,
    copy_buffer_entry: super::super::syntax::Literal,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct CallbackMethod {
    name: Identifier,
    slot_name: Identifier,
    public_return_type: TypeFragment,
    returns_void: bool,
    parameters: Vec<CallbackParameter>,
    asynchronous: bool,
    native_return_type: TypeFragment,
    return_marshal_i1: bool,
    native_parameters: String,
    entry_body: Statement,
    proxy_body: Statement,
    completion_delegate: Option<String>,
    requires_wire_runtime: bool,
    lends_aligned_elements: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct CallbackParameter {
    name: Identifier,
    ty: TypeFragment,
}

struct ReceivedClass {
    carrier: Identifier,
    wrapper: Identifier,
    pending: Identifier,
    class: TypeFragment,
    presence: HandlePresence,
}

#[derive(Template)]
#[template(path = "target/csharp/callback_class_arguments.cs", escape = "none")]
struct ReceivedClassesTemplate<'call> {
    classes: &'call [ReceivedClass],
    body: &'call Statement,
}

struct LoweredParameters {
    received_classes: Vec<ReceivedClass>,
    proxy_owned: Vec<OwnedArgument>,
    public: Vec<CallbackParameter>,
    entry_setup: Vec<String>,
    entry_arguments: Vec<String>,
    proxy_setup: Vec<String>,
    proxy_arguments: Vec<String>,
    proxy_cleanup: Vec<String>,
    wire: bool,
    aligned: bool,
}

impl Callback {
    pub(in crate::target::csharp) fn from_declaration(
        declaration: &CallbackDecl<Native>,
        namespace: Namespace,
        bridge: &CBridgeContract,
        context: &Context,
    ) -> Result<Self> {
        let c_callback =
            bridge
                .source_callback(declaration.id())
                .ok_or(Error::BrokenBridgeContract {
                    bridge: "c",
                    invariant: "callback protocol is missing from the C bridge",
                })?;
        let source_methods = declaration.protocol().vtable().methods();
        if source_methods.len() != c_callback.methods().len() {
            return Err(Error::BrokenBridgeContract {
                bridge: "c",
                invariant: "callback method count does not match the C bridge",
            });
        }
        let name = Name::new(declaration.name()).pascal()?;
        let bridge_name = Identifier::parse(format!("{name}Bridge"))?;
        let methods = source_methods
            .iter()
            .zip(c_callback.methods())
            .map(|(method, slot)| {
                CallbackMethod::from_declaration(method, slot, &bridge_name, bridge, context)
            })
            .collect::<Result<Vec<_>>>()?;
        let features = context.features();
        let requires_async_runtime = !features.run_continuations_asynchronously
            && methods.iter().any(|method| method.asynchronous);
        Ok(Self {
            namespace,
            proxy_name: Identifier::parse(format!("{name}Proxy"))?,
            vtable_read: features
                .ptr_to_structure(&format!("{bridge_name}.VTable"), "handle.vtable"),
            vtable_size: features.marshal_size_of("VTable"),
            clone_delegate: features
                .delegate_for_pointer(&format!("{bridge_name}.CloneFn"), "vtable.clone"),
            free_delegate: features
                .delegate_for_pointer(&format!("{bridge_name}.FreeFn"), "vtable.free"),
            requires_async_runtime,
            bridge_name,
            register_entry: declaration.protocol().register().name().as_str().to_owned(),
            create_entry: declaration
                .protocol()
                .create_handle()
                .name()
                .as_str()
                .to_owned(),
            requires_wire_runtime: methods.iter().any(CallbackMethod::requires_wire_runtime),
            free_buffer_entry: super::super::syntax::Literal::string(
                bridge.support().buffer_free()?.name(),
            ),
            copy_buffer_entry: super::super::syntax::Literal::string(
                bridge.support().buffer_from_bytes()?.name(),
            ),
            methods,
            name,
        })
    }

    pub(in crate::target::csharp) fn namespace_type_names(&self) -> Result<Vec<Identifier>> {
        Ok(vec![
            self.name.clone(),
            self.proxy_name.clone(),
            self.bridge_name.clone(),
        ])
    }

    pub(in crate::target::csharp) fn render(&self) -> Result<Emitted> {
        let mut emitted = Emitted::primary(CallbackTemplate { callback: self }.render()?)
            .with_aux(Runtime::Callback.forward_decl());
        if self.requires_wire_runtime {
            emitted = emitted.with_aux(Runtime::Wire.forward_decl());
        }
        if self
            .methods
            .iter()
            .any(|method| method.lends_aligned_elements)
        {
            emitted = emitted.with_aux(Runtime::AlignedElements.forward_decl());
        }
        if self.requires_async_runtime {
            emitted = emitted.with_aux(Runtime::Async.forward_decl());
        }
        emitted = emitted
            .with_aux(AuxChunk::Helper {
                id: HelperId::new(CanonicalName::single("csharp_free_buffer")),
                text: FreeBufferTemplate {
                    entry_point: &self.free_buffer_entry,
                }
                .render()?
                .into(),
            })
            .with_aux(AuxChunk::Helper {
                id: HelperId::new(CanonicalName::single("csharp_copy_buffer")),
                text: CopyBufferTemplate {
                    entry_point: &self.copy_buffer_entry,
                }
                .render()?
                .into(),
            });
        Ok(emitted)
    }
}

impl CallbackMethod {
    fn from_declaration(
        declaration: &MethodDecl<Native, VTableSlot>,
        slot: &CallbackSlot,
        bridge_name: &Identifier,
        bridge: &CBridgeContract,
        context: &Context,
    ) -> Result<Self> {
        let name = Name::new(declaration.name()).pascal()?;
        let asynchronous = declaration.callable().is_async();
        let lowered = LoweredParameters::from_declaration(declaration, slot, bridge, context)?;
        let public_return_type = public_return_type(declaration.callable().returns(), context)?;
        let native_return_type = c_type(slot.returns(), bridge, context)?;
        let return_marshal_i1 = slot.returns() == &CBridgeType::Bool;
        let completion_delegate = completion_delegate(&name, slot, bridge, context)?;
        let native_parameters = slot
            .slots()
            .iter()
            .map(|parameter| {
                native_parameter(
                    parameter.name(),
                    parameter.ty(),
                    completion_delegate.as_ref().map(|_| &name),
                    bridge,
                    context,
                )
            })
            .collect::<Result<Vec<_>>>()?
            .join(", ");
        let error = declaration.callable().error();
        let entry_body = match (asynchronous, &error) {
            (false, None) => render_entry_body(declaration, &name, &lowered, slot, context)?,
            (false, Some(_)) => {
                render_fallible_entry_body(declaration, &name, &lowered, slot, bridge, context)?
            }
            (true, _) => {
                render_async_entry_body(declaration, &name, &lowered, slot, bridge, context)?
            }
        };
        let entry_body = if lowered.received_classes.is_empty() {
            entry_body
        } else {
            Statement::new(
                ReceivedClassesTemplate {
                    classes: &lowered.received_classes,
                    body: &entry_body,
                }
                .render()?,
            )
        };
        let proxy_body = match (asynchronous, &error) {
            (false, None) => render_proxy_body(declaration, &name, bridge_name, &lowered, context)?,
            (false, Some(_)) => render_fallible_proxy_body(
                declaration,
                &name,
                bridge_name,
                &lowered,
                slot,
                context,
            )?,
            (true, _) => {
                render_async_proxy_body(declaration, &name, bridge_name, &lowered, slot, context)?
            }
        };
        Ok(Self {
            name,
            slot_name: Identifier::escape(slot.name().as_str())?,
            public_return_type,
            returns_void: declaration.callable().returns().is_none(),
            parameters: lowered.public,
            asynchronous,
            native_return_type,
            return_marshal_i1,
            native_parameters,
            entry_body,
            proxy_body,
            completion_delegate,
            requires_wire_runtime: lowered.wire,
            lends_aligned_elements: lowered.aligned,
        })
    }

    fn requires_wire_runtime(&self) -> bool {
        self.requires_wire_runtime
            || self.native_return_type.to_string() == "FfiBuf"
            || self.native_parameters.contains("FfiBuf")
            || self
                .completion_delegate
                .as_deref()
                .is_some_and(|delegate| delegate.contains("FfiBuf"))
    }
}

impl LoweredParameters {
    fn from_declaration(
        declaration: &MethodDecl<Native, VTableSlot>,
        slot: &CallbackSlot,
        _bridge: &CBridgeContract,
        context: &Context,
    ) -> Result<Self> {
        let mut lowered = Self {
            received_classes: Vec::new(),
            proxy_owned: Vec::new(),
            public: Vec::new(),
            entry_setup: Vec::new(),
            entry_arguments: Vec::new(),
            proxy_setup: Vec::new(),
            proxy_arguments: Vec::new(),
            proxy_cleanup: Vec::new(),
            wire: false,
            aligned: false,
        };
        for (parameter, c_parameter) in declaration.callable().params().iter().zip(slot.params()) {
            if parameter.crossing().as_closure().is_some() {
                return super::unsupported("callback closure parameter");
            }
            let name = Name::new(parameter.name()).camel()?;
            match parameter.crossing().resolved() {
                Crossing::Direct(ty) => {
                    let native_name = Identifier::escape(c_parameter.name())?;
                    lowered.public.push(CallbackParameter {
                        name: name.clone(),
                        ty: direct_type(ty, context)?,
                    });
                    lowered.entry_arguments.push(native_name.to_string());
                    lowered.proxy_arguments.push(name.to_string());
                }
                Crossing::Encoded(encoded) => {
                    let (ty, codec) = (encoded.ty(), encoded.read());
                    lowered.wire = true;
                    let span = Identifier::escape(c_parameter.name())?;
                    let reader = Identifier::parse(format!("boltffi{name}Reader"))?;
                    let decode = codec
                        .render_with(&mut Reader::new(reader.clone(), context))
                        .map(ReadExpression::into_expression)?;
                    lowered.public.push(CallbackParameter {
                        name: name.clone(),
                        ty: type_name::type_ref(ty, context)?,
                    });
                    lowered.entry_setup.push(format!(
                        "WireReader {reader} = new WireReader({span}.ptr, {span}.len);"
                    ));
                    lowered.entry_arguments.push(decode.to_string());
                    let writer = Identifier::parse(format!("boltffi{name}Writer"))?;
                    let bytes = Identifier::parse(format!("boltffi{name}Bytes"))?;
                    let pin = Identifier::parse(format!("boltffi{name}Pin"))?;
                    let ptr = Identifier::parse(format!("boltffi{name}Ptr"))?;
                    let writes = codec
                        .write_self_value()
                        .render_with(&mut Writer::new(
                            writer.clone(),
                            Expression::identifier(name.clone()),
                            context,
                        ))
                        .into_iter()
                        .collect::<Result<Vec<_>>>()?;
                    lowered.proxy_setup.push(format!(
                        "WireWriter {writer} = new WireWriter();\n{}\nbyte[] {bytes} = {writer}.ToArray();\nglobal::System.Runtime.InteropServices.GCHandle {pin} = default;\nnint {ptr} = 0;",
                        writes
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                            .join("\n")
                    ));
                    lowered.proxy_setup.push(format!(
                        "if ({bytes}.Length != 0)\n{{\n    {pin} = global::System.Runtime.InteropServices.GCHandle.Alloc({bytes}, global::System.Runtime.InteropServices.GCHandleType.Pinned);\n    {ptr} = {pin}.AddrOfPinnedObject();\n}}"
                    ));
                    lowered.proxy_arguments.push(format!(
                        "new FfiSpan {{ ptr = {ptr}, len = (nuint){bytes}.Length }}"
                    ));
                    lowered
                        .proxy_cleanup
                        .push(format!("if ({pin}.IsAllocated) {pin}.Free();"));
                }
                Crossing::ScalarOption { primitive, .. } => {
                    lowered.public.push(CallbackParameter {
                        name: name.clone(),
                        ty: TypeFragment::new(format!("{}?", primitive_type(*primitive))),
                    });
                    lowered
                        .entry_arguments
                        .push(Identifier::escape(c_parameter.name())?.to_string());
                    lowered.proxy_arguments.push(name.to_string());
                }
                Crossing::DirectVec { element, .. } => {
                    lowered.wire = true;
                    let span = Identifier::escape(c_parameter.name())?;
                    let element_type = direct_vector_element_type(element, None, context)?;
                    let reader = Identifier::parse(format!("boltffi{name}Reader"))?;
                    lowered.public.push(CallbackParameter {
                        name: name.clone(),
                        ty: TypeFragment::new(format!("{element_type}[]")),
                    });
                    lowered.entry_setup.push(lent_elements_reader(
                        &reader,
                        &span,
                        &element_type,
                        context,
                    ));
                    lowered.entry_arguments.push(match element {
                        DirectVectorElementType::Primitive(primitive)
                            if primitive.primitive() == Primitive::Bool =>
                        {
                            format!("{reader}.ReadRawBoolArray()")
                        }
                        _ => format!("{reader}.ReadRawArray<{element_type}>()"),
                    });
                    let pin = Identifier::parse(format!("boltffi{name}Pin"))?;
                    let ptr = Identifier::parse(format!("boltffi{name}Ptr"))?;
                    let pinned_value = match element {
                        DirectVectorElementType::Primitive(primitive)
                            if primitive.primitive() == Primitive::Bool =>
                        {
                            let bytes = Identifier::parse(format!("boltffi{name}Bytes"))?;
                            lowered.proxy_setup.push(format!(
                                "byte[] {bytes} = new byte[{name}.Length];\nfor (int boltffiIndex = 0; boltffiIndex < {name}.Length; boltffiIndex++) {bytes}[boltffiIndex] = {name}[boltffiIndex] ? (byte)1 : (byte)0;"
                            ));
                            bytes.to_string()
                        }
                        _ => name.to_string(),
                    };
                    lowered.proxy_setup.push(format!(
                        "global::System.Runtime.InteropServices.GCHandle {pin} = default;\nnint {ptr} = 0;\nif ({name}.Length != 0)\n{{\n    {pin} = global::System.Runtime.InteropServices.GCHandle.Alloc({pinned_value}, global::System.Runtime.InteropServices.GCHandleType.Pinned);\n    {ptr} = {pin}.AddrOfPinnedObject();\n}}"
                    ));
                    let lent = match element_requires_alignment(element, context) {
                        false => ptr.to_string(),
                        true => {
                            lowered.aligned = true;
                            let aligned = Identifier::parse(format!("boltffi{name}Aligned"))?;
                            lowered.proxy_setup.push(format!(
                                "FfiAlignedElements {aligned} = new FfiAlignedElements({ptr}, (nint){name}.Length * {}, {});",
                                context.features().element_size(&element_type.to_string()),
                                parameter.receive() == Receive::ByMutRef
                            ));
                            lowered.proxy_cleanup.push(format!("{aligned}.Dispose();"));
                            format!("{aligned}.Pointer")
                        }
                    };
                    lowered.proxy_arguments.push(format!(
                        "new FfiSpan {{ ptr = {lent}, len = (nuint){name}.Length }}"
                    ));
                    lowered
                        .proxy_cleanup
                        .push(format!("if ({pin}.IsAllocated) {pin}.Free();"));
                }
                Crossing::Handle {
                    target, presence, ..
                } => {
                    let native_name = Identifier::escape(c_parameter.name())?;
                    let (ty, entry, proxy) = match target {
                        HandleTarget::Class(class) => {
                            let ty = type_name::class(*class, context)?;
                            let local = Identifier::parse(format!("__boltffiOwnedHandle{name}"))?;
                            let wrapper = Identifier::parse(format!("__boltffiClass{name}"))?;
                            lowered.received_classes.push(ReceivedClass {
                                carrier: native_name.clone(),
                                wrapper: wrapper.clone(),
                                pending: Identifier::parse(format!("__boltffiPending{name}"))?,
                                class: ty.clone(),
                                presence: *presence,
                            });
                            lowered.proxy_owned.push(OwnedArgument::Class {
                                parameter: name.clone(),
                                class: ty.clone(),
                                local: local.clone(),
                                presence: *presence,
                            });
                            (ty.clone(), wrapper.to_string(), format!("{local}.Handle"))
                        }
                        HandleTarget::Callback(callback) => {
                            let ty = type_name::callback(*callback, context)?;
                            (
                                ty.clone(),
                                match presence {
                                    HandlePresence::Required => {
                                        format!("{ty}Bridge.Wrap({native_name})")
                                    }
                                    HandlePresence::Nullable => format!(
                                        "{native_name}.IsNull ? null : {ty}Bridge.Wrap({native_name})"
                                    ),
                                },
                                format!("{ty}Bridge.Create({name})"),
                            )
                        }
                        _ => return super::unsupported("stream callback handle parameter"),
                    };
                    lowered.public.push(CallbackParameter {
                        name: name.clone(),
                        ty: match presence {
                            HandlePresence::Required => ty,
                            HandlePresence::Nullable => TypeFragment::new(format!("{ty}?")),
                        },
                    });
                    lowered.entry_arguments.push(entry);
                    lowered.proxy_arguments.push(proxy);
                }
                _ => return super::unsupported("unknown callback parameter"),
            }
        }
        if !lowered.received_classes.is_empty() {
            lowered
                .entry_arguments
                .iter_mut()
                .zip(&lowered.public)
                .enumerate()
                .try_for_each(|(index, (argument, parameter))| {
                    let local = Identifier::parse(format!("__boltffiArgument{index}"))?;
                    lowered.entry_setup.push(
                        Statement::local(&local, &parameter.ty, &Expression::new(argument.clone()))
                            .to_string(),
                    );
                    *argument = local.to_string();
                    Ok::<_, Error>(())
                })?;
        }
        Ok(lowered)
    }
}

fn render_entry_body(
    declaration: &MethodDecl<Native, VTableSlot>,
    method_name: &Identifier,
    parameters: &LoweredParameters,
    slot: &CallbackSlot,
    context: &Context,
) -> Result<Statement> {
    let arguments = parameters.entry_arguments.join(", ");
    let mut body = vec![format!(
        "if (!Handles.TryGetValue(handle, out var implementation)) {}",
        match slot.returns() {
            CBridgeType::Void => "return;".to_owned(),
            _ => "return default;".to_owned(),
        }
    )];
    body.extend(parameters.entry_setup.iter().cloned());
    if !parameters.received_classes.is_empty() {
        body.push("__boltffiClassesDelivered = true;".to_owned());
    }
    let call = format!("implementation.{method_name}({arguments})");
    match declaration.callable().returns().map(Crossing::resolved) {
        None => body.push(format!("{call};")),
        Some(Crossing::Direct(_) | Crossing::ScalarOption { .. }) => {
            body.push(format!("return {call};"))
        }
        Some(Crossing::Encoded(encoded)) => {
            let codec = encoded.write();
            let writer = Identifier::parse("boltffiReturnWriter")?;
            let value = Identifier::parse("boltffiValue")?;
            let writes = codec
                .render_with(&mut Writer::new(
                    writer.clone(),
                    Expression::identifier(value.clone()),
                    context,
                ))
                .into_iter()
                .collect::<Result<Vec<_>>>()?;
            body.push(format!("var {value} = {call};"));
            body.push(format!("WireWriter {writer} = new WireWriter();"));
            body.extend(writes.into_iter().map(|statement| statement.to_string()));
            body.push(format!("return FfiBuf.FromBytes({writer}.ToArray());"));
        }
        Some(Crossing::DirectVec { element, .. }) => {
            body.push(format!("var boltffiValue = {call};"));
            body.push(match element {
                DirectVectorElementType::Primitive(primitive)
                    if primitive.primitive() == Primitive::Bool =>
                {
                    "return FfiBuf.FromRawBoolArray(boltffiValue);".to_owned()
                }
                _ => "return FfiBuf.FromRawArray(boltffiValue);".to_owned(),
            });
        }
        Some(Crossing::Handle {
            target, presence, ..
        }) => {
            let value = format!("var boltffiValue = {call};");
            body.push(value);
            body.push(match target {
                HandleTarget::Class(_) => match presence {
                    HandlePresence::Required => "return boltffiValue.Handle;".to_owned(),
                    HandlePresence::Nullable => "return boltffiValue?.Handle ?? 0;".to_owned(),
                },
                HandleTarget::Callback(callback) => {
                    let ty = type_name::callback(*callback, context)?;
                    format!("return {ty}Bridge.Create(boltffiValue);")
                }
                _ => return super::unsupported("stream callback handle return"),
            });
        }
        _ => return super::unsupported("callback return shape"),
    }
    Ok(Statement::new(indent_lines(&body, 12)))
}

fn render_fallible_entry_body(
    declaration: &MethodDecl<Native, VTableSlot>,
    method_name: &Identifier,
    parameters: &LoweredParameters,
    slot: &CallbackSlot,
    bridge: &CBridgeContract,
    context: &Context,
) -> Result<Statement> {
    let Some(error) = declaration
        .callable()
        .error()
        .filter(|error| error.shape() == native::BufferShape::Buffer)
    else {
        return super::unsupported("callback encoded error channel");
    };
    let error_type = error.ty();
    let CBridgeType::Fallible(_) = slot.returns() else {
        return broken_callback("fallible callback does not return an outcome");
    };
    let fallible = c_type(slot.returns(), bridge, context)?;
    let arguments = parameters.entry_arguments.join(", ");
    let call = format!("implementation.{method_name}({arguments})");
    let mut success = vec![
        "if (!Handles.TryGetValue(handle, out var implementation)) throw new global::System.InvalidOperationException(\"invalid callback handle\");".to_owned(),
    ];
    success.extend(parameters.entry_setup.iter().cloned());
    if !parameters.received_classes.is_empty() {
        success.push("__boltffiClassesDelivered = true;".to_owned());
    }
    match declaration.callable().returns().map(Crossing::resolved) {
        None => {
            success.push(format!("{call};"));
            success.push("return default;".to_owned());
        }
        Some(Crossing::Direct(DirectValueType::Primitive(Primitive::Bool))) => success.push(
            format!("return new {fallible} {{ success = (byte)({call} ? 1 : 0) }};"),
        ),
        Some(Crossing::Direct(_)) => {
            success.push(format!("return new {fallible} {{ success = {call} }};"))
        }
        Some(Crossing::Encoded(encoded)) => {
            let codec = encoded.write();
            let writer = Identifier::parse("boltffiSuccessWriter")?;
            let value = Identifier::parse("boltffiValue")?;
            let writes = codec
                .render_with(&mut Writer::new(
                    writer.clone(),
                    Expression::identifier(value.clone()),
                    context,
                ))
                .into_iter()
                .collect::<Result<Vec<_>>>()?;
            success.push(format!("var {value} = {call};"));
            success.push(format!("WireWriter {writer} = new WireWriter();"));
            success.extend(writes.into_iter().map(|statement| statement.to_string()));
            success.push(format!(
                "return new {fallible} {{ success = FfiBuf.FromBytes({writer}.ToArray()) }};"
            ));
        }
        _ => return super::unsupported("fallible callback success return shape"),
    }

    let (exception_type, error, failure) =
        super::caught_error(error_type, error.write(), context, |bytes| {
            format!("return new {fallible} {{ outcome = 1, error = {bytes} }};")
        })?;

    let mut body = vec![format!(
        "try\n{{\n{}\n}}\ncatch ({exception_type} {error})\n{{\n{}\n}}",
        indent_lines(&success, 4),
        indent_lines(&failure, 4),
    )];
    if !matches!(error_type, TypeRef::String) {
        body.push(format!("catch (global::System.Exception boltffiUnexpectedError)\n{{\n    return new {fallible} {{ outcome = 1, error = FfiBuf.FromUnexpectedCallbackError(boltffiUnexpectedError) }};\n}}"));
    }
    Ok(Statement::new(indent_lines(&body, 12)))
}

fn render_proxy_body(
    declaration: &MethodDecl<Native, VTableSlot>,
    method_name: &Identifier,
    bridge_name: &Identifier,
    parameters: &LoweredParameters,
    context: &Context,
) -> Result<Statement> {
    let slot_name = Name::new(declaration.name()).snake();
    let mut before = vec![
        "if (this.handle.IsNull) throw new global::System.ObjectDisposedException(GetType().Name);"
            .to_owned(),
        format!(
            "{bridge_name}.{method_name}Fn invoke = {};",
            context.features().delegate_for_pointer(
                &format!("{bridge_name}.{method_name}Fn"),
                &format!("vtable.{slot_name}")
            )
        ),
    ];
    before.extend(parameters.proxy_setup.iter().cloned());
    let mut arguments = vec!["this.handle.handle".to_owned()];
    arguments.extend(parameters.proxy_arguments.iter().cloned());
    let call = format!("invoke({})", arguments.join(", "));
    let (transfer, call) = if parameters.proxy_owned.is_empty() {
        (None, call)
    } else {
        (
            Some(
                OwnedCallTemplate {
                    arguments: &parameters.proxy_owned,
                    invocation: &Expression::new(call),
                    asynchronous: false,
                    returns_value: declaration.callable().returns().is_some(),
                }
                .render()?,
            ),
            "__boltffiCallResult".to_owned(),
        )
    };
    let call_body = match declaration.callable().returns().map(Crossing::resolved) {
        None if !parameters.proxy_owned.is_empty() => String::new(),
        None => format!("{call};"),
        Some(Crossing::Direct(_) | Crossing::ScalarOption { .. }) => {
            format!("return {call};")
        }
        Some(Crossing::Encoded(encoded)) => {
            let reader = Identifier::parse("boltffiReturnReader")?;
            let decode = encoded
                .read()
                .render_with(&mut Reader::new(reader.clone(), context))
                .map(ReadExpression::into_expression)?;
            format!(
                "FfiBuf boltffiBuffer = {call};\ntry\n{{\n    WireReader {reader} = new WireReader(boltffiBuffer);\n    return {decode};\n}}\nfinally\n{{\n    NativeMethods.FreeBuf(boltffiBuffer);\n}}"
            )
        }
        Some(Crossing::DirectVec { element, .. }) => {
            let element_type = direct_vector_element_type(element, None, context)?;
            let decode = match element {
                DirectVectorElementType::Primitive(primitive)
                    if primitive.primitive() == Primitive::Bool =>
                {
                    "boltffiReturnReader.ReadRawBoolArray()".to_owned()
                }
                _ => format!("boltffiReturnReader.ReadRawArray<{element_type}>()"),
            };
            format!(
                "FfiBuf boltffiBuffer = {call};\ntry\n{{\n    WireReader boltffiReturnReader = new WireReader(boltffiBuffer);\n    return {decode};\n}}\nfinally\n{{\n    NativeMethods.FreeBuf(boltffiBuffer);\n}}"
            )
        }
        Some(Crossing::Handle {
            target, presence, ..
        }) => {
            let ty = match target {
                HandleTarget::Class(class) => type_name::class(*class, context)?,
                HandleTarget::Callback(callback) => type_name::callback(*callback, context)?,
                _ => return super::unsupported("stream callback handle return"),
            };
            let native = format!("var boltffiHandle = {call};");
            let wrap = match target {
                HandleTarget::Class(_) => match presence {
                    HandlePresence::Required => format!("return new {ty}(boltffiHandle);"),
                    HandlePresence::Nullable => {
                        format!("return boltffiHandle == 0 ? null : new {ty}(boltffiHandle);")
                    }
                },
                HandleTarget::Callback(_) => match presence {
                    HandlePresence::Required => {
                        format!("return {ty}Bridge.Wrap(boltffiHandle);")
                    }
                    HandlePresence::Nullable => format!(
                        "return boltffiHandle.IsNull ? null : {ty}Bridge.Wrap(boltffiHandle);"
                    ),
                },
                _ => unreachable!(),
            };
            format!("{native}\n{wrap}")
        }
        _ => return super::unsupported("callback proxy return shape"),
    };
    let call_body = match transfer {
        Some(transfer) => format!("{transfer}\n{call_body}"),
        None => call_body,
    };
    if parameters.proxy_cleanup.is_empty() {
        before.push(call_body);
    } else {
        before.push(format!(
            "try\n{{\n{}\n}}\nfinally\n{{\n{}\n}}",
            indent_lines(&[call_body], 4),
            indent_lines(&parameters.proxy_cleanup, 4),
        ));
    }
    Ok(Statement::new(indent_lines(&before, 12)))
}

fn render_fallible_proxy_body(
    declaration: &MethodDecl<Native, VTableSlot>,
    method_name: &Identifier,
    bridge_name: &Identifier,
    parameters: &LoweredParameters,
    slot: &CallbackSlot,
    context: &Context,
) -> Result<Statement> {
    let Some(error) = declaration
        .callable()
        .error()
        .filter(|error| error.shape() == native::BufferShape::Buffer)
    else {
        return super::unsupported("callback encoded error channel");
    };
    let error_type = error.ty();
    let CBridgeType::Fallible(success) = slot.returns() else {
        return broken_callback("fallible callback does not return an outcome");
    };
    let slot_name = Name::new(declaration.name()).snake();
    let mut before = vec![
        "if (this.handle.IsNull) throw new global::System.ObjectDisposedException(GetType().Name);"
            .to_owned(),
        format!(
            "{bridge_name}.{method_name}Fn invoke = {};",
            context.features().delegate_for_pointer(
                &format!("{bridge_name}.{method_name}Fn"),
                &format!("vtable.{slot_name}")
            )
        ),
    ];
    before.extend(parameters.proxy_setup.iter().cloned());
    let arguments = std::iter::once("this.handle.handle".to_owned())
        .chain(parameters.proxy_arguments.iter().cloned())
        .collect::<Vec<_>>();
    let call = format!("invoke({})", arguments.join(", "));
    let error_reader = Identifier::parse("boltffiErrorReader")?;
    let decode_error = error
        .read()
        .render_with(&mut Reader::new(error_reader.clone(), context))
        .map(ReadExpression::into_expression)?;
    let throw = callback_error_throw(error_type, decode_error, context)?;
    let mut call_body = if parameters.proxy_owned.is_empty() {
        vec![format!("var boltffiFallible = {call};")]
    } else {
        vec![
            OwnedCallTemplate {
                arguments: &parameters.proxy_owned,
                invocation: &Expression::new(call),
                asynchronous: false,
                returns_value: true,
            }
            .render()?,
            "var boltffiFallible = __boltffiCallResult;".to_owned(),
        ]
    };
    call_body.push(super::outcome_check(
        "boltffiFallible",
        &error_reader,
        &throw,
        "callback",
    ));
    match declaration.callable().returns().map(Crossing::resolved) {
        None => {}
        Some(Crossing::Direct(_)) if success.as_ref() == &CBridgeType::Bool => {
            call_body.push("return boltffiFallible.success != 0;".to_owned())
        }
        Some(Crossing::Direct(_)) => call_body.push("return boltffiFallible.success;".to_owned()),
        Some(Crossing::Encoded(encoded)) => {
            let reader = Identifier::parse("boltffiSuccessReader")?;
            let decode = encoded
                .read()
                .render_with(&mut Reader::new(reader.clone(), context))
                .map(ReadExpression::into_expression)?;
            call_body.push(format!(
                "try\n{{\n    WireReader {reader} = new WireReader(boltffiFallible.success);\n    return {decode};\n}}\nfinally\n{{\n    NativeMethods.FreeBuf(boltffiFallible.success);\n}}"
            ));
        }
        _ => return super::unsupported("fallible callback proxy success shape"),
    }
    let call_body = call_body.join("\n");
    if parameters.proxy_cleanup.is_empty() {
        before.push(call_body);
    } else {
        before.push(format!(
            "try\n{{\n{}\n}}\nfinally\n{{\n{}\n}}",
            indent_lines(&[call_body], 4),
            indent_lines(&parameters.proxy_cleanup, 4),
        ));
    }
    Ok(Statement::new(indent_lines(&before, 12)))
}

fn callback_error_throw(
    ty: &TypeRef,
    decoded: Expression,
    context: &Context,
) -> Result<Expression> {
    match ty {
        TypeRef::String => Ok(Expression::new(format!("new BoltException({decoded})"))),
        TypeRef::Record(_) | TypeRef::Enum(_) => {
            let ty = type_name::type_ref(ty, context)?;
            Ok(Expression::new(format!("new {ty}Exception({decoded})")))
        }
        _ => super::unsupported("callback encoded error type"),
    }
}

fn public_return_type(plan: Option<&Crossing<Native>>, context: &Context) -> Result<TypeFragment> {
    match plan.map(Crossing::resolved) {
        None => Ok(TypeFragment::void()),
        Some(Crossing::Direct(ty)) => direct_type(ty, context),
        Some(Crossing::Encoded(encoded)) => type_name::type_ref(encoded.ty(), context),
        Some(Crossing::Handle {
            target, presence, ..
        }) => {
            let ty = match target {
                HandleTarget::Class(class) => type_name::class(*class, context)?,
                HandleTarget::Callback(callback) => type_name::callback(*callback, context)?,
                _ => return super::unsupported("callback stream handle return"),
            };
            Ok(match presence {
                HandlePresence::Required => ty,
                HandlePresence::Nullable => TypeFragment::new(format!("{ty}?")),
            })
        }
        Some(Crossing::ScalarOption { primitive, .. }) => Ok(TypeFragment::new(format!(
            "{}?",
            primitive_type(*primitive)
        ))),
        Some(Crossing::DirectVec { element, .. }) => Ok(TypeFragment::new(format!(
            "{}[]",
            direct_vector_element_type(element, None, context)?
        ))),
        _ => super::unsupported("callback public return type"),
    }
}

pub(in crate::target::csharp) fn c_type(
    ty: &CBridgeType,
    bridge: &CBridgeContract,
    context: &Context,
) -> Result<TypeFragment> {
    Ok(match ty {
        CBridgeType::Void => TypeFragment::void(),
        CBridgeType::Bool => TypeFragment::new("bool"),
        CBridgeType::Int8 => TypeFragment::new("sbyte"),
        CBridgeType::Uint8 => TypeFragment::new("byte"),
        CBridgeType::Int16 => TypeFragment::new("short"),
        CBridgeType::Uint16 => TypeFragment::new("ushort"),
        CBridgeType::Int32 => TypeFragment::new("int"),
        CBridgeType::Uint32 => TypeFragment::new("uint"),
        CBridgeType::Int64 => TypeFragment::new("long"),
        CBridgeType::Uint64 => TypeFragment::new("ulong"),
        CBridgeType::Float32 => TypeFragment::new("float"),
        CBridgeType::Float64 => TypeFragment::new("double"),
        CBridgeType::SignedPointerWidth => TypeFragment::new("nint"),
        CBridgeType::PointerWidth => TypeFragment::new("nuint"),
        CBridgeType::Status => TypeFragment::new("FfiStatus"),
        CBridgeType::Buffer => TypeFragment::new("FfiBuf"),
        CBridgeType::Span => TypeFragment::new("FfiSpan"),
        CBridgeType::Option(value) => match value.as_ref() {
            CBridgeType::Bool => TypeFragment::new("FfiOptionBool"),
            _ => TypeFragment::new(
                context
                    .features()
                    .option_type(&c_type(value, bridge, context)?.to_string()),
            ),
        },
        CBridgeType::Fallible(success) => match success.as_ref() {
            CBridgeType::Void => TypeFragment::new("FfiFallibleVoid"),
            _ => TypeFragment::new(
                context
                    .features()
                    .fallible_type(&fallible_success_type(success, bridge, context)?.to_string()),
            ),
        },
        CBridgeType::FutureHandle | CBridgeType::ConstPointer(_) | CBridgeType::MutPointer(_) => {
            TypeFragment::new("nint")
        }
        CBridgeType::CallbackHandle(_) => TypeFragment::new("BoltFFICallbackHandle"),
        CBridgeType::DirectRecord(name) => {
            let (id, _) = bridge
                .source_direct_records()
                .iter()
                .find(|(_, record)| record.name() == name.as_str())
                .ok_or(Error::BrokenBridgeContract {
                    bridge: "c",
                    invariant: "callback direct record type is missing",
                })?;
            type_name::record(*id, context)?
        }
        CBridgeType::CStyleEnum { name, .. } => {
            let (id, _) = bridge
                .source_c_style_enums()
                .iter()
                .find(|(_, enumeration)| enumeration.name() == name.as_str())
                .ok_or(Error::BrokenBridgeContract {
                    bridge: "c",
                    invariant: "callback C-style enum type is missing",
                })?;
            type_name::enumeration(*id, context)?
        }
        _ => return super::unsupported("callback C ABI type"),
    })
}

/// Spells the success field of a fallible carrier, which holds `bool` as a byte.
pub(super) fn fallible_success_type(
    success: &CBridgeType,
    bridge: &CBridgeContract,
    context: &Context,
) -> Result<TypeFragment> {
    match success {
        CBridgeType::Bool => Ok(TypeFragment::new("byte")),
        _ => c_type(success, bridge, context),
    }
}

fn native_parameter(
    name: &str,
    ty: &CBridgeType,
    completion: Option<&Identifier>,
    bridge: &CBridgeContract,
    context: &Context,
) -> Result<String> {
    let name = Identifier::escape(name)?;
    match ty {
        CBridgeType::MutPointer(inner) if inner.as_ref() == &CBridgeType::Void => {
            Ok(format!("nint {name}"))
        }
        CBridgeType::MutPointer(inner) => Ok(format!(
            "{}out {} {name}",
            bool_parameter_attribute(inner),
            c_type(inner, bridge, context)?
        )),
        CBridgeType::FunctionPointer { .. } => completion
            .map(|method| format!("{method}Completion {name}"))
            .ok_or(Error::UnsupportedTarget {
                target: "csharp",
                shape: "callback function pointer parameter",
            }),
        CBridgeType::Bool => Ok(format!("{}bool {name}", bool_parameter_attribute(ty))),
        _ => Ok(format!("{} {name}", c_type(ty, bridge, context)?)),
    }
}

fn completion_delegate(
    method: &Identifier,
    slot: &CallbackSlot,
    bridge: &CBridgeContract,
    context: &Context,
) -> Result<Option<String>> {
    let Some(completion) = slot
        .completion()
        .and_then(|completion| completion.slots().into_iter().next())
    else {
        return Ok(None);
    };
    let CBridgeType::FunctionPointer { returns, params } = completion.ty() else {
        return Ok(None);
    };
    let params = params
        .iter()
        .enumerate()
        .map(|(index, ty)| {
            Ok(format!(
                "{}{} arg{index}",
                bool_parameter_attribute(ty),
                c_type(ty, bridge, context)?
            ))
        })
        .collect::<Result<Vec<_>>>()?
        .join(", ");
    Ok(Some(format!(
        "        [global::System.Runtime.InteropServices.UnmanagedFunctionPointer(global::System.Runtime.InteropServices.CallingConvention.Cdecl)]\n        internal delegate {} {method}Completion({params});",
        c_type(returns, bridge, context)?
    )))
}

fn bool_parameter_attribute(ty: &CBridgeType) -> &'static str {
    match ty {
        CBridgeType::Bool => {
            "[global::System.Runtime.InteropServices.MarshalAs(global::System.Runtime.InteropServices.UnmanagedType.I1)] "
        }
        _ => "",
    }
}

fn render_async_entry_body(
    declaration: &MethodDecl<Native, VTableSlot>,
    method_name: &Identifier,
    parameters: &LoweredParameters,
    slot: &CallbackSlot,
    bridge: &CBridgeContract,
    context: &Context,
) -> Result<Statement> {
    let Some(completion) = slot.completion() else {
        return broken_callback("async callback completion group");
    };
    let ParameterKind::CallbackCompletion {
        payload: payload_type,
    } = completion.kind()
    else {
        return broken_callback("async callback completion group");
    };
    let completion_slots = completion.slots();
    let [callback, completion_context] = completion_slots.as_slice() else {
        return broken_callback("async callback completion group");
    };
    let callback = Identifier::escape(callback.name())?;
    let completion_context = Identifier::escape(completion_context.name())?;
    let payload = payload_type.as_ref().map(|_| "boltffiPayload");
    let fallible = match payload_type {
        Some(outcome @ CBridgeType::Fallible(success)) => {
            Some((c_type(outcome, bridge, context)?, success.as_ref()))
        }
        _ => None,
    };
    let payload_is_buffer = fallible.is_none() && payload_type == &Some(CBridgeType::Buffer);
    let complete = |value: &str| match &fallible {
        Some((outcome, CBridgeType::Bool)) => {
            format!("boltffiComplete(0, new {outcome} {{ success = (byte)({value} ? 1 : 0) }});")
        }
        Some((outcome, _)) => format!("boltffiComplete(0, new {outcome} {{ success = {value} }});"),
        None => format!("boltffiComplete(0, {value});"),
    };
    let fail = |status: &str, error: &str| match &fallible {
        Some((outcome, _)) => {
            format!("boltffiComplete(0, new {outcome} {{ outcome = 1, error = {error} }});")
        }
        None => format!("boltffiComplete({status}, {error});"),
    };
    let arguments = parameters.entry_arguments.join(", ");
    let call = format!("await implementation.{method_name}({arguments}).ConfigureAwait(false)");
    let invalid_handle = match &fallible {
        Some(_) => fail(
            "100",
            "FfiBuf.FromUnexpectedCallbackError(new global::System.InvalidOperationException(\"invalid callback handle\"))",
        ),
        None => "boltffiComplete(100, default);".to_owned(),
    };
    let mut success = vec![format!(
        "if (!Handles.TryGetValue(handle, out var implementation))\n{{\n    {invalid_handle}\n    return;\n}}"
    )];
    success.extend(parameters.entry_setup.iter().cloned());
    match declaration.callable().returns().map(Crossing::resolved) {
        None => {
            success.push(format!("{call};"));
            success.push("boltffiComplete(0, default);".to_owned());
        }
        Some(Crossing::Direct(ty)) if payload_is_buffer => {
            let write = direct_wire_write(ty, "boltffiSuccessWriter", "boltffiValue", context)?;
            success.push(format!("var boltffiValue = {call};"));
            success.push("WireWriter boltffiSuccessWriter = new WireWriter();".to_owned());
            success.push(write);
            success.push(complete("FfiBuf.FromBytes(boltffiSuccessWriter.ToArray())"));
        }
        Some(Crossing::Direct(_) | Crossing::ScalarOption { .. }) => {
            success.push(format!("var boltffiValue = {call};"));
            success.push(complete("boltffiValue"));
        }
        Some(Crossing::Encoded(encoded)) => {
            let codec = encoded.write();
            let writes = codec
                .render_with(&mut Writer::new(
                    Identifier::parse("boltffiSuccessWriter")?,
                    Expression::identifier(Identifier::parse("boltffiValue")?),
                    context,
                ))
                .into_iter()
                .collect::<Result<Vec<_>>>()?;
            success.push(format!("var boltffiValue = {call};"));
            success.push("WireWriter boltffiSuccessWriter = new WireWriter();".to_owned());
            success.extend(writes.into_iter().map(|statement| statement.to_string()));
            success.push(complete("FfiBuf.FromBytes(boltffiSuccessWriter.ToArray())"));
        }
        Some(Crossing::DirectVec { element, .. }) => {
            success.push(format!("var boltffiValue = {call};"));
            success.push(match element {
                DirectVectorElementType::Primitive(primitive)
                    if primitive.primitive() == Primitive::Bool =>
                {
                    complete("FfiBuf.FromRawBoolArray(boltffiValue)")
                }
                _ => complete("FfiBuf.FromRawArray(boltffiValue)"),
            });
        }
        Some(Crossing::Handle { target, .. }) => {
            success.push(format!("var boltffiValue = {call};"));
            success.push(match target {
                HandleTarget::Class(_) => complete("boltffiValue.Handle"),
                HandleTarget::Callback(callback) => {
                    let ty = type_name::callback(*callback, context)?;
                    complete(&format!("{ty}Bridge.Create(boltffiValue)"))
                }
                _ => return super::unsupported("async stream callback return"),
            });
        }
        _ => return super::unsupported("async callback return shape"),
    }

    let mut catches = Vec::new();
    let mut catches_all_exceptions = false;
    let mut unexpected_failure = "catch\n{\n    boltffiComplete(100, default);\n}".to_owned();
    if let Some(error) = declaration
        .callable()
        .error()
        .filter(|error| error.shape() == native::BufferShape::Buffer)
    {
        let ty = error.ty();
        catches_all_exceptions = matches!(ty, TypeRef::String);
        unexpected_failure = format!(
            "catch (global::System.Exception boltffiUnexpectedError)\n{{\n    {}\n}}",
            fail(
                "100",
                "FfiBuf.FromUnexpectedCallbackError(boltffiUnexpectedError)"
            )
        );
        let (exception, error, body) =
            super::caught_error(ty, error.write(), context, |bytes| fail("1", &bytes))?;
        catches.push(format!(
            "catch ({exception} {error})\n{{\n{}\n}}",
            indent_lines(&body, 4)
        ));
    }
    if !catches_all_exceptions {
        catches.push(unexpected_failure);
    }
    let complete_values = |status: &str, value: &str| {
        [
            completion_context.to_string(),
            format!("new FfiStatus {{ code = {status} }}"),
        ]
        .into_iter()
        .chain(payload_type.as_ref().map(|_| value.to_owned()))
        .collect::<Vec<_>>()
        .join(", ")
    };
    let local_payload = payload.unwrap_or("_");
    let body = vec![
        format!(
            "void boltffiComplete(int boltffiStatus, {} {local_payload}) => {callback}({});",
            payload_type
                .as_ref()
                .map(|ty| c_type(ty, bridge, context))
                .transpose()?
                .unwrap_or_else(|| TypeFragment::new("object?")),
            complete_values("boltffiStatus", local_payload),
        ),
        format!(
            "try\n{{\n{}\n}}\n{}",
            indent_lines(&success, 4),
            catches.join("\n")
        ),
    ];
    Ok(Statement::new(indent_lines(&body, 12)))
}

fn render_async_proxy_body(
    declaration: &MethodDecl<Native, VTableSlot>,
    method_name: &Identifier,
    bridge_name: &Identifier,
    parameters: &LoweredParameters,
    slot: &CallbackSlot,
    context: &Context,
) -> Result<Statement> {
    let Some(ParameterKind::CallbackCompletion { payload }) =
        slot.completion().map(c::Parameter::kind)
    else {
        return broken_callback("async callback completion group");
    };
    let has_payload = payload.is_some();
    let (fallible, value_type) = match payload {
        Some(CBridgeType::Fallible(success)) => (true, Some(success.as_ref())),
        payload => (false, payload.as_ref()),
    };
    let value = match fallible {
        true => "boltffiPayload.success",
        false => "boltffiPayload",
    };
    let value_is_buffer = value_type == Some(&CBridgeType::Buffer);
    let returns_void = declaration.callable().returns().is_none();
    let task_type = match returns_void {
        true => TypeFragment::new("bool"),
        false => public_return_type(declaration.callable().returns(), context)?,
    };
    let slot_name = Name::new(declaration.name()).snake();
    let mut body = vec![
        "if (this.handle.IsNull) throw new global::System.ObjectDisposedException(GetType().Name);"
            .to_owned(),
        format!(
            "{bridge_name}.{method_name}Fn invoke = {};",
            context.features().delegate_for_pointer(
                &format!("{bridge_name}.{method_name}Fn"),
                &format!("vtable.{slot_name}")
            )
        ),
    ];
    body.extend(parameters.proxy_setup.iter().cloned());
    body.push(format!(
        "var boltffiCompletionSource = {};",
        context.features().completion_source(&task_type.to_string())
    ));
    body.push(
        "global::System.Runtime.InteropServices.GCHandle boltffiCompletionHandle = default;"
            .to_owned(),
    );
    let completion_parameters = match has_payload {
        true => "(boltffiContext, boltffiStatus, boltffiPayload)",
        false => "(boltffiContext, boltffiStatus)",
    };
    let mut success = Vec::new();
    match declaration.callable().returns().map(Crossing::resolved) {
        None => success.push("boltffiCompletionSource.TrySetResult(true);".to_owned()),
        Some(Crossing::Direct(_)) if fallible && value_type == Some(&CBridgeType::Bool) => {
            success.push(format!(
                "boltffiCompletionSource.TrySetResult({value} != 0);"
            ));
        }
        Some(Crossing::Direct(_) | Crossing::ScalarOption { .. }) => {
            success.push(format!("boltffiCompletionSource.TrySetResult({value});"));
        }
        Some(Crossing::Encoded(encoded)) => {
            let reader = Identifier::parse("boltffiSuccessReader")?;
            let decode = encoded
                .read()
                .render_with(&mut Reader::new(reader.clone(), context))
                .map(ReadExpression::into_expression)?;
            success.push(format!("WireReader {reader} = new WireReader({value});"));
            success.push(format!("boltffiCompletionSource.TrySetResult({decode});"));
        }
        Some(Crossing::DirectVec { element, .. }) => {
            let element_type = direct_vector_element_type(element, None, context)?;
            success.push(format!(
                "WireReader boltffiSuccessReader = new WireReader({value});"
            ));
            success.push(format!(
                "boltffiCompletionSource.TrySetResult({});",
                match element {
                    DirectVectorElementType::Primitive(primitive)
                        if primitive.primitive() == Primitive::Bool =>
                    {
                        "boltffiSuccessReader.ReadRawBoolArray()".to_owned()
                    }
                    _ => format!("boltffiSuccessReader.ReadRawArray<{element_type}>()"),
                }
            ));
        }
        Some(Crossing::Handle {
            target, presence, ..
        }) => {
            let handle = match target {
                HandleTarget::Class(class) => {
                    let ty = type_name::class(*class, context)?;
                    match presence {
                        HandlePresence::Required => format!("new {ty}({value})"),
                        HandlePresence::Nullable => {
                            format!("{value} == 0 ? null : new {ty}({value})")
                        }
                    }
                }
                HandleTarget::Callback(callback) => {
                    let ty = type_name::callback(*callback, context)?;
                    match presence {
                        HandlePresence::Required => format!("{ty}Bridge.Wrap({value})"),
                        HandlePresence::Nullable => {
                            format!("{value}.IsNull ? null : {ty}Bridge.Wrap({value})")
                        }
                    }
                }
                _ => return super::unsupported("async stream callback return"),
            };
            success.push(format!("boltffiCompletionSource.TrySetResult({handle});"));
        }
        _ => return super::unsupported("async callback proxy return shape"),
    }

    let settled = match declaration.callable().error() {
        None if !fallible => success,
        Some(error) if fallible && error.shape() == native::BufferShape::Buffer => {
            let ty = error.ty();
            let reader = Identifier::parse("boltffiErrorReader")?;
            let decode = error
                .read()
                .render_with(&mut Reader::new(reader.clone(), context))
                .map(ReadExpression::into_expression)?;
            let exception = callback_error_throw(ty, decode, context)?;
            vec![format!(
                "if (boltffiPayload.outcome == 0)\n{{\n{}\n}}\nelse\n{{\n    try\n    {{\n        if (boltffiPayload.outcome != 1)\n        {{\n            throw new global::System.InvalidOperationException(\"BoltFFI rejected the callback arguments\");\n        }}\n        WireReader {reader} = new WireReader(boltffiPayload.error);\n        boltffiCompletionSource.TrySetException({exception});\n    }}\n    finally\n    {{\n        NativeMethods.FreeBuf(boltffiPayload.error);\n    }}\n}}",
                indent_lines(&success, 4)
            )]
        }
        _ => {
            return broken_callback(
                "async callback completion payload does not match the error channel",
            );
        }
    };
    let status = [
        format!(
            "if (boltffiStatus.code == 0)\n{{\n{}\n}}",
            indent_lines(&settled, 4)
        ),
        "else\n{\n    boltffiCompletionSource.TrySetException(new global::System.InvalidOperationException($\"callback failed with status code {boltffiStatus.code}\"));\n}"
            .to_owned(),
    ];
    let release_value = match (value_is_buffer, fallible) {
        (false, _) => "",
        (true, false) => {
            "        if (boltffiPayload.ptr != 0) NativeMethods.FreeBuf(boltffiPayload);\n"
        }
        (true, true) => {
            "        if (boltffiStatus.code == 0 && boltffiPayload.outcome == 0) NativeMethods.FreeBuf(boltffiPayload.success);\n"
        }
    };
    body.push(format!(
        "{bridge_name}.{method_name}Completion boltffiCompletion = {completion_parameters} =>\n{{\n    try\n    {{\n{}\n    }}\n    catch (global::System.Exception boltffiException)\n    {{\n        boltffiCompletionSource.TrySetException(boltffiException);\n    }}\n    finally\n    {{\n{release_value}        if (boltffiCompletionHandle.IsAllocated) boltffiCompletionHandle.Free();\n    }}\n}};",
        indent_lines(&status, 8),
    ));
    body.push(
        "boltffiCompletionHandle = global::System.Runtime.InteropServices.GCHandle.Alloc(boltffiCompletion);"
            .to_owned(),
    );

    let arguments = std::iter::once("this.handle.handle".to_owned())
        .chain(parameters.proxy_arguments.iter().cloned())
        .chain([
            "boltffiCompletion".to_owned(),
            "global::System.Runtime.InteropServices.GCHandle.ToIntPtr(boltffiCompletionHandle)"
                .to_owned(),
        ])
        .collect::<Vec<_>>();
    let invoke = format!("invoke({});", arguments.join(", "));
    let call = if parameters.proxy_cleanup.is_empty() {
        invoke
    } else {
        format!(
            "try\n{{\n{}\n}}\nfinally\n{{\n{}\n}}",
            indent_lines(&[invoke], 4),
            indent_lines(&parameters.proxy_cleanup, 4),
        )
    };
    body.push(format!(
        "try\n{{\n{}\n}}\ncatch (global::System.Exception boltffiException)\n{{\n    if (boltffiCompletionHandle.IsAllocated) boltffiCompletionHandle.Free();\n    boltffiCompletionSource.TrySetException(boltffiException);\n}}",
        indent_lines(&[call], 4)
    ));
    body.push("return boltffiCompletionSource.Task;".to_owned());
    Ok(Statement::new(indent_lines(&body, 12)))
}

fn direct_wire_write(
    ty: &DirectValueType,
    writer: &str,
    value: &str,
    context: &Context,
) -> Result<String> {
    match ty {
        DirectValueType::Primitive(primitive) => Ok(format!(
            "{writer}.{}({value});",
            primitive_write_method(*primitive)
        )),
        DirectValueType::Record(_) => Ok(format!("{value}.Encode({writer});")),
        DirectValueType::Enum(id) => {
            let Some(EnumDecl::CStyle(enumeration)) = context.enumeration(*id) else {
                return super::unsupported("direct callback enum wire write");
            };
            let primitive = enumeration.repr().primitive();
            Ok(format!(
                "{writer}.{}(({}){value});",
                primitive_write_method(primitive),
                primitive_type(primitive)
            ))
        }
    }
}

fn broken_callback<T>(invariant: &'static str) -> Result<T> {
    Err(Error::BrokenBridgeContract {
        bridge: "c",
        invariant,
    })
}

fn indent_lines(lines: &[String], spaces: usize) -> String {
    let prefix = " ".repeat(spaces);
    lines
        .iter()
        .flat_map(|line| line.lines())
        .map(|line| format!("{prefix}{line}"))
        .collect::<Vec<_>>()
        .join("\n")
}
