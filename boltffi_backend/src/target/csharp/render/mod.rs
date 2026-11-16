mod callback;
mod class;
mod closure;
mod constant;
mod default_value;
mod documentation;
mod enumeration;
mod parameter;
mod record;
mod stream;

pub(in crate::target::csharp) use callback::Callback;
pub(in crate::target::csharp) use class::Class;
pub(in crate::target::csharp) use constant::{AssociatedConstants, Constant};
pub(in crate::target::csharp) use enumeration::Enumeration;
pub(in crate::target::csharp) use record::Record;
pub(in crate::target::csharp) use stream::Stream;

use std::{collections::BTreeMap, fmt};

use askama::Template;
use boltffi_binding::{
    CanonicalName, ClassId, DeclarationRef, DirectValueType, DirectVectorElementType, DocComment,
    ErrorChannel, ExecutionDecl, ExportedCallable, ExportedMethodDecl, FunctionDecl,
    HandlePresence, HandleTarget, IncomingParam, InitializerDecl, Native, NativeSymbol, OutOfRust,
    ParamPlan, Primitive, ReadPlan, Receive, RecordDecl, ReturnPlan, TypeRef, WritePlan, native,
};

use crate::{
    bridge::c::{CBridgeContract, Function as CFunction, ParameterGroup, Type as CBridgeType},
    core::{
        AuxChunk, Diagnostic, Emitted, Error, FilePath, GeneratedFile, GeneratedOutput, HelperId,
        RenderContext, RenderedDeclaration, Result,
        lexical::{LexicalPlan, NameStem, Scope, with_lexical_plan},
    },
};

use super::{
    codec::{ReadExpression, Reader, Writer},
    name_style::{Name, Namespace},
    syntax::{ArgumentList, Expression, Identifier, Literal, Statement, Syntax, TypeFragment},
    type_name,
};
use documentation::Documentation;
use parameter::{Overload, Parameter};

const TARGET: &str = "csharp";

#[derive(Clone, Debug, Eq, PartialEq)]
struct FunctionNames {
    status: Identifier,
    cancellation_token: Identifier,
    future: Identifier,
    result: Identifier,
    handle: Identifier,
}

impl FunctionNames {
    fn new(parameters: &[Parameter], asynchronous: bool) -> Result<Self> {
        with_lexical_plan::<Syntax, _>(|lexical| {
            let scope = lexical.root();
            for parameter in parameters {
                lexical.reserve_external(scope, parameter.name.clone());
            }
            let has_parameter = |name| {
                parameters
                    .iter()
                    .any(|parameter| parameter.name.as_str() == name)
            };
            let status = allocate_helper(
                lexical,
                scope,
                if asynchronous || has_parameter("status") {
                    "boltffiStatus"
                } else {
                    "status"
                },
            )?;
            let cancellation_token = allocate_helper(
                lexical,
                scope,
                if has_parameter("cancellationToken") {
                    "boltffiCancellationToken"
                } else {
                    "cancellationToken"
                },
            )?;
            let future = allocate_helper(lexical, scope, "boltffiFuture")?;
            let result = allocate_helper(lexical, scope, "boltffiResult")?;
            let handle = allocate_helper(lexical, scope, "boltffiHandle")?;
            Ok(Self {
                status,
                cancellation_token,
                future,
                result,
                handle,
            })
        })
    }
}

fn allocate_helper<'plan>(
    lexical: &mut LexicalPlan<'plan, Syntax>,
    scope: Scope<'plan, Syntax>,
    stem: &str,
) -> Result<Identifier> {
    let declaration = lexical.allocate(scope, &NameStem::new(stem))?;
    Ok(lexical.declare(declaration, Clone::clone).into_parts().0)
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct NativeParameter {
    name: Identifier,
    ty: TypeFragment,
    modifier: &'static str,
    marshal_i1: bool,
    marshal_bool_array: bool,
    array_out: bool,
    byte_array: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum CallSite {
    Free,
    Record {
        owner: DirectValueType,
        name: Identifier,
    },
    Enumeration {
        owner: DirectValueType,
        name: Identifier,
    },
    Class {
        name: Identifier,
        carrier: native::HandleCarrier,
    },
}

#[derive(Clone, Copy)]
struct EncodedReceiverPlan<'plan> {
    read: &'plan ReadPlan,
    write: &'plan WritePlan,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Function {
    documentation: Documentation,
    visibility: &'static str,
    name: Identifier,
    native_name: Identifier,
    parameters: Vec<Parameter>,
    overloads: Vec<Overload>,
    native_parameters: Vec<NativeParameter>,
    public_return_type: TypeFragment,
    returns_void: bool,
    native_return_type: TypeFragment,
    return_marshal_i1: bool,
    checks_status: bool,
    names: FunctionNames,
    is_static: bool,
    extension_owner: Option<TypeFragment>,
    return_after_status: Option<Expression>,
    body: Option<Statement>,
    requires_wire_runtime: bool,
    requires_callback_runtime: bool,
    free_buffer_entry: Option<Literal>,
    copy_buffer_entry: Option<Literal>,
    invocation: Expression,
    entry_point: Literal,
    helper_id: HelperId,
    asynchronous: Option<AsyncCall>,
    closure_helpers: Vec<closure::ClosureHelper>,
    constant_property: bool,
}

#[derive(Template)]
#[template(path = "target/csharp/function.cs", escape = "none")]
struct FunctionTemplate<'function> {
    function: &'function Function,
}

#[derive(Template)]
#[template(path = "target/csharp/native_function.cs", escape = "none")]
struct NativeFunctionTemplate<'function> {
    function: &'function Function,
}

#[derive(Template)]
#[template(path = "target/csharp/owned_call.cs", escape = "none")]
struct OwnedCallTemplate<'call> {
    arguments: &'call [OwnedArgument],
    invocation: &'call Expression,
    asynchronous: bool,
    returns_value: bool,
}

enum OwnedArgument {
    Class {
        parameter: Identifier,
        class: TypeFragment,
        local: Identifier,
        presence: HandlePresence,
    },
    Closure {
        parameter: Identifier,
        local: Identifier,
        presence: HandlePresence,
    },
}

impl OwnedArgument {
    fn local(&self) -> &Identifier {
        match self {
            Self::Class { local, .. } | Self::Closure { local, .. } => local,
        }
    }
}

#[derive(Template)]
#[template(path = "target/csharp/owned_closure.cs", escape = "none")]
struct OwnedClosureTemplate;

#[derive(Template)]
#[template(path = "target/csharp/status.cs", escape = "none")]
struct StatusTemplate;

#[derive(Template)]
#[template(path = "target/csharp/wire.cs", escape = "none")]
struct WireTemplate;

#[derive(Template)]
#[template(path = "target/csharp/async.cs", escape = "none")]
struct AsyncRuntimeTemplate;

#[derive(Template)]
#[template(path = "target/csharp/option.cs", escape = "none")]
struct OptionRuntimeTemplate;

#[derive(Template)]
#[template(path = "target/csharp/fallible.cs", escape = "none")]
struct FallibleRuntimeTemplate;

#[derive(Template)]
#[template(path = "target/csharp/callback_runtime.cs", escape = "none")]
struct CallbackRuntimeTemplate;

#[derive(Template)]
#[template(path = "target/csharp/async_native.cs", escape = "none")]
struct AsyncNativeTemplate<'call> {
    asynchronous: &'call AsyncCall,
}

#[derive(Template)]
#[template(path = "target/csharp/free_buffer.cs", escape = "none")]
struct FreeBufferTemplate<'entry> {
    entry_point: &'entry Literal,
}

#[derive(Template)]
#[template(path = "target/csharp/copy_buffer.cs", escape = "none")]
struct CopyBufferTemplate<'entry> {
    entry_point: &'entry Literal,
}

#[derive(Template)]
#[template(path = "target/csharp/module.cs", escape = "none")]
struct ModuleTemplate<'module> {
    namespace: &'module Namespace,
    class_name: &'module Identifier,
    library: &'module Literal,
    support: &'module [Statement],
    functions: &'module [Statement],
    native_functions: &'module [Statement],
}

impl Function {
    pub(super) fn with_documentation(mut self, doc: Option<&DocComment>) -> Self {
        self.documentation = Documentation::summary(doc, "        ");
        self
    }

    pub(super) fn from_constant_accessor(
        name: &CanonicalName,
        symbol: &NativeSymbol,
        callable: &ExportedCallable<Native>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let name = Name::new(name).pascal()?;
        let mut function = Self::from_callable(
            name.clone(),
            Identifier::parse(format!("Native{name}"))?,
            HelperId::new(CanonicalName::single(symbol.name().as_str())),
            symbol,
            callable,
            CallSite::Free,
            None,
            None,
            bridge,
            context,
        )?;
        if !function.parameters.is_empty() || function.asynchronous.is_some() {
            return unsupported("constant accessor call shape");
        }
        function.constant_property = true;
        Ok(function)
    }

    pub(super) fn from_declaration(
        declaration: &FunctionDecl<Native>,
        type_namespace: Option<&Namespace>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let name = Name::new(declaration.name()).pascal()?;
        Self::from_callable(
            name.clone(),
            Identifier::parse(format!("Native{name}"))?,
            HelperId::new(declaration.name().clone()),
            declaration.symbol(),
            declaration.callable(),
            CallSite::Free,
            type_namespace,
            None,
            bridge,
            context,
        )
        .map(|function| function.with_documentation(declaration.meta().doc()))
    }

    pub(super) fn from_initializer(
        declaration: &InitializerDecl<Native>,
        owner: DirectValueType,
        owner_name: &Identifier,
        extension: bool,
        type_namespace: Option<&Namespace>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        Self::from_associated(
            declaration.name(),
            declaration.symbol(),
            declaration.callable(),
            owner,
            owner_name,
            extension,
            type_namespace,
            None,
            bridge,
            context,
        )
        .map(|function| function.with_documentation(declaration.meta().doc()))
    }

    pub(super) fn from_class_initializer(
        declaration: &InitializerDecl<Native>,
        _owner: ClassId,
        owner_name: &Identifier,
        carrier: native::HandleCarrier,
        type_namespace: Option<&Namespace>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<(Self, bool)> {
        let source_name = Name::new(declaration.name()).pascal()?;
        let primary = source_name.as_str() == "New"
            && matches!(
                declaration.callable().execution(),
                ExecutionDecl::Synchronous(_)
            );
        let public_name = match primary {
            true => Identifier::parse("BoltFfiNew")?,
            false => source_name.clone(),
        };
        let mut function = Self::from_callable(
            public_name.clone(),
            Identifier::parse(format!("Native{owner_name}{source_name}"))?,
            HelperId::new(CanonicalName::single(declaration.symbol().name().as_str())),
            declaration.symbol(),
            declaration.callable(),
            CallSite::Class {
                name: owner_name.clone(),
                carrier,
            },
            type_namespace,
            None,
            bridge,
            context,
        )?;
        if primary {
            function.visibility = "private";
        }
        Ok((function, primary))
    }

    pub(super) fn from_class_method(
        declaration: &ExportedMethodDecl<Native, NativeSymbol>,
        _owner: ClassId,
        owner_name: &Identifier,
        carrier: native::HandleCarrier,
        type_namespace: Option<&Namespace>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let name = Name::new(declaration.name()).pascal()?;
        Self::from_callable(
            name.clone(),
            Identifier::parse(format!("Native{owner_name}{name}"))?,
            HelperId::new(CanonicalName::single(declaration.target().name().as_str())),
            declaration.target(),
            declaration.callable(),
            CallSite::Class {
                name: owner_name.clone(),
                carrier,
            },
            type_namespace,
            None,
            bridge,
            context,
        )
        .map(|function| function.with_documentation(declaration.meta().doc()))
    }

    pub(super) fn from_initializer_qualified(
        declaration: &InitializerDecl<Native>,
        owner: DirectValueType,
        owner_name: &Identifier,
        namespace: &Namespace,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        Self::from_associated(
            declaration.name(),
            declaration.symbol(),
            declaration.callable(),
            owner,
            owner_name,
            false,
            Some(namespace),
            None,
            bridge,
            context,
        )
        .map(|function| function.with_documentation(declaration.meta().doc()))
    }

    pub(super) fn from_method(
        declaration: &ExportedMethodDecl<Native, NativeSymbol>,
        owner: DirectValueType,
        owner_name: &Identifier,
        extension: bool,
        type_namespace: Option<&Namespace>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        Self::from_associated(
            declaration.name(),
            declaration.target(),
            declaration.callable(),
            owner,
            owner_name,
            extension,
            type_namespace,
            None,
            bridge,
            context,
        )
        .map(|function| function.with_documentation(declaration.meta().doc()))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn from_encoded_method(
        declaration: &ExportedMethodDecl<Native, NativeSymbol>,
        owner: DirectValueType,
        owner_name: &Identifier,
        read: &ReadPlan,
        write: &WritePlan,
        type_namespace: Option<&Namespace>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        Self::from_associated(
            declaration.name(),
            declaration.target(),
            declaration.callable(),
            owner,
            owner_name,
            false,
            type_namespace,
            Some(EncodedReceiverPlan { read, write }),
            bridge,
            context,
        )
        .map(|function| function.with_documentation(declaration.meta().doc()))
    }

    #[allow(clippy::too_many_arguments)]
    fn from_associated(
        declaration_name: &CanonicalName,
        symbol: &NativeSymbol,
        callable: &ExportedCallable<Native>,
        owner: DirectValueType,
        owner_name: &Identifier,
        extension: bool,
        type_namespace: Option<&Namespace>,
        encoded_receiver: Option<EncodedReceiverPlan<'_>>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let name = Name::new(declaration_name).pascal()?;
        let call_site = match extension {
            true => CallSite::Enumeration {
                owner,
                name: owner_name.clone(),
            },
            false => CallSite::Record {
                owner,
                name: owner_name.clone(),
            },
        };
        Self::from_callable(
            name.clone(),
            Identifier::parse(format!("Native{owner_name}{name}"))?,
            HelperId::new(CanonicalName::single(symbol.name().as_str())),
            symbol,
            callable,
            call_site,
            type_namespace,
            encoded_receiver,
            bridge,
            context,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn from_callable(
        name: Identifier,
        native_name: Identifier,
        helper_id: HelperId,
        symbol: &NativeSymbol,
        callable: &ExportedCallable<Native>,
        call_site: CallSite,
        type_namespace: Option<&Namespace>,
        encoded_receiver: Option<EncodedReceiverPlan<'_>>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let c_function = bridge_function(symbol, bridge)?;
        let (return_function, async_symbols) = match callable.execution() {
            ExecutionDecl::Synchronous(_) => (c_function, None),
            ExecutionDecl::Asynchronous(native::AsyncProtocol::PollHandle {
                poll,
                complete,
                cancel,
                free,
                ..
            }) => (
                bridge_function(complete, bridge)?,
                Some(AsyncSymbols {
                    poll,
                    complete,
                    cancel,
                    free,
                }),
            ),
            ExecutionDecl::Asynchronous(_) => return unsupported("async function protocol"),
        };
        if async_symbols.is_some() && c_function.returns() != &CBridgeType::FutureHandle {
            return broken_contract("async start function does not return a future handle");
        }
        let parameter_groups = c_function.parameter_groups();
        let mut parameter_group_index = 0;
        let mut native_parameters = Vec::new();
        let mut invocation_arguments = Vec::new();
        let mut completion_native_parameters = Vec::new();
        let mut completion_invocation_arguments = Vec::new();
        let mut return_after_status = None;
        let mut encoded_writeback = None;
        let mut parameter_writebacks = Vec::new();
        let mut setup = Vec::new();
        let mut owned_arguments = Vec::new();
        let mut requires_wire_runtime = false;
        let mut requires_callback_runtime = false;
        let mut requires_copy_buffer = false;
        let mut closure_helpers = Vec::new();
        let mut encoded_error = lower_error(
            callable.error().channel(),
            type_namespace,
            return_function,
            context,
        )?;
        requires_wire_runtime |= encoded_error.is_some();

        if let Some(receive) = callable.receiver() {
            let group =
                parameter_groups
                    .get(parameter_group_index)
                    .ok_or(Error::BrokenBridgeContract {
                        bridge: "c",
                        invariant: "method receiver is missing from the C bridge",
                    })?;
            parameter_group_index += 1;
            let receiver = match (&call_site, encoded_receiver) {
                (CallSite::Class { carrier, name, .. }, None) => {
                    lower_class_receiver(*carrier, name, receive, group, c_function)?
                }
                (_, Some(receiver)) => lower_encoded_receiver(
                    receive,
                    group,
                    receiver,
                    type_namespace,
                    c_function,
                    context,
                )?,
                (CallSite::Record { owner, name }, None) => {
                    lower_receiver(owner, name, receive, false, group, c_function, bridge)?
                }
                (CallSite::Enumeration { owner, name }, None) => {
                    lower_receiver(owner, name, receive, true, group, c_function, bridge)?
                }
                (CallSite::Free, _) => return unsupported("free function receiver"),
            };
            native_parameters.extend(receiver.native_parameters);
            invocation_arguments.extend(receiver.arguments);
            return_after_status = receiver.return_after_status;
            encoded_writeback = receiver.encoded_writeback;
            setup.extend(receiver.setup);
            requires_wire_runtime |= receiver.requires_wire_runtime;
        }

        let mut parameters = Vec::new();
        for parameter in callable.params() {
            let group =
                parameter_groups
                    .get(parameter_group_index)
                    .ok_or(Error::BrokenBridgeContract {
                        bridge: "c",
                        invariant: "function parameter is missing from the C bridge",
                    })?;
            parameter_group_index += 1;
            let name = Name::new(parameter.name()).camel()?;
            let default = Parameter::default_for(parameter, type_namespace, context)?;
            let crossing = match parameter.payload() {
                IncomingParam::Value(plan) => Some(plan.crossing()),
                IncomingParam::Closure(_) => None,
            };
            match (crossing, parameter.payload()) {
                (Some(ParamPlan::Direct { ty, receive }), _) => {
                    let ParameterGroup::Value(index) = group else {
                        return unsupported("mutable direct function parameters");
                    };
                    let c_parameter = c_function.parameter(*index);
                    let modifier =
                        direct_parameter_modifier(ty, *receive, c_parameter.ty(), bridge)?;
                    let rendered_type = direct_type_with(ty, type_namespace, context)?;
                    let marshal_i1 = matches!(ty, DirectValueType::Primitive(Primitive::Bool));
                    parameters.push(Parameter {
                        name: name.clone(),
                        ty: rendered_type.clone(),
                        default,
                    });
                    native_parameters.push(NativeParameter {
                        name: name.clone(),
                        ty: rendered_type,
                        modifier,
                        marshal_i1,
                        marshal_bool_array: false,
                        array_out: false,
                        byte_array: false,
                    });
                    invocation_arguments.push(Expression::identifier(name));
                }
                (
                    Some(ParamPlan::Encoded {
                        ty, codec, shape, ..
                    }),
                    _,
                ) => {
                    let ParameterGroup::Value(index) = group else {
                        return broken_contract(
                            "encoded function parameter does not use one C slot",
                        );
                    };
                    let slot = c_function.parameter(*index).ty();
                    let slot_matches = match shape {
                        native::BufferShape::Span => slot == &CBridgeType::Span,
                        native::BufferShape::SpanMut => slot == &CBridgeType::SpanMut,
                        native::BufferShape::Writeback => {
                            slot == &CBridgeType::MutPointer(Box::new(CBridgeType::Writeback))
                        }
                        _ => return unsupported("encoded function parameter shape"),
                    };
                    if !slot_matches {
                        return broken_contract(
                            "encoded function parameter does not match the C bridge",
                        );
                    }
                    parameters.push(Parameter {
                        name: name.clone(),
                        ty: render_type_ref(ty, type_namespace, context)?,
                        default,
                    });
                    let pinned = generated_identifier(&name, "Pinned")?;
                    let (native_type, slot, modifier, argument) = match shape {
                        native::BufferShape::SpanMut => {
                            setup.push(Statement::new(format!(
                                "using PinnedArray<byte> {pinned} = new PinnedArray<byte>({name});"
                            )));
                            (
                                "FfiSpan",
                                "Span",
                                "",
                                Expression::new(format!("{pinned}.Span")),
                            )
                        }
                        native::BufferShape::Writeback => {
                            if !matches!(ty, TypeRef::Sequence(_)) {
                                return unsupported("mutable encoded non-array parameter");
                            }
                            let bytes = encoded_bytes(&name, codec, context, &mut setup)?;
                            let reader = generated_identifier(&name, "Reader")?;
                            let (writeback, decode) = lent_writeback(
                                &name,
                                &bytes,
                                &reader,
                                &codec.read_plan(),
                                type_namespace,
                                context,
                                &mut setup,
                            )?;
                            parameter_writebacks.push(MutableParameterWriteback {
                                target: name.clone(),
                                buffer: Expression::new(format!("{writeback}.output")),
                                reader,
                                decode,
                            });
                            (
                                "FfiWriteback",
                                "Writeback",
                                "ref ",
                                Expression::new(format!("ref {writeback}")),
                            )
                        }
                        _ => {
                            let bytes = encoded_bytes(&name, codec, context, &mut setup)?;
                            setup.push(Statement::new(format!(
                                "using PinnedArray<byte> {pinned} = new PinnedArray<byte>({bytes});"
                            )));
                            (
                                "FfiSpan",
                                "Span",
                                "",
                                Expression::new(format!("{pinned}.Span")),
                            )
                        }
                    };
                    native_parameters.push(NativeParameter {
                        name: generated_identifier(&name, slot)?,
                        ty: TypeFragment::new(native_type),
                        modifier,
                        marshal_i1: false,
                        marshal_bool_array: false,
                        array_out: false,
                        byte_array: false,
                    });
                    invocation_arguments.push(argument);
                    requires_wire_runtime = true;
                }
                (
                    Some(ParamPlan::Handle {
                        target,
                        carrier,
                        presence,
                        receive,
                    }),
                    _,
                ) => {
                    let ParameterGroup::Value(index) = group else {
                        return broken_contract("handle parameter does not use one C value slot");
                    };
                    if c_function.parameter(*index).ty()
                        != &CBridgeType::handle_target(target, *carrier)?
                    {
                        return broken_contract("handle parameter does not match the C bridge");
                    }
                    let (public_type, argument) = match target {
                        HandleTarget::Class(class) => {
                            let public_type = type_name::class(*class, context)?;
                            let argument = match receive {
                                Receive::ByValue => {
                                    let local = Identifier::parse(format!(
                                        "__boltffiOwnedHandle{}",
                                        owned_arguments.len()
                                    ))?;
                                    let argument = Expression::member(
                                        local.clone(),
                                        Identifier::parse("Handle")?,
                                    );
                                    owned_arguments.push(OwnedArgument::Class {
                                        parameter: name.clone(),
                                        class: public_type.clone(),
                                        local,
                                        presence: *presence,
                                    });
                                    argument.to_string()
                                }
                                Receive::ByRef | Receive::ByMutRef => match presence {
                                    HandlePresence::Required => format!("{name}.Handle"),
                                    HandlePresence::Nullable => format!("{name}?.Handle ?? 0"),
                                },
                            };
                            (public_type, argument)
                        }
                        HandleTarget::Callback(callback) => {
                            requires_callback_runtime = true;
                            let ty = type_name::callback(*callback, context)?;
                            let bridge = format!("{ty}Bridge");
                            (
                                ty,
                                match presence {
                                    HandlePresence::Required => {
                                        format!("{bridge}.Create({name})")
                                    }
                                    HandlePresence::Nullable => {
                                        format!("{bridge}.Create({name})")
                                    }
                                },
                            )
                        }
                        _ => return unsupported("stream handle parameter"),
                    };
                    let public_type = match presence {
                        HandlePresence::Required => public_type,
                        HandlePresence::Nullable => TypeFragment::new(format!("{public_type}?")),
                    };
                    parameters.push(Parameter {
                        name: name.clone(),
                        ty: public_type,
                        default,
                    });
                    native_parameters.push(NativeParameter {
                        name: name.clone(),
                        ty: handle_carrier_type(*carrier)?,
                        modifier: "",
                        marshal_i1: false,
                        marshal_bool_array: false,
                        array_out: false,
                        byte_array: false,
                    });
                    invocation_arguments.push(Expression::new(argument));
                }
                (Some(ParamPlan::ScalarOption { primitive }), _) => {
                    let ParameterGroup::Value(index) = group else {
                        return broken_contract("scalar option parameter does not use one C value");
                    };
                    parameters.push(Parameter {
                        name: name.clone(),
                        ty: TypeFragment::new(format!("{}?", primitive_type(*primitive))),
                        default,
                    });
                    native_parameters.push(NativeParameter {
                        name: name.clone(),
                        ty: callback::c_type(c_function.parameter(*index).ty(), bridge, context)?,
                        modifier: "",
                        marshal_i1: false,
                        marshal_bool_array: false,
                        array_out: false,
                        byte_array: false,
                    });
                    invocation_arguments.push(Expression::identifier(name.clone()));
                }
                (Some(ParamPlan::DirectVec { element, shape, .. }), _) => {
                    let ParameterGroup::DirectVectorSpan(vector) = group else {
                        return broken_contract("direct-vector parameter does not use one C span");
                    };
                    match (shape, c_function.parameter(vector.span()).ty()) {
                        (native::BufferShape::Span, CBridgeType::Span)
                        | (native::BufferShape::SpanMut, CBridgeType::SpanMut) => {}
                        _ => {
                            return broken_contract(
                                "direct-vector parameter span does not match the C bridge",
                            );
                        }
                    }
                    let element_type =
                        direct_vector_element_type(element, type_namespace, context)?;
                    parameters.push(Parameter {
                        name: name.clone(),
                        ty: TypeFragment::new(format!("{element_type}[]")),
                        default,
                    });
                    let lent_memory = match element {
                        DirectVectorElementType::Record(id) => match context.record(*id) {
                            Some(RecordDecl::Direct(record)) if Record::is_blittable(record) => {
                                "PinnedArray"
                            }
                            Some(RecordDecl::Direct(_)) => "MarshalledArray",
                            _ => {
                                return broken_contract(
                                    "direct-vector record element is not a direct record",
                                );
                            }
                        },
                        _ => "PinnedArray",
                    };
                    let pinned = generated_identifier(&name, "Pinned")?;
                    setup.push(Statement::new(format!(
                        "using {lent_memory}<{element_type}> {pinned} = new {lent_memory}<{element_type}>({name});"
                    )));
                    native_parameters.push(NativeParameter {
                        name: generated_identifier(&name, "Span")?,
                        ty: TypeFragment::new("FfiSpan"),
                        modifier: "",
                        marshal_i1: false,
                        marshal_bool_array: false,
                        array_out: false,
                        byte_array: false,
                    });
                    invocation_arguments.push(Expression::new(format!("{pinned}.Span")));
                    requires_wire_runtime = true;
                }
                (None, IncomingParam::Closure(declaration)) => {
                    let ParameterGroup::Closure(closure_group) = group else {
                        return broken_contract("closure parameter does not match the C bridge");
                    };
                    let helper_name = Identifier::parse(format!(
                        "{native_name}{}Closure",
                        Name::new(parameter.name()).pascal()?
                    ))?;
                    let mut closure = closure::ClosureArgument::from_declaration(
                        name.clone(),
                        helper_name,
                        declaration,
                        closure_group,
                        bridge,
                        context,
                    )?;
                    closure.parameter.default = default;
                    parameters.push(closure.parameter);
                    native_parameters.extend(closure.native_parameters);
                    invocation_arguments.extend(closure.invocation_arguments);
                    owned_arguments.push(closure.ownership);
                    requires_wire_runtime |= closure.requires_wire_runtime;
                    requires_copy_buffer |= closure.requires_copy_buffer;
                    closure_helpers.push(closure.helper);
                }
                _ => return unsupported("function parameter crossing"),
            }
        }

        let return_groups = match async_symbols {
            Some(_) => {
                if parameter_group_index != parameter_groups.len() {
                    return broken_contract(
                        "async start parameter group count does not match the C bridge",
                    );
                }
                let groups = return_function.parameter_groups();
                let [
                    ParameterGroup::Value(future),
                    ParameterGroup::CompletionStatusOut(status),
                    rest @ ..,
                ] = groups
                else {
                    return broken_contract(
                        "async completion is missing future and status parameters",
                    );
                };
                if return_function.parameter(*future).ty() != &CBridgeType::FutureHandle
                    || return_function.parameter(*status).ty()
                        != &CBridgeType::MutPointer(Box::new(CBridgeType::Status))
                {
                    return broken_contract(
                        "async completion future or status parameter does not match the C bridge",
                    );
                }
                rest
            }
            None => &parameter_groups[parameter_group_index..],
        };
        let mut return_parameter_groups = return_groups.iter();

        let return_plan = callable.returns().plan();
        if !parameter_writebacks.is_empty()
            && (!matches!(return_plan, ReturnPlan::Void)
                || encoded_error.is_some()
                || async_symbols.is_some())
        {
            return unsupported("mutable encoded parameter call shape");
        }
        if (return_after_status.is_some() || encoded_writeback.is_some())
            && !matches!(return_plan, ReturnPlan::Void)
        {
            return unsupported("mutable value method returns");
        }
        let c_return = match (encoded_error.is_some(), return_function.returns()) {
            (true, CBridgeType::Fallible(success)) => success.as_ref(),
            (true, _) => return broken_contract("encoded error does not return an outcome"),
            (false, returns) => returns,
        };
        let return_crossing = return_plan.crossing();
        let mut encoded_return = None;
        let mut handle_return = None;
        let (public_return_type, native_return_type, return_marshal_i1, checks_status) =
            match return_crossing {
                ReturnPlan::Void => {
                    let (native_return_type, checks_status) =
                        match (async_symbols.is_some(), c_return) {
                            (_, CBridgeType::Void) => (TypeFragment::void(), false),
                            (false, CBridgeType::Status) => (TypeFragment::new("FfiStatus"), true),
                            _ => {
                                return broken_contract(
                                    "void return type does not match the C bridge",
                                );
                            }
                        };
                    let public_return_type = match (
                        return_after_status.is_some() || encoded_writeback.is_some(),
                        &call_site,
                    ) {
                        (true, CallSite::Record { owner, .. }) => {
                            direct_type_with(owner, type_namespace, context)?
                        }
                        (true, _) => return unsupported("mutable enum receiver"),
                        (false, _) => TypeFragment::void(),
                    };
                    (public_return_type, native_return_type, false, checks_status)
                }
                ReturnPlan::DirectViaReturnSlot { ty } => {
                    if return_after_status.is_some() || encoded_writeback.is_some() {
                        return unsupported("mutable value method returns");
                    }
                    if !c_direct_matches(ty, c_return, bridge)? {
                        return broken_contract("function return type does not match the C bridge");
                    }
                    let rendered = direct_type_with(ty, type_namespace, context)?;
                    (
                        rendered.clone(),
                        rendered,
                        matches!(ty, DirectValueType::Primitive(Primitive::Bool)),
                        false,
                    )
                }
                ReturnPlan::EncodedViaReturnSlot { ty, codec, shape } => {
                    if *shape != native::BufferShape::Buffer || c_return != &CBridgeType::Buffer {
                        return unsupported("encoded function return shape");
                    }
                    let reader = Identifier::parse("resultReader")?;
                    let mut codec_reader = Reader::new(reader.clone(), context);
                    if let Some(namespace) = type_namespace {
                        codec_reader = codec_reader.qualified(namespace);
                    }
                    let decode = codec
                        .render_with(&mut codec_reader)
                        .map(ReadExpression::into_expression)?;
                    let public_type = render_type_ref(ty, type_namespace, context)?;
                    encoded_return = Some(EncodedReturn {
                        buffer: Expression::new("boltffiResultBuffer"),
                        reader,
                        decode,
                    });
                    requires_wire_runtime = true;
                    (public_type, TypeFragment::new("FfiBuf"), false, false)
                }
                ReturnPlan::HandleViaReturnSlot {
                    target,
                    carrier,
                    presence,
                } => {
                    if c_return != &CBridgeType::handle_target(target, *carrier)? {
                        return broken_contract("handle return slot does not match the C bridge");
                    }
                    let public_type = handle_public_type(target, *presence, context)?;
                    handle_return = Some(HandleReturn {
                        ty: handle_target_type(target, context)?,
                        native_type: handle_carrier_type(*carrier)?,
                        nullable: matches!(presence, HandlePresence::Nullable),
                        callback: matches!(target, HandleTarget::Callback(_)),
                    });
                    requires_callback_runtime |= matches!(target, HandleTarget::Callback(_));
                    (public_type, handle_carrier_type(*carrier)?, false, false)
                }
                ReturnPlan::ScalarOptionViaReturnSlot { primitive, .. } => (
                    TypeFragment::new(format!("{}?", primitive_type(*primitive))),
                    callback::c_type(c_return, bridge, context)?,
                    false,
                    false,
                ),
                ReturnPlan::DirectVecViaReturnSlot { element } => {
                    if c_return != &CBridgeType::Buffer {
                        return broken_contract("direct-vector return does not match the C bridge");
                    }
                    let element_type =
                        direct_vector_element_type(element, type_namespace, context)?;
                    let reader = Identifier::parse("resultReader")?;
                    let decode = match element {
                        DirectVectorElementType::Primitive(primitive)
                            if primitive.primitive() == Primitive::Bool =>
                        {
                            Expression::new(format!("{reader}.ReadRawBoolArray()"))
                        }
                        DirectVectorElementType::Record(id) => match context.record(*id) {
                            Some(RecordDecl::Direct(record)) if Record::is_blittable(record) => {
                                Expression::new(format!("{reader}.ReadRawArray<{element_type}>()"))
                            }
                            Some(RecordDecl::Direct(_)) => Expression::new(format!(
                                "{reader}.ReadMarshalledArray<{element_type}>()"
                            )),
                            _ => {
                                return broken_contract(
                                    "direct-vector record element is not a direct record",
                                );
                            }
                        },
                        DirectVectorElementType::Primitive(_) => {
                            Expression::new(format!("{reader}.ReadRawArray<{element_type}>()"))
                        }
                    };
                    encoded_return = Some(EncodedReturn {
                        buffer: Expression::new("boltffiResultBuffer"),
                        reader,
                        decode,
                    });
                    requires_wire_runtime = true;
                    (
                        TypeFragment::new(format!("{element_type}[]")),
                        TypeFragment::new("FfiBuf"),
                        false,
                        false,
                    )
                }
                _ => return unsupported("non-primitive function returns"),
            };

        if return_parameter_groups.next().is_some() {
            return broken_contract("function parameter group count does not match the C bridge");
        }

        let (native_return_type, return_marshal_i1) = match encoded_error.as_mut() {
            Some(error) => {
                error.success = (c_return != &CBridgeType::Void).then(|| match c_return {
                    CBridgeType::Bool => {
                        Expression::new(format!("{}.success != 0", error.fallible))
                    }
                    _ => Expression::new(format!("{}.success", error.fallible)),
                });
                (
                    callback::c_type(return_function.returns(), bridge, context)?,
                    false,
                )
            }
            None => (native_return_type, return_marshal_i1),
        };
        let complete_return_type = native_return_type.clone();
        let complete_return_marshal_i1 = return_marshal_i1;
        if async_symbols.is_none() {
            native_parameters.append(&mut completion_native_parameters);
            invocation_arguments.append(&mut completion_invocation_arguments);
        }

        let mut invocation = Expression::call(
            Expression::member(Identifier::parse("NativeMethods")?, native_name.clone()),
            ArgumentList::new(invocation_arguments),
        );
        if !owned_arguments.is_empty() {
            let transfer = OwnedCallTemplate {
                arguments: &owned_arguments,
                invocation: &invocation,
                asynchronous: async_symbols.is_some(),
                returns_value: true,
            }
            .render()?;
            if async_symbols.is_some() {
                invocation = Expression::new(transfer);
            } else {
                setup.push(Statement::new(transfer));
                invocation = Expression::identifier(Identifier::parse("__boltffiCallResult")?);
            }
        }
        let receiver = callable.receiver().is_some();
        let extension_owner = match (&call_site, receiver) {
            (CallSite::Enumeration { owner, .. }, true) => Some(direct_type(owner, context)?),
            _ => None,
        };
        let is_static = !receiver || extension_owner.is_some();
        let names = FunctionNames::new(&parameters, async_symbols.is_some())?;
        let asynchronous = async_symbols
            .map(|symbols| {
                AsyncCall::new(
                    &native_name,
                    symbols,
                    complete_return_type,
                    complete_return_marshal_i1,
                    completion_native_parameters,
                )
            })
            .transpose()?;
        let returns_void = public_return_type == TypeFragment::void();
        let body = match &asynchronous {
            Some(asynchronous) => Some(render_async_body(
                &setup,
                &invocation,
                asynchronous,
                &completion_invocation_arguments,
                returns_void,
                &public_return_type,
                &native_return_type,
                encoded_return.as_ref(),
                encoded_writeback.as_ref(),
                encoded_error.as_ref(),
                handle_return.as_ref(),
                &names,
            )?),
            None => (!setup.is_empty()
                || encoded_return.is_some()
                || encoded_writeback.is_some()
                || encoded_error.is_some()
                || handle_return.is_some()
                || !parameter_writebacks.is_empty())
            .then(|| {
                render_callable_body(
                    &setup,
                    &invocation,
                    checks_status,
                    return_after_status.as_ref(),
                    encoded_return.as_ref(),
                    encoded_writeback.as_ref(),
                    encoded_error.as_ref(),
                    handle_return.as_ref(),
                    &parameter_writebacks,
                    &names.status,
                )
            })
            .transpose()?,
        };
        let free_buffer_entry = (encoded_return.is_some()
            || encoded_writeback.is_some()
            || encoded_error.is_some()
            || !parameter_writebacks.is_empty())
        .then(|| {
            bridge
                .support()
                .buffer_free()
                .map(|function| Literal::string(function.name()))
        })
        .transpose()?;
        let is_asynchronous = asynchronous.is_some();
        let copy_buffer_entry = requires_copy_buffer
            .then(|| {
                bridge
                    .support()
                    .buffer_from_bytes()
                    .map(|function| Literal::string(function.name()))
            })
            .transpose()?;

        Ok(Self {
            documentation: Documentation::default(),
            visibility: "public",
            name,
            native_name,
            overloads: Overload::from_parameters(&parameters)?,
            parameters,
            native_parameters,
            public_return_type,
            returns_void,
            native_return_type: match is_asynchronous {
                true => TypeFragment::new("nint"),
                false => native_return_type,
            },
            return_marshal_i1: match is_asynchronous {
                true => false,
                false => return_marshal_i1,
            },
            checks_status,
            names,
            is_static,
            extension_owner,
            return_after_status,
            body,
            requires_wire_runtime,
            requires_callback_runtime,
            free_buffer_entry,
            copy_buffer_entry,
            invocation,
            entry_point: Literal::string(c_function.name()),
            helper_id,
            asynchronous,
            closure_helpers,
            constant_property: false,
        })
    }

    pub(super) fn render(&self) -> Result<Emitted> {
        let mut emitted = Emitted::primary(self.render_source()?).with_aux(AuxChunk::Helper {
            id: self.helper_id.clone(),
            text: NativeFunctionTemplate { function: self }.render()?.into(),
        });
        if let Some(asynchronous) = &self.asynchronous {
            emitted = emitted
                .with_aux(AuxChunk::ForwardDecl(AsyncRuntimeTemplate.render()?.into()))
                .with_aux(AuxChunk::Helper {
                    id: asynchronous.helper_id.clone(),
                    text: AsyncNativeTemplate { asynchronous }.render()?.into(),
                });
        }
        for helper in &self.closure_helpers {
            emitted = emitted.with_aux(AuxChunk::Helper {
                id: helper.id.clone(),
                text: helper.source.to_string().into(),
            });
        }
        if !self.closure_helpers.is_empty() {
            emitted =
                emitted.with_aux(AuxChunk::ForwardDecl(OwnedClosureTemplate.render()?.into()));
        }
        let emitted = match self.checks_status || self.asynchronous.is_some() {
            true => emitted.with_aux(AuxChunk::ForwardDecl(StatusTemplate.render()?.into())),
            false => emitted,
        };
        let emitted = match self.requires_wire_runtime {
            true => emitted.with_aux(AuxChunk::ForwardDecl(WireTemplate.render()?.into())),
            false => emitted,
        };
        let emitted = match self.requires_callback_runtime {
            true => emitted.with_aux(AuxChunk::ForwardDecl(
                CallbackRuntimeTemplate.render()?.into(),
            )),
            false => emitted,
        };
        let emitted = match &self.free_buffer_entry {
            Some(entry_point) => emitted.with_aux(AuxChunk::Helper {
                id: HelperId::new(CanonicalName::single("csharp_free_buffer")),
                text: FreeBufferTemplate { entry_point }.render()?.into(),
            }),
            None => emitted,
        };
        Ok(match &self.copy_buffer_entry {
            Some(entry_point) => emitted.with_aux(AuxChunk::Helper {
                id: HelperId::new(CanonicalName::single("csharp_copy_buffer")),
                text: CopyBufferTemplate { entry_point }.render()?.into(),
            }),
            None => emitted,
        })
    }

    fn render_source(&self) -> Result<String> {
        FunctionTemplate { function: self }
            .render()
            .map_err(Into::into)
    }

    pub(super) fn add_support(&self, emitted: Emitted) -> Result<Emitted> {
        let (_, auxiliary, diagnostics) = self.render()?.into_parts();
        Ok(auxiliary
            .into_iter()
            .fold(emitted, Emitted::with_aux)
            .with_diagnostics(diagnostics))
    }

    fn parameter_declarations(&self) -> Vec<String> {
        Parameter::declarations(&self.parameters)
    }
}

struct EncodedReturn {
    buffer: Expression,
    reader: Identifier,
    decode: Expression,
}

struct MutableParameterWriteback {
    target: Identifier,
    buffer: Expression,
    reader: Identifier,
    decode: Expression,
}

fn render_parameter_writeback(writeback: &MutableParameterWriteback) -> String {
    format!(
        "try\n{{\n    WireReader {} = new WireReader({});\n    var boltffiUpdated = {};\n    if (boltffiUpdated.Length != {}.Length)\n        throw new global::System.InvalidOperationException(\"mutable parameter changed length\");\n    global::System.Array.Copy(boltffiUpdated, {}, {}.Length);\n}}\nfinally\n{{\n    NativeMethods.FreeBuf({});\n}}",
        writeback.reader,
        writeback.buffer,
        writeback.decode,
        writeback.target,
        writeback.target,
        writeback.target,
        writeback.buffer,
    )
}

struct EncodedError {
    fallible: Identifier,
    reader: Identifier,
    throw: Expression,
    success: Option<Expression>,
}

struct HandleReturn {
    ty: TypeFragment,
    native_type: TypeFragment,
    nullable: bool,
    callback: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct AsyncCall {
    poll_name: Identifier,
    poll_entry: Literal,
    complete_name: Identifier,
    complete_entry: Literal,
    complete_return_type: TypeFragment,
    complete_return_marshal_i1: bool,
    complete_parameters: Vec<NativeParameter>,
    cancel_name: Identifier,
    cancel_entry: Literal,
    free_name: Identifier,
    free_entry: Literal,
    helper_id: HelperId,
}

#[derive(Clone, Copy)]
struct AsyncSymbols<'symbol> {
    poll: &'symbol NativeSymbol,
    complete: &'symbol NativeSymbol,
    cancel: &'symbol NativeSymbol,
    free: &'symbol NativeSymbol,
}

impl AsyncCall {
    fn new(
        native_name: &Identifier,
        symbols: AsyncSymbols<'_>,
        complete_return_type: TypeFragment,
        complete_return_marshal_i1: bool,
        complete_parameters: Vec<NativeParameter>,
    ) -> Result<Self> {
        Ok(Self {
            poll_name: Identifier::parse(format!("{native_name}Poll"))?,
            poll_entry: Literal::string(symbols.poll.name().as_str()),
            complete_name: Identifier::parse(format!("{native_name}Complete"))?,
            complete_entry: Literal::string(symbols.complete.name().as_str()),
            complete_return_type,
            complete_return_marshal_i1,
            complete_parameters,
            cancel_name: Identifier::parse(format!("{native_name}Cancel"))?,
            cancel_entry: Literal::string(symbols.cancel.name().as_str()),
            free_name: Identifier::parse(format!("{native_name}Free"))?,
            free_entry: Literal::string(symbols.free.name().as_str()),
            helper_id: HelperId::new(CanonicalName::single(symbols.poll.name().as_str())),
        })
    }
}

fn encoded_bytes(
    name: &Identifier,
    codec: &WritePlan,
    context: &RenderContext<Native>,
    setup: &mut Vec<Statement>,
) -> Result<Identifier> {
    encoded_bytes_of(
        name,
        codec,
        Expression::identifier(name.clone()),
        context,
        setup,
    )
}

fn encoded_bytes_of(
    name: &Identifier,
    codec: &WritePlan,
    value: Expression,
    context: &RenderContext<Native>,
    setup: &mut Vec<Statement>,
) -> Result<Identifier> {
    let writer = generated_identifier(name, "Writer")?;
    let bytes = generated_identifier(name, "Bytes")?;
    let writes = codec
        .render_with(&mut Writer::new(writer.clone(), value, context))
        .into_iter()
        .collect::<Result<Vec<_>>>()?;
    setup.push(Statement::new(format!(
        "WireWriter {writer} = new WireWriter();"
    )));
    setup.push(scoped_statements(&writes));
    setup.push(Statement::new(format!(
        "byte[] {bytes} = {writer}.ToArray();"
    )));
    Ok(bytes)
}

fn caught_error(
    ty: &TypeRef,
    codec: &WritePlan,
    context: &RenderContext<Native>,
    fail: impl FnOnce(String) -> String,
) -> Result<(TypeFragment, Identifier, Vec<String>)> {
    let error = Identifier::parse("boltffiError")?;
    let writer = Identifier::parse("boltffiErrorWriter")?;
    let (exception, value) = match ty {
        TypeRef::String => (
            TypeFragment::new("global::System.Exception"),
            Expression::new(format!("{error}.Message")),
        ),
        TypeRef::Record(_) | TypeRef::Enum(_) => (
            TypeFragment::new(format!("{}Exception", type_name::type_ref(ty, context)?)),
            Expression::new(format!("{error}.Error")),
        ),
        _ => return unsupported("foreign error type"),
    };
    let writes = codec
        .render_with(&mut Writer::new(writer.clone(), value, context))
        .into_iter()
        .collect::<Result<Vec<_>>>()?;
    let body = std::iter::once(format!("WireWriter {writer} = new WireWriter();"))
        .chain(writes.iter().map(ToString::to_string))
        .chain(std::iter::once(fail(format!(
            "FfiBuf.FromBytes({writer}.ToArray())"
        ))))
        .collect();
    Ok((exception, error, body))
}

fn lent_writeback(
    name: &Identifier,
    bytes: impl fmt::Display,
    reader: &Identifier,
    read: &ReadPlan,
    type_namespace: Option<&Namespace>,
    context: &RenderContext<Native>,
    setup: &mut Vec<Statement>,
) -> Result<(Identifier, Expression)> {
    let pinned = generated_identifier(name, "Pinned")?;
    let writeback = generated_identifier(name, "Writeback")?;
    setup.extend([
        Statement::new(format!(
            "using PinnedArray<byte> {pinned} = new PinnedArray<byte>({bytes});"
        )),
        Statement::new(format!(
            "FfiWriteback {writeback} = new FfiWriteback {{ input = {pinned}.Span }};"
        )),
    ]);
    let mut codec_reader = Reader::new(reader.clone(), context);
    if let Some(namespace) = type_namespace {
        codec_reader = codec_reader.qualified(namespace);
    }
    let decode = read
        .render_with(&mut codec_reader)
        .map(ReadExpression::into_expression)?;
    Ok((writeback, decode))
}

fn generated_identifier(source: &Identifier, suffix: &str) -> Result<Identifier> {
    Identifier::escape(format!(
        "{}{}",
        source.as_str().trim_start_matches('@'),
        suffix
    ))
}

fn lower_error(
    channel: ErrorChannel<'_, Native, OutOfRust>,
    type_namespace: Option<&Namespace>,
    c_function: &CFunction,
    context: &RenderContext<Native>,
) -> Result<Option<EncodedError>> {
    let ErrorChannel::Encoded { ty, codec, shape } = channel else {
        return match channel {
            ErrorChannel::None if !matches!(c_function.returns(), CBridgeType::Fallible(_)) => {
                Ok(None)
            }
            ErrorChannel::None => {
                broken_contract("infallible function unexpectedly returns a C outcome")
            }
            _ => unsupported("unknown error channel"),
        };
    };
    if shape != native::BufferShape::Buffer
        || !matches!(c_function.returns(), CBridgeType::Fallible(_))
    {
        return unsupported("encoded error channel shape");
    }

    let fallible = Identifier::parse("boltffiFallible")?;
    let reader = Identifier::parse("boltffiErrorReader")?;
    let mut codec_reader = Reader::new(reader.clone(), context);
    if let Some(namespace) = type_namespace {
        codec_reader = codec_reader.qualified(namespace);
    }
    let decode = codec
        .render_with(&mut codec_reader)
        .map(ReadExpression::into_expression)?;
    let throw = match ty {
        TypeRef::String => Expression::new(format!("new BoltException({decode})")),
        TypeRef::Record(_) | TypeRef::Enum(_) => {
            let ty = render_type_ref(ty, type_namespace, context)?;
            Expression::new(format!("new {ty}Exception({decode})"))
        }
        _ => return unsupported("encoded error type"),
    };
    Ok(Some(EncodedError {
        fallible,
        reader,
        throw,
        success: None,
    }))
}

#[allow(clippy::too_many_arguments)]
fn render_callable_body(
    setup: &[Statement],
    invocation: &Expression,
    checks_status: bool,
    return_after_status: Option<&Expression>,
    encoded_return: Option<&EncodedReturn>,
    encoded_writeback: Option<&EncodedReturn>,
    encoded_error: Option<&EncodedError>,
    handle_return: Option<&HandleReturn>,
    parameter_writebacks: &[MutableParameterWriteback],
    status: &Identifier,
) -> Result<Statement> {
    let mut lines = setup.iter().map(ToString::to_string).collect::<Vec<_>>();
    let invocation = match encoded_error {
        Some(error) => {
            lines.push(format!("var {} = {invocation};", error.fallible));
            lines.push(render_outcome_check(error));
            match &error.success {
                Some(success) => success.clone(),
                None => return Ok(Statement::new(indent(&lines.join("\n"), 12))),
            }
        }
        None => invocation.clone(),
    };
    if let Some(handle) = handle_return {
        let local = Identifier::parse("boltffiHandle")?;
        lines.push(format!(
            "{} {local} = {invocation};\nreturn {};",
            handle.native_type,
            handle_value_expression(handle.ty.clone(), &local, handle.nullable, handle.callback,),
        ));
        return Ok(Statement::new(indent(&lines.join("\n"), 12)));
    }

    match encoded_return {
        Some(encoded) => lines.push(format!(
            "FfiBuf {} = {invocation};\n{}",
            encoded.buffer,
            render_buffer_return(encoded),
        )),
        None if checks_status => {
            lines.push(format!(
                "FfiStatus {status} = {invocation};\nif ({status}.code != 0)\n{{\n    throw new global::System.InvalidOperationException($\"BoltFFI call failed with status code {{{status}.code}}\");\n}}"
            ));
            match (encoded_writeback, return_after_status) {
                (Some(encoded), _) => lines.push(render_buffer_return(encoded)),
                (None, Some(value)) => lines.push(format!("return {value};")),
                (None, None) => {}
            }
            lines.extend(parameter_writebacks.iter().map(render_parameter_writeback));
        }
        None => lines.push(format!("return {invocation};")),
    }
    Ok(Statement::new(indent(&lines.join("\n"), 12)))
}

#[allow(clippy::too_many_arguments)]
fn render_async_body(
    setup: &[Statement],
    start: &Expression,
    asynchronous: &AsyncCall,
    completion_arguments: &[Expression],
    returns_void: bool,
    public_return_type: &TypeFragment,
    _: &TypeFragment,
    encoded_return: Option<&EncodedReturn>,
    encoded_writeback: Option<&EncodedReturn>,
    encoded_error: Option<&EncodedError>,
    handle_return: Option<&HandleReturn>,
    names: &FunctionNames,
) -> Result<Statement> {
    if encoded_writeback.is_some() {
        return unsupported("mutable encoded value in async function");
    }
    let future = &names.future;
    let status = &names.status;
    let cancellation_token = &names.cancellation_token;
    let complete = Expression::call(
        Expression::member(
            Identifier::parse("NativeMethods")?,
            asynchronous.complete_name.clone(),
        ),
        ArgumentList::new(
            [
                Expression::identifier(future.clone()),
                Expression::new(format!("out FfiStatus {status}")),
            ]
            .into_iter()
            .chain(completion_arguments.iter().cloned()),
        ),
    );
    let mut completion = Vec::new();
    match encoded_error {
        Some(error) => {
            completion.push(format!("var {} = {complete};", error.fallible));
            completion.push(format!(
                "BoltFFIAsync.ThrowIfStatus({status}, {cancellation_token});"
            ));
            completion.push(render_outcome_check(error));
            match (&error.success, encoded_return, handle_return) {
                (Some(success), Some(encoded), _) => {
                    completion.push(format!("FfiBuf {} = {success};", encoded.buffer));
                    completion.push(render_buffer_return(encoded));
                }
                (Some(success), None, Some(handle)) => {
                    let local = &names.handle;
                    completion.push(format!("{} {local} = {success};", handle.native_type));
                    completion.push(format!(
                        "return {};",
                        handle_value_expression(
                            handle.ty.clone(),
                            local,
                            handle.nullable,
                            handle.callback,
                        )
                    ));
                }
                (Some(success), None, None) => completion.push(format!("return {success};")),
                (None, _, _) => {}
            }
        }
        None if encoded_return.is_some() => {
            let encoded = encoded_return.unwrap();
            completion.push(format!("FfiBuf {} = {complete};", encoded.buffer));
            completion.push(format!(
                "BoltFFIAsync.ThrowIfStatus({status}, {cancellation_token});"
            ));
            completion.push(render_buffer_return(encoded));
        }
        None if handle_return.is_some() => {
            let handle = handle_return.unwrap();
            let local = &names.handle;
            completion.push(format!("{} {local} = {complete};", handle.native_type));
            completion.push(format!(
                "BoltFFIAsync.ThrowIfStatus({status}, {cancellation_token});"
            ));
            completion.push(format!(
                "return {};",
                handle_value_expression(handle.ty.clone(), local, handle.nullable, handle.callback,)
            ));
        }
        None if returns_void => {
            completion.push(format!("{complete};"));
            completion.push(format!(
                "BoltFFIAsync.ThrowIfStatus({status}, {cancellation_token});"
            ));
        }
        None => {
            completion.push(format!(
                "{} {} = {complete};",
                asynchronous.complete_return_type, names.result
            ));
            completion.push(format!(
                "BoltFFIAsync.ThrowIfStatus({status}, {cancellation_token});"
            ));
            completion.push(format!("return {};", names.result));
        }
    }

    let call = match returns_void {
        true => "CallAsyncVoid".to_owned(),
        false => format!("CallAsync<{public_return_type}>"),
    };
    let mut lines = setup.iter().map(ToString::to_string).collect::<Vec<_>>();
    lines.push(format!(
        "return BoltFFIAsync.{call}(\n    () => {start},\n    NativeMethods.{},\n    {future} =>\n    {{\n{}\n    }},\n    NativeMethods.{},\n    NativeMethods.{},\n    {cancellation_token});",
        asynchronous.poll_name,
        indent(&completion.join("\n"), 8),
        asynchronous.cancel_name,
        asynchronous.free_name,
    ));
    Ok(Statement::new(indent(&lines.join("\n"), 12)))
}

fn render_outcome_check(error: &EncodedError) -> String {
    outcome_check(&error.fallible, &error.reader, &error.throw, "call")
}

fn outcome_check(
    fallible: impl fmt::Display,
    reader: impl fmt::Display,
    throw: impl fmt::Display,
    arguments: &str,
) -> String {
    format!(
        "if ({fallible}.outcome != 0)\n{{\n    try\n    {{\n        if ({fallible}.outcome != 1)\n        {{\n            throw new global::System.InvalidOperationException(\"BoltFFI rejected the {arguments} arguments\");\n        }}\n        WireReader {reader} = new WireReader({fallible}.error);\n        throw {throw};\n    }}\n    finally\n    {{\n        NativeMethods.FreeBuf({fallible}.error);\n    }}\n}}"
    )
}

fn render_buffer_return(encoded: &EncodedReturn) -> String {
    format!(
        "try\n{{\n    WireReader {} = new WireReader({});\n    return {};\n}}\nfinally\n{{\n    NativeMethods.FreeBuf({});\n}}",
        encoded.reader, encoded.buffer, encoded.decode, encoded.buffer,
    )
}

fn indent(source: &str, spaces: usize) -> String {
    let prefix = " ".repeat(spaces);
    source
        .lines()
        .map(|line| format!("{prefix}{line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn scoped_statements(statements: &[Statement]) -> Statement {
    Statement::new(format!(
        "{{\n{}\n}}",
        indent(
            &statements
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n"),
            4,
        )
    ))
}

struct LoweredReceiver {
    native_parameters: Vec<NativeParameter>,
    arguments: Vec<Expression>,
    return_after_status: Option<Expression>,
    encoded_writeback: Option<EncodedReturn>,
    setup: Vec<Statement>,
    requires_wire_runtime: bool,
}

#[allow(clippy::too_many_arguments)]
fn lower_receiver(
    owner: &DirectValueType,
    owner_name: &Identifier,
    receive: Receive,
    extension: bool,
    group: &ParameterGroup,
    c_function: &CFunction,
    bridge: &CBridgeContract,
) -> Result<LoweredReceiver> {
    let receiver_expression = Expression::new(match extension {
        true => "self",
        false => "this",
    });
    match (owner, receive, group) {
        (DirectValueType::Record(_), Receive::ByMutRef, ParameterGroup::Value(index)) => {
            let receiver_matches = match c_function.parameter(*index).ty() {
                CBridgeType::MutPointer(inner) => c_direct_matches(owner, inner, bridge)?,
                _ => false,
            };
            if !receiver_matches {
                return broken_contract("mutable record receiver does not match the C bridge");
            }
            let ty = TypeFragment::new(owner_name.to_string());
            let receiver = Identifier::parse("boltffiReceiver")?;
            Ok(LoweredReceiver {
                native_parameters: vec![NativeParameter {
                    name: Identifier::parse("receiver")?,
                    ty: ty.clone(),
                    modifier: "ref ",
                    marshal_i1: false,
                    marshal_bool_array: false,
                    array_out: false,
                    byte_array: false,
                }],
                arguments: vec![Expression::new(format!("ref {receiver}"))],
                return_after_status: Some(Expression::identifier(receiver.clone())),
                encoded_writeback: None,
                setup: vec![Statement::new(format!(
                    "{ty} {receiver} = {receiver_expression};"
                ))],
                requires_wire_runtime: false,
            })
        }
        (_, Receive::ByValue | Receive::ByRef, ParameterGroup::Value(index)) => {
            if !c_direct_matches(owner, c_function.parameter(*index).ty(), bridge)? {
                return broken_contract("value receiver does not match the C bridge");
            }
            Ok(LoweredReceiver {
                native_parameters: vec![NativeParameter {
                    name: Identifier::parse("receiver")?,
                    ty: TypeFragment::new(owner_name.to_string()),
                    modifier: "",
                    marshal_i1: false,
                    marshal_bool_array: false,
                    array_out: false,
                    byte_array: false,
                }],
                arguments: vec![receiver_expression],
                return_after_status: None,
                encoded_writeback: None,
                setup: Vec::new(),
                requires_wire_runtime: false,
            })
        }
        (DirectValueType::Enum(_), Receive::ByMutRef, _) => unsupported("mutable enum receiver"),
        _ => broken_contract("method receiver does not match the C bridge"),
    }
}

fn lower_class_receiver(
    carrier: native::HandleCarrier,
    _: &Identifier,
    _: Receive,
    group: &ParameterGroup,
    c_function: &CFunction,
) -> Result<LoweredReceiver> {
    let ParameterGroup::Value(index) = group else {
        return broken_contract("class receiver does not use one C value slot");
    };
    if c_function.parameter(*index).ty() != &CBridgeType::handle_carrier(carrier)? {
        return broken_contract("class receiver does not match the C bridge");
    }
    Ok(LoweredReceiver {
        native_parameters: vec![NativeParameter {
            name: Identifier::parse("receiver")?,
            ty: handle_carrier_type(carrier)?,
            modifier: "",
            marshal_i1: false,
            marshal_bool_array: false,
            array_out: false,
            byte_array: false,
        }],
        arguments: vec![Expression::new("this.Handle")],
        return_after_status: None,
        encoded_writeback: None,
        setup: vec![Statement::new("ThrowIfDisposed();")],
        requires_wire_runtime: false,
    })
}

#[allow(clippy::too_many_arguments)]
fn lower_encoded_receiver(
    receive: Receive,
    group: &ParameterGroup,
    plan: EncodedReceiverPlan<'_>,
    type_namespace: Option<&Namespace>,
    c_function: &CFunction,
    context: &RenderContext<Native>,
) -> Result<LoweredReceiver> {
    if let (Receive::ByValue | Receive::ByRef, ParameterGroup::Value(index)) = (receive, group) {
        if c_function.parameter(*index).ty() != &CBridgeType::Span {
            return broken_contract("encoded receiver span does not match the C bridge");
        }
        let receiver = Identifier::parse("boltffiReceiver")?;
        let mut setup = Vec::new();
        let bytes = encoded_bytes_of(
            &receiver,
            plan.write,
            Expression::new("this"),
            context,
            &mut setup,
        )?;
        let pinned = generated_identifier(&receiver, "Pinned")?;
        setup.push(Statement::new(format!(
            "using PinnedArray<byte> {pinned} = new PinnedArray<byte>({bytes});"
        )));
        return Ok(LoweredReceiver {
            native_parameters: vec![NativeParameter {
                name: generated_identifier(&receiver, "Span")?,
                ty: TypeFragment::new("FfiSpan"),
                modifier: "",
                marshal_i1: false,
                marshal_bool_array: false,
                array_out: false,
                byte_array: false,
            }],
            arguments: vec![Expression::new(format!("{pinned}.Span"))],
            return_after_status: None,
            encoded_writeback: None,
            setup,
            requires_wire_runtime: true,
        });
    }
    let ParameterGroup::Value(index) = group else {
        return broken_contract("encoded receiver does not use one C slot");
    };
    if receive != Receive::ByMutRef
        || c_function.parameter(*index).ty()
            != &CBridgeType::MutPointer(Box::new(CBridgeType::Writeback))
    {
        return broken_contract("encoded receiver writeback does not match the C bridge");
    }
    let receiver = Identifier::parse("boltffiReceiver")?;
    let mut setup = Vec::new();
    let bytes = encoded_bytes_of(
        &receiver,
        plan.write,
        Expression::new("this"),
        context,
        &mut setup,
    )?;
    let reader = Identifier::parse("boltffiReceiverReader")?;
    let (writeback, decode) = lent_writeback(
        &receiver,
        &bytes,
        &reader,
        plan.read,
        type_namespace,
        context,
        &mut setup,
    )?;
    Ok(LoweredReceiver {
        native_parameters: vec![NativeParameter {
            name: writeback.clone(),
            ty: TypeFragment::new("FfiWriteback"),
            modifier: "ref ",
            marshal_i1: false,
            marshal_bool_array: false,
            array_out: false,
            byte_array: false,
        }],
        arguments: vec![Expression::new(format!("ref {writeback}"))],
        return_after_status: None,
        encoded_writeback: Some(EncodedReturn {
            buffer: Expression::new(format!("{writeback}.output")),
            reader,
            decode,
        }),
        setup,
        requires_wire_runtime: true,
    })
}

pub(super) struct Module<'module> {
    namespace: &'module Namespace,
    class_name: Identifier,
    library: Literal,
    copy_buffer_entry: Literal,
    bridge: &'module CBridgeContract,
}

impl<'module> Module<'module> {
    pub(super) fn new(
        namespace: &'module Namespace,
        class_name: Identifier,
        library: Literal,
        copy_buffer_entry: Literal,
        bridge: &'module CBridgeContract,
    ) -> Self {
        Self {
            namespace,
            class_name,
            library,
            copy_buffer_entry,
            bridge,
        }
    }

    pub(super) fn render<'decl>(
        self,
        declarations: Vec<RenderedDeclaration<'decl, Native>>,
    ) -> Result<GeneratedOutput> {
        if self.class_name.as_str() == "NativeMethods" {
            return Err(Error::CSharpModuleClassCollision {
                name: self.class_name.to_string(),
                declaration: "the generated native method container".to_owned(),
            });
        }
        let mut functions = Vec::new();
        let mut native_functions = BTreeMap::<HelperId, Statement>::new();
        let mut support = BTreeMap::<String, Statement>::new();
        let mut diagnostics = Vec::<Diagnostic>::new();
        let mut files = Vec::<GeneratedFile>::new();

        for declaration in declarations {
            let declaration_ref = declaration.declaration();
            let (_, emitted) = declaration.into_parts();
            let (primary, aux, emitted_diagnostics) = emitted.into_parts();
            diagnostics.extend(emitted_diagnostics);
            let standalone = matches!(
                declaration_ref,
                DeclarationRef::Record(_)
                    | DeclarationRef::Enum(_)
                    | DeclarationRef::Class(_)
                    | DeclarationRef::Callback(_)
            );
            if standalone {
                let name = match declaration_ref {
                    DeclarationRef::Record(record) => record.name(),
                    DeclarationRef::Enum(enumeration) => enumeration.name(),
                    DeclarationRef::Class(class) => class.name(),
                    DeclarationRef::Callback(callback) => callback.name(),
                    _ => unreachable!(),
                };
                let type_name = Name::new(name).pascal()?;
                if type_name.as_str().to_lowercase() == self.class_name.as_str().to_lowercase() {
                    return Err(Error::CSharpModuleClassCollision {
                        name: self.class_name.to_string(),
                        declaration: format!(
                            "output file `{type_name}.cs` for exported type `{}`",
                            name.as_path_string()
                        ),
                    });
                }
                files.push(GeneratedFile::new(
                    FilePath::new(format!("{type_name}.cs"))?,
                    primary.into_string(),
                ));
            } else if !primary.is_empty() {
                functions.push(Statement::new(primary.into_string()));
            }
            for chunk in aux {
                match chunk {
                    AuxChunk::Helper { id, text } => {
                        native_functions
                            .entry(id)
                            .or_insert_with(|| Statement::new(text.into_string()));
                    }
                    AuxChunk::ForwardDecl(forward) => {
                        let forward = forward.into_string();
                        support
                            .entry(forward.clone())
                            .or_insert_with(|| Statement::new(forward));
                    }
                    AuxChunk::Import(_) => {
                        return Err(Error::UnexpectedBindingShape {
                            layer: "csharp module",
                            shape: "import auxiliary declaration",
                        });
                    }
                }
            }
        }

        let carriers = [
            self.bridge
                .options()
                .next()
                .map(|_| OptionRuntimeTemplate.render()),
            self.bridge
                .fallibles()
                .next()
                .map(|_| FallibleRuntimeTemplate.render()),
        ];
        carriers
            .into_iter()
            .flatten()
            .try_for_each(|runtime| -> Result<()> {
                let runtime = runtime?;
                support
                    .entry(runtime.clone())
                    .or_insert_with(|| Statement::new(runtime));
                Ok(())
            })?;
        let wire_runtime = WireTemplate.render()?;
        if support.contains_key(&wire_runtime) {
            native_functions
                .entry(HelperId::new(CanonicalName::single("csharp_copy_buffer")))
                .or_insert(Statement::new(
                    CopyBufferTemplate {
                        entry_point: &self.copy_buffer_entry,
                    }
                    .render()?,
                ));
        }

        let native_functions = native_functions.into_values().collect::<Vec<_>>();
        for (source, names) in [
            (StatusTemplate.render()?, &["FfiStatus"][..]),
            (
                WireTemplate.render()?,
                &["FfiBuf", "WireReader", "WireWriter", "BoltException"][..],
            ),
            (AsyncRuntimeTemplate.render()?, &["BoltFFIAsync"][..]),
            (
                CallbackRuntimeTemplate.render()?,
                &["BoltFFICallbackHandle"][..],
            ),
            (
                OwnedClosureTemplate.render()?,
                &["FfiClosure", "BoltFFIOwnedClosure"][..],
            ),
        ] {
            if support.contains_key(&source)
                && names.contains(&self.class_name.as_str().trim_start_matches('@'))
            {
                return Err(Error::CSharpModuleClassCollision {
                    name: self.class_name.to_string(),
                    declaration: "a generated runtime type".to_owned(),
                });
            }
        }
        let support = support.into_values().collect::<Vec<_>>();
        let source = ModuleTemplate {
            namespace: self.namespace,
            class_name: &self.class_name,
            library: &self.library,
            support: &support,
            functions: &functions,
            native_functions: &native_functions,
        }
        .render()?;
        let path = FilePath::new(format!("{}.cs", self.class_name.as_str()))?;
        files.push(GeneratedFile::new(path, source));
        Ok(GeneratedOutput::new(files, diagnostics))
    }
}

fn bridge_function<'bridge>(
    symbol: &NativeSymbol,
    bridge: &'bridge CBridgeContract,
) -> Result<&'bridge CFunction> {
    let symbol = symbol.name().as_str();
    bridge
        .functions()
        .iter()
        .find(|function| function.name() == symbol)
        .ok_or(Error::BrokenBridgeContract {
            bridge: "c",
            invariant: "function symbol is missing from the C bridge",
        })
}

fn direct_parameter_modifier(
    ty: &DirectValueType,
    receive: Receive,
    c_ty: &CBridgeType,
    bridge: &CBridgeContract,
) -> Result<&'static str> {
    match (ty, receive, c_ty) {
        (DirectValueType::Record(_), Receive::ByRef, CBridgeType::ConstPointer(inner))
            if c_direct_matches(ty, inner, bridge)? =>
        {
            Ok("in ")
        }
        (_, Receive::ByMutRef, _) => unsupported("mutable direct function parameters"),
        (_, Receive::ByValue | Receive::ByRef, _) if c_direct_matches(ty, c_ty, bridge)? => Ok(""),
        _ => broken_contract("function parameter type does not match the C bridge"),
    }
}

pub(in crate::target::csharp) fn primitive_type(primitive: Primitive) -> TypeFragment {
    TypeFragment::new(match primitive {
        Primitive::Bool => "bool",
        Primitive::I8 => "sbyte",
        Primitive::U8 => "byte",
        Primitive::I16 => "short",
        Primitive::U16 => "ushort",
        Primitive::I32 => "int",
        Primitive::U32 => "uint",
        Primitive::I64 => "long",
        Primitive::U64 => "ulong",
        Primitive::ISize => "nint",
        Primitive::USize => "nuint",
        Primitive::F32 => "float",
        Primitive::F64 => "double",
    })
}

fn handle_carrier_type(carrier: native::HandleCarrier) -> Result<TypeFragment> {
    match carrier {
        native::HandleCarrier::U64 => Ok(TypeFragment::new("ulong")),
        native::HandleCarrier::USize => Ok(TypeFragment::new("nuint")),
        native::HandleCarrier::CallbackHandle => Ok(TypeFragment::new("BoltFFICallbackHandle")),
    }
}

fn handle_target_type(
    target: &HandleTarget,
    context: &RenderContext<Native>,
) -> Result<TypeFragment> {
    match target {
        HandleTarget::Class(class) => type_name::class(*class, context),
        HandleTarget::Callback(callback) => type_name::callback(*callback, context),
        _ => unsupported("stream handle target"),
    }
}

fn handle_public_type(
    target: &HandleTarget,
    presence: HandlePresence,
    context: &RenderContext<Native>,
) -> Result<TypeFragment> {
    let ty = handle_target_type(target, context)?;
    match presence {
        HandlePresence::Required => Ok(ty),
        HandlePresence::Nullable => Ok(TypeFragment::new(format!("{ty}?"))),
    }
}

fn handle_value_expression(
    ty: TypeFragment,
    handle: &Identifier,
    nullable: bool,
    callback: bool,
) -> Expression {
    match (callback, nullable) {
        (true, true) => Expression::new(format!(
            "{handle}.IsNull ? null : {ty}Bridge.Wrap({handle})"
        )),
        (true, false) => Expression::new(format!("{ty}Bridge.Wrap({handle})")),
        (false, true) => Expression::new(format!("{handle} == 0 ? null : new {ty}({handle})")),
        (false, false) => Expression::new(format!(
            "{handle} == 0 ? throw new global::System.InvalidOperationException(\"BoltFFI returned a null {ty} handle\") : new {ty}({handle})"
        )),
    }
}

fn direct_type(ty: &DirectValueType, context: &RenderContext<Native>) -> Result<TypeFragment> {
    match ty {
        DirectValueType::Primitive(primitive) => Ok(primitive_type(*primitive)),
        DirectValueType::Record(id) => context
            .record(*id)
            .map(|record| Name::new(record.name()).pascal())
            .transpose()?
            .map(|name| TypeFragment::new(name.to_string()))
            .ok_or(Error::UnexpectedBindingShape {
                layer: "csharp function",
                shape: "missing direct record declaration",
            }),
        DirectValueType::Enum(id) => context
            .enumeration(*id)
            .map(|enumeration| Name::new(enumeration.name()).pascal())
            .transpose()?
            .map(|name| TypeFragment::new(name.to_string()))
            .ok_or(Error::UnexpectedBindingShape {
                layer: "csharp function",
                shape: "missing C-style enum declaration",
            }),
    }
}

fn direct_type_with(
    ty: &DirectValueType,
    namespace: Option<&Namespace>,
    context: &RenderContext<Native>,
) -> Result<TypeFragment> {
    let rendered = direct_type(ty, context)?;
    Ok(match (ty, namespace) {
        (DirectValueType::Record(_) | DirectValueType::Enum(_), Some(namespace)) => {
            TypeFragment::new(format!("global::{namespace}.{rendered}"))
        }
        _ => rendered,
    })
}

/// The statement that reads, as raw bytes, the `element_type` elements a
/// span named `span` lends, whose length counts elements.
fn lent_elements_reader(
    reader: &Identifier,
    span: &Identifier,
    element_type: &impl fmt::Display,
) -> String {
    format!(
        "WireReader {reader} = new WireReader({span}.ptr, checked({span}.len * (nuint)global::System.Runtime.CompilerServices.Unsafe.SizeOf<{element_type}>()));"
    )
}

fn direct_vector_element_type(
    element: &DirectVectorElementType,
    namespace: Option<&Namespace>,
    context: &RenderContext<Native>,
) -> Result<TypeFragment> {
    match element {
        DirectVectorElementType::Primitive(primitive) => Ok(primitive_type(primitive.primitive())),
        DirectVectorElementType::Record(record) => {
            direct_type_with(&DirectValueType::Record(*record), namespace, context)
        }
    }
}

fn render_type_ref(
    ty: &boltffi_binding::TypeRef,
    namespace: Option<&Namespace>,
    context: &RenderContext<Native>,
) -> Result<TypeFragment> {
    match namespace {
        Some(namespace) => type_name::type_ref_qualified(ty, namespace, context),
        None => type_name::type_ref(ty, context),
    }
}

fn c_direct_matches(
    ty: &DirectValueType,
    c_ty: &CBridgeType,
    bridge: &CBridgeContract,
) -> Result<bool> {
    Ok(match (ty, c_ty) {
        (DirectValueType::Primitive(primitive), c_ty) => {
            c_ty == &CBridgeType::primitive(*primitive)?
        }
        (DirectValueType::Record(id), CBridgeType::DirectRecord(name)) => bridge
            .source_direct_record(*id)
            .is_some_and(|record| record.name() == name.as_str()),
        (DirectValueType::Enum(id), CBridgeType::CStyleEnum { name, .. }) => bridge
            .source_c_style_enum(*id)
            .is_some_and(|enumeration| enumeration.name() == name.as_str()),
        _ => false,
    })
}

fn unsupported<T>(shape: &'static str) -> Result<T> {
    Err(Error::UnsupportedTarget {
        target: TARGET,
        shape,
    })
}

fn broken_contract<T>(invariant: &'static str) -> Result<T> {
    Err(Error::BrokenBridgeContract {
        bridge: "c",
        invariant,
    })
}
