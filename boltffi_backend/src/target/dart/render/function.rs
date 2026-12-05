use askama::Template;
use boltffi_binding::{
    DefaultValue, DirectValueType, DirectVectorElementType, ErrorDecl, ExecutionDecl,
    ExportedCallable, HandlePresence, HandleTarget, IncomingParam, Native, NativeSymbol, ParamPlan,
    ReadPlan, Receive, RecordDecl, RecordId, ReturnPlan, TypeRef, native as binding_native,
};

use crate::{
    bridge::c::{CBridgeContract, Function as CFunction, ParameterGroup, Type as CBridgeType},
    core::{AuxChunk, Emitted, Error, HelperId, RenderContext, Result},
};

use super::super::{
    codec::{Reader, Sizer, ValueScope, Writer},
    default_value::DefaultExpression,
    name_style::Name,
    native::{self as dart_native, NativeCallableSource, NativeParameterSource},
    syntax::{Expression, Identifier, Literal, Parameter, TypeFragment},
    type_name,
};
use super::{
    Documentation,
    class::{OwnedCallTemplate, OwnedClassArgument},
    closure::ClosureArgument,
    direct_vector::PrimitiveVector,
    indent,
    returned_closure::ReturnedClosure,
};

#[derive(Template)]
#[template(path = "target/dart/function.dart", escape = "none")]
struct FunctionTemplate<'a> {
    function: &'a Function,
}

#[derive(Template)]
#[template(path = "target/dart/encoded_record_writeback.dart", escape = "none")]
struct EncodedRecordWritebackTemplate {
    name: Identifier,
    fields: Vec<Identifier>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Placement {
    TopLevel,
    Static,
    Getter { associated: bool },
    Instance(Receiver),
    Initializer { owner: Identifier, primary: bool },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Receiver {
    Class,
    DirectValue(DirectValueType),
    EncodedRecord(RecordId),
    EncodedEnum,
}

pub struct Function {
    documentation: Documentation,
    name: Identifier,
    parameters: Vec<Parameter>,
    positional_count: usize,
    return_type: TypeFragment,
    placement: FunctionPlacement,
    body: String,
    helpers: Vec<(HelperId, String)>,
    cancellation_token: Option<Identifier>,
}

enum FunctionPlacement {
    TopLevel,
    Static,
    Getter {
        associated: bool,
    },
    Instance,
    Factory {
        owner: Identifier,
        constructor: Option<Identifier>,
    },
}

pub struct DartParameter {
    signature: Parameter,
    default_initialization: Option<Expression>,
    argument: DartArgument,
}

struct DartArgument {
    owned_class: Option<OwnedClassArgument>,
    setup: Vec<String>,
    native_arguments: Vec<String>,
    writeback: Vec<String>,
    cleanup: Vec<String>,
}

pub struct DartReturn {
    pub public_type: TypeFragment,
    pub before_call: Vec<String>,
    pub arguments: Vec<String>,
    pub call_result: Option<String>,
    pub after_call: Vec<String>,
    /// Always run after the native call, including when `after_call` throws
    /// (e.g. pooled success-out slots must return to `_$$BoltStoragePool`).
    pub finally: Vec<String>,
    pub expression: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct OutPointer {
    ty: CBridgeType,
}

impl OutPointer {
    fn from_index(
        index: crate::bridge::c::ParameterIndex,
        function: &impl NativeParameterSource,
    ) -> Result<Self> {
        match function.parameter(index).ty() {
            CBridgeType::MutPointer(inner) => Ok(Self {
                ty: inner.as_ref().clone(),
            }),
            _ => broken("Dart out storage is not a mutable C pointer"),
        }
    }

    fn allocation(&self, name: &str) -> Result<String> {
        let native = dart_native::NativeType::from_c(&self.ty)?;
        Ok(format!(
            "final {name} = _$$BoltCallocPtr<{}>.alloc($$ffi.sizeOf<{}>());",
            native.native(),
            native.native(),
        ))
    }

    fn allocation_pooled(&self, name: &str) -> Result<(String, String, String)> {
        let native = dart_native::NativeType::from_c(&self.ty)?;
        Ok((
            format!(
                "final {name} = _$$BoltStoragePool.acquireStorage($$ffi.sizeOf<{}>());",
                native.native()
            ),
            format!("{name}.ptr.cast<{}>()", native.native()),
            format!("_$$BoltStoragePool.releaseStorage({name});"),
        ))
    }

    fn read(&self, pointer: &str) -> Result<String> {
        dart_native::pointer_read(&self.ty, pointer)
    }
}

impl Function {
    #[allow(clippy::too_many_arguments)]
    pub fn from_callable(
        name: &boltffi_binding::CanonicalName,
        symbol: &NativeSymbol,
        callable: &ExportedCallable<Native>,
        placement: Placement,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
        doc: Option<&boltffi_binding::DocComment>,
    ) -> Result<Self> {
        let name = Name::new(name).lower_camel()?;
        let start_function = dart_native::bridge_function(symbol, bridge.functions())?;
        let completion = match callable.execution() {
            ExecutionDecl::Synchronous(_) => None,
            ExecutionDecl::Asynchronous(binding_native::AsyncProtocol::PollHandle {
                poll,
                complete,
                cancel,
                free,
                ..
            }) => Some(AsyncFunctions {
                poll,
                cancel,
                free,
                completion: dart_native::bridge_function(complete, bridge.functions())?,
            }),
            ExecutionDecl::Asynchronous(_) => {
                return super::super::unsupported("async protocol other than poll handle");
            }
        };

        let mut group_index = 0;
        let mut receiver_setup = Vec::new();
        let mut receiver_writeback = Vec::new();
        let mut receiver_cleanup = Vec::new();
        let mut arguments = Vec::new();
        let mut helpers = Vec::new();
        if let Some(receive) = callable.receiver() {
            let receiver = match &placement {
                Placement::Instance(receiver) => receiver,
                _ => return super::super::unsupported("callable receiver placement"),
            };
            if receive == Receive::ByMutRef
                && completion.is_some()
                && matches!(receiver, Receiver::EncodedRecord(_))
            {
                return super::super::unsupported("asynchronous mutable encoded record receiver");
            }
            let group = start_function.parameter_groups().get(group_index).ok_or(
                Error::BrokenBridgeContract {
                    bridge: "c",
                    invariant: "Dart method receiver is missing from the C bridge",
                },
            )?;
            group_index += 1;
            let receiver_argument =
                render_receiver(receiver, receive, group, start_function, bridge, context)?;
            receiver_setup.extend(receiver_argument.setup);
            arguments.extend(receiver_argument.native_arguments);
            receiver_writeback.extend(receiver_argument.writeback);
            receiver_cleanup.extend(receiver_argument.cleanup);
        }

        let parameters = callable
            .params()
            .iter()
            .map(|parameter| {
                let group = start_function.parameter_groups().get(group_index).ok_or(
                    Error::BrokenBridgeContract {
                        bridge: "c",
                        invariant: "Dart parameter is missing from the C bridge",
                    },
                )?;
                group_index += 1;
                let default_value = parameter.meta().default();
                let (dart_parameter, default) = match parameter.payload() {
                    IncomingParam::Value(plan) => {
                        if completion.is_some()
                            && matches!(
                                plan,
                                ParamPlan::Direct {
                                    ty: DirectValueType::Record(_),
                                    receive: Receive::ByMutRef,
                                }
                            )
                        {
                            return super::super::unsupported(
                                "asynchronous mutable direct record parameter",
                            );
                        }
                        let dart_parameter = render_parameter(
                            Name::new(parameter.name()).lower_camel()?,
                            plan,
                            group,
                            start_function,
                            bridge,
                            context,
                        )?;
                        let default = default_value
                            .map(|value| {
                                let value_type =
                                    plan.value_type().ok_or(Error::UnsupportedTarget {
                                        target: "dart",
                                        shape: "default value for this parameter type",
                                    })?;
                                DefaultExpression::render(&value_type, value, context)
                            })
                            .transpose()?;
                        (dart_parameter, default)
                    }
                    IncomingParam::Closure(declaration) => {
                        let ParameterGroup::Closure(protocol) = group else {
                            return broken("Dart closure parameter disagrees with C bridge group");
                        };
                        let closure = ClosureArgument::from_declaration(
                            parameter.name(),
                            declaration,
                            protocol,
                            bridge,
                            context,
                        )?;
                        if let Some(helper) = closure.helper {
                            helpers.push(helper);
                        }
                        let default = default_value
                            .map(|value| match value {
                                DefaultValue::Null
                                    if declaration.presence() == HandlePresence::Nullable =>
                                {
                                    Ok(DefaultExpression::Constant(Literal::new("null")))
                                }
                                _ => super::super::unsupported("non-null closure default"),
                            })
                            .transpose()?;
                        (
                            DartParameter::new(
                                closure.name,
                                closure.public_type,
                                DartArgument::new(closure.setup, closure.arguments, Vec::new()),
                            ),
                            default,
                        )
                    }
                };
                Ok(dart_parameter.with_default(default))
            })
            .collect::<Result<Vec<_>>>()?;

        let (return_function, return_groups) = completion.as_ref().map_or_else(
            || {
                (
                    start_function,
                    &start_function.parameter_groups()[group_index..],
                )
            },
            |asynchronous| {
                (
                    asynchronous.completion,
                    &asynchronous.completion.parameter_groups()[1..],
                )
            },
        );
        let returns = render_return(
            callable.returns().plan(),
            callable.error(),
            return_function,
            return_groups,
            bridge,
            context,
        )?;

        let declarations = parameters
            .iter()
            .map(|parameter| parameter.signature.clone())
            .collect::<Vec<_>>();
        let positional_count = declarations
            .iter()
            .position(|parameter| parameter.default().is_some())
            .unwrap_or(declarations.len());
        receiver_setup.extend(
            parameters
                .iter()
                .flat_map(|parameter| parameter.argument.setup.iter().cloned()),
        );
        arguments.extend(
            parameters
                .iter()
                .flat_map(|parameter| parameter.argument.native_arguments.iter().cloned()),
        );
        let writeback = receiver_writeback
            .into_iter()
            .chain(
                parameters
                    .iter()
                    .flat_map(|parameter| parameter.argument.writeback.iter().cloned()),
            )
            .collect::<Vec<_>>();
        let cleanup = receiver_cleanup
            .into_iter()
            .chain(
                parameters
                    .iter()
                    .flat_map(|parameter| parameter.argument.cleanup.iter().cloned()),
            )
            .collect::<Vec<_>>();

        let asynchronous = completion.is_some();
        let public_return_type = match asynchronous {
            true => returns.public_type.clone().future(),
            false => returns.public_type.clone(),
        };
        let placement = match placement {
            Placement::TopLevel => FunctionPlacement::TopLevel,
            Placement::Static => FunctionPlacement::Static,
            Placement::Getter { associated } => FunctionPlacement::Getter { associated },
            Placement::Instance(_) => FunctionPlacement::Instance,
            Placement::Initializer { owner, .. }
                if !asynchronous && returns.public_type.as_str() == owner.as_str() =>
            {
                FunctionPlacement::Factory {
                    owner,
                    constructor: factory_constructor_name(&name),
                }
            }
            Placement::Initializer { .. } => FunctionPlacement::Static,
        };

        let cancellation_token =
            match completion.is_some() && !matches!(placement, FunctionPlacement::Getter { .. }) {
                true => Some(reserved_cancellation_token_name(&declarations)?),
                false => None,
            };

        let native_arguments = arguments
            .iter()
            .cloned()
            .chain(
                completion
                    .is_none()
                    .then_some(&returns.arguments)
                    .into_iter()
                    .flatten()
                    .cloned(),
            )
            .collect::<Vec<_>>();
        let invocation = format!(
            "_f${}({})",
            start_function.name(),
            native_arguments.join(", ")
        );
        let owned = parameters
            .iter()
            .filter_map(|parameter| parameter.argument.owned_class.as_ref())
            .collect::<Vec<_>>();
        let invocation = if owned.is_empty() {
            invocation
        } else {
            OwnedCallTemplate {
                owned,
                invocation,
                returns_value: !matches!(start_function.returns(), CBridgeType::Void),
            }
            .render()?
        };
        let call = match completion {
            Some(asynchronous) => render_async_call(
                &invocation,
                asynchronous,
                &receiver_setup,
                &cleanup,
                &returns,
                cancellation_token.as_ref(),
            )?,
            None => render_sync_call(&invocation, &receiver_setup, &writeback, &cleanup, &returns),
        };
        let initializations = parameters
            .iter()
            .filter_map(|parameter| parameter.default_initialization.as_ref())
            .fold(String::new(), |mut source, initialization| {
                source.push_str(initialization.as_str());
                source.push_str(";\n");
                source
            });
        let body = if initializations.is_empty() {
            call
        } else {
            initializations + &call
        };
        Ok(Self {
            documentation: Documentation::new(doc, 0),
            name,
            parameters: declarations,
            positional_count,
            return_type: public_return_type,
            placement,
            body: indent(&body, 2),
            helpers,
            cancellation_token,
        })
    }

    pub fn source(&self) -> String {
        FunctionTemplate { function: self }
            .render()
            .expect("rendering an in-memory Dart function template cannot fail")
    }

    pub fn render(self) -> Emitted {
        let mut emitted = Emitted::primary([self.source(), "\n".to_owned()].concat());
        for (id, text) in self.helpers {
            emitted = emitted.with_aux(AuxChunk::Helper {
                id,
                text: text.into(),
            });
        }
        emitted
    }

    pub fn helpers(&self) -> &[(HelperId, String)] {
        &self.helpers
    }

    fn documentation(&self) -> &Documentation {
        &self.documentation
    }

    fn name(&self) -> &Identifier {
        &self.name
    }

    fn positional_parameters(&self) -> &[Parameter] {
        &self.parameters[..self.positional_count]
    }

    fn named_parameters(&self) -> &[Parameter] {
        &self.parameters[self.positional_count..]
    }

    fn has_named_parameters(&self) -> bool {
        !self.named_parameters().is_empty() || self.cancellable()
    }

    fn return_type(&self) -> &TypeFragment {
        &self.return_type
    }

    fn placement(&self) -> &FunctionPlacement {
        &self.placement
    }

    fn body(&self) -> &str {
        &self.body
    }

    fn cancellable(&self) -> bool {
        self.cancellation_token.is_some()
    }

    fn cancellation_token(&self) -> &Identifier {
        self.cancellation_token
            .as_ref()
            .expect("template guards Dart cancellation token access")
    }
}

impl DartParameter {
    fn spanned(
        mut self,
        index: crate::bridge::c::ParameterIndex,
        function: &impl NativeParameterSource,
    ) -> Result<Self> {
        self.argument = self.argument.into_span(index, function)?;
        Ok(self)
    }

    pub fn public_type(&self) -> &TypeFragment {
        self.signature.ty()
    }

    pub fn signature(&self) -> &Parameter {
        &self.signature
    }

    pub fn setup(&self) -> &[String] {
        &self.argument.setup
    }

    pub fn native_arguments(&self) -> &[String] {
        &self.argument.native_arguments
    }

    pub fn writeback(&self) -> &[String] {
        &self.argument.writeback
    }

    pub fn cleanup(&self) -> &[String] {
        &self.argument.cleanup
    }

    fn new(name: Identifier, ty: TypeFragment, argument: DartArgument) -> Self {
        Self {
            signature: Parameter::new(name, ty),
            default_initialization: None,
            argument,
        }
    }

    fn with_default(mut self, default: Option<DefaultExpression>) -> Self {
        match default {
            Some(DefaultExpression::Constant(default)) => {
                self.signature = self.signature.with_default(default);
            }
            Some(DefaultExpression::Runtime(default)) => {
                self.default_initialization = Some(Expression::new(format!(
                    "{} ??= {default}",
                    self.signature.name()
                )));
                self.signature = Parameter::new(
                    self.signature.name().clone(),
                    self.signature.ty().clone().optional(),
                )
                .with_default(Literal::new("null"));
            }
            None => {}
        }
        self
    }
}

impl DartArgument {
    fn new(setup: Vec<String>, native_arguments: Vec<String>, writeback: Vec<String>) -> Self {
        Self {
            owned_class: None,
            setup,
            native_arguments,
            writeback,
            cleanup: Vec::new(),
        }
    }

    fn into_span(
        mut self,
        index: crate::bridge::c::ParameterIndex,
        function: &impl NativeParameterSource,
    ) -> Result<Self> {
        let [pointer, length] = self.native_arguments.as_slice() else {
            return broken("Dart span argument does not hold one pointer and one length");
        };
        let carrier = dart_native::NativeType::from_c(function.parameter(index).ty())?;
        self.native_arguments = vec![carrier.lent_span(index.position(), pointer, length)];
        Ok(self)
    }

    fn with_cleanup(
        setup: Vec<String>,
        native_arguments: Vec<String>,
        cleanup: Vec<String>,
    ) -> Self {
        Self {
            owned_class: None,
            setup,
            native_arguments,
            writeback: Vec::new(),
            cleanup,
        }
    }

    fn with_writeback_and_cleanup(
        setup: Vec<String>,
        native_arguments: Vec<String>,
        writeback: Vec<String>,
        cleanup: Vec<String>,
    ) -> Self {
        Self {
            owned_class: None,
            setup,
            native_arguments,
            writeback,
            cleanup,
        }
    }
}

impl FunctionPlacement {
    fn factory(&self) -> bool {
        matches!(self, Self::Factory { .. })
    }

    fn owner(&self) -> &Identifier {
        match self {
            Self::Factory { owner, .. } => owner,
            _ => unreachable!("template guards Dart factory owner access"),
        }
    }

    fn constructor(&self) -> Option<&Identifier> {
        match self {
            Self::Factory { constructor, .. } => constructor.as_ref(),
            _ => None,
        }
    }

    fn static_keyword(&self) -> &'static str {
        match self {
            Self::Static | Self::Getter { associated: true } => "static ",
            Self::TopLevel
            | Self::Getter { associated: false }
            | Self::Instance
            | Self::Factory { .. } => "",
        }
    }

    fn getter_keyword(&self) -> &'static str {
        match self {
            Self::Getter { .. } => "get ",
            _ => "",
        }
    }

    fn getter(&self) -> bool {
        matches!(self, Self::Getter { .. })
    }
}

pub fn associated_functions(
    initializers: &[boltffi_binding::InitializerDecl<Native>],
    methods: &[boltffi_binding::ExportedMethodDecl<Native, NativeSymbol>],
    initializer_placement: Placement,
    receiver: Receiver,
    bridge: &CBridgeContract,
    context: &RenderContext<Native>,
) -> Result<Vec<Function>> {
    let initializers = initializers.iter().map(|initializer| {
        Function::from_callable(
            initializer.name(),
            initializer.symbol(),
            initializer.callable(),
            initializer_placement.clone(),
            bridge,
            context,
            initializer.meta().doc(),
        )
    });
    let methods = methods.iter().map(|method| {
        let placement = match method.callable().receiver() {
            Some(_) => Placement::Instance(receiver.clone()),
            None => Placement::Static,
        };
        Function::from_callable(
            method.name(),
            method.target(),
            method.callable(),
            placement,
            bridge,
            context,
            method.meta().doc(),
        )
    });
    initializers.chain(methods).collect()
}

struct AsyncFunctions<'bridge> {
    poll: &'bridge NativeSymbol,
    cancel: &'bridge NativeSymbol,
    free: &'bridge NativeSymbol,
    completion: &'bridge CFunction,
}

pub fn render_parameter(
    name: Identifier,
    plan: &ParamPlan<Native, boltffi_binding::IntoRust>,
    group: &ParameterGroup,
    function: &impl NativeParameterSource,
    bridge: &CBridgeContract,
    context: &RenderContext<Native>,
) -> Result<DartParameter> {
    if let ParamPlan::Custom { id, .. } = plan {
        let rendered = render_parameter(name, plan.crossing(), group, function, bridge, context)?;
        return Ok(DartParameter {
            signature: rendered
                .signature
                .with_type(type_name::type_ref(&TypeRef::Custom(*id), context)?),
            ..rendered
        });
    }
    match plan {
        ParamPlan::Direct { ty, receive } => {
            let public_type = type_name::direct_value(ty, context)?;
            let argument = render_direct_argument(name.as_str(), ty, *receive, group, function)?;
            Ok(DartParameter::new(name, public_type, argument))
        }
        ParamPlan::Encoded { ty, codec, .. } => match group {
            ParameterGroup::Value(index) => match function.parameter(*index).ty() {
                CBridgeType::Span => {
                    render_encoded_parameter(name, ty, codec, context)?.spanned(*index, function)
                }
                CBridgeType::SpanMut | CBridgeType::MutPointer(_) => {
                    super::super::unsupported("mutable encoded parameter")
                }
                _ => broken("encoded Dart parameter disagrees with C bridge group"),
            },
            _ => broken("encoded Dart parameter disagrees with C bridge group"),
        },
        ParamPlan::Handle {
            target,
            presence,
            receive,
            ..
        } => {
            let ParameterGroup::Value(_) = group else {
                return broken("handle Dart parameter disagrees with C bridge group");
            };
            if let HandleTarget::Class(class) = target
                && *receive == Receive::ByValue
            {
                let declaration = context.class(*class).ok_or(Error::BrokenBridgeContract {
                    bridge: "c",
                    invariant: "missing class declaration for ownership transfer",
                })?;
                let local = Identifier::parse(format!("_l${name}OwnedHandle"))?;
                let mut argument =
                    DartArgument::new(Vec::new(), vec![local.to_string()], Vec::new());
                argument.owned_class = Some(OwnedClassArgument {
                    parameter: name.clone(),
                    local,
                    release: Identifier::parse(declaration.release().name().as_str())?,
                    presence: *presence,
                });
                return Ok(DartParameter::new(
                    name,
                    type_name::handle(target, *presence, context)?,
                    argument,
                ));
            }
            let argument = match target {
                HandleTarget::Class(_) => match presence {
                    HandlePresence::Required => format!("{name}._handle"),
                    HandlePresence::Nullable => format!("{name}?._handle ?? 0"),
                },
                HandleTarget::Callback(_) => {
                    let callback = type_name::handle(target, HandlePresence::Required, context)?;
                    format!("_{callback}Bridge.create({name})")
                }
                HandleTarget::Stream(_) => {
                    return super::super::unsupported("stream handle parameter");
                }
            };
            let public_type = type_name::handle(target, *presence, context)?;
            Ok(DartParameter::new(
                name,
                public_type,
                DartArgument::new(Vec::new(), vec![argument], Vec::new()),
            ))
        }
        ParamPlan::DirectVec {
            element,
            shape,
            receive,
        } => {
            let span = match (shape, group) {
                (
                    binding_native::BufferShape::Span | binding_native::BufferShape::SpanMut,
                    ParameterGroup::DirectVectorSpan(vector),
                ) => vector.span(),
                _ => return broken("direct-vector Dart parameter disagrees with C bridge group"),
            };
            let storage = format!("_l${}Storage", name.as_str());
            let parameter = match element {
                DirectVectorElementType::Primitive(primitive) => {
                    let primitive = primitive.primitive();
                    let vector = PrimitiveVector::new(primitive)?;
                    let native_type = vector.native();
                    let populate = vector.populate(&storage, name.as_str())?;
                    let public_type = type_name::direct_vector(element, context)?;
                    let writeback = match receive {
                        Receive::ByMutRef => {
                            vec![vector.writeback(&storage, name.as_str())?]
                        }
                        _ => Vec::new(),
                    };
                    let native = native_type.native();
                    let setup = vec![
                        format!(
                            "final {storage} = _$$BoltStoragePool.acquireStorage($$ffi.sizeOf<{native}>() * {name}.length);"
                        ),
                        populate,
                    ];
                    let args = vec![format!("{storage}.ptr"), format!("{name}.length")];
                    let release = vec![format!("_$$BoltStoragePool.releaseStorage({storage});")];
                    let argument = if writeback.is_empty() {
                        DartArgument::with_cleanup(setup, args, release)
                    } else {
                        DartArgument::with_writeback_and_cleanup(setup, args, writeback, release)
                    };
                    DartParameter::new(name, public_type, argument)
                }
                DirectVectorElementType::Record(record) => {
                    let direct = DirectValueType::Record(*record);
                    let public = type_name::direct_value(&direct, context)?;
                    let native = dart_native::direct_record_struct(bridge, *record)?;
                    let argument = DartArgument::with_cleanup(
                        vec![
                            format!(
                                "final {storage} = _$$BoltStoragePool.acquireStorage($$ffi.sizeOf<{native}>() * {name}.length);"
                            ),
                            format!(
                                "for (var _l$index = 0; _l$index < {name}.length; _l$index++) {{ {name}[_l$index]._m$writeStruct(({storage}.ptr.cast<{native}>() + _l$index)); }}"
                            ),
                        ],
                        vec![format!("{storage}.ptr"), format!("{name}.length")],
                        vec![format!("_$$BoltStoragePool.releaseStorage({storage});")],
                    );
                    DartParameter::new(name, TypeFragment::new(format!("List<{public}>")), argument)
                }
            };
            parameter.spanned(span, function)
        }
        ParamPlan::ScalarOption { primitive } => {
            let ParameterGroup::Value(index) = group else {
                return broken("scalar-option Dart parameter disagrees with C bridge group");
            };
            let carrier = dart_native::NativeType::from_c(function.parameter(*index).ty())?;
            let argument = DartArgument::new(
                Vec::new(),
                vec![carrier.lent_option(index.position(), name.as_str())],
                Vec::new(),
            );
            Ok(DartParameter::new(
                name,
                type_name::primitive_type(*primitive)?.optional(),
                argument,
            ))
        }
        _ => super::super::unsupported("unknown parameter crossing"),
    }
}

fn render_receiver(
    receiver: &Receiver,
    receive: Receive,
    group: &ParameterGroup,
    function: &impl NativeParameterSource,
    bridge: &CBridgeContract,
    context: &RenderContext<Native>,
) -> Result<DartArgument> {
    match receiver {
        Receiver::Class => Ok(DartArgument::new(
            vec!["_f$throwIfDisposed();".to_owned()],
            vec!["_handle".to_owned()],
            Vec::new(),
        )),
        Receiver::DirectValue(ty @ DirectValueType::Record(_)) => {
            render_direct_argument("this", ty, receive, group, function)
        }
        Receiver::DirectValue(DirectValueType::Enum(_)) if receive == Receive::ByMutRef => {
            super::super::unsupported("mutable enum receiver")
        }
        Receiver::DirectValue(DirectValueType::Enum(_)) => Ok(DartArgument::new(
            Vec::new(),
            vec!["value".to_owned()],
            Vec::new(),
        )),
        Receiver::DirectValue(DirectValueType::Primitive(_)) => {
            super::super::unsupported("primitive method owner")
        }
        Receiver::EncodedRecord(_) | Receiver::EncodedEnum => {
            let storage = "_l$selfStorage";
            let writer = "_l$selfWriter";
            let mut argument = DartArgument::with_cleanup(
                vec![
                    format!(
                        "final {storage} = _$$BoltStoragePool.acquireStorage(_m$wireEncodedSize());"
                    ),
                    format!(
                        "final {writer} = _$$BoltWireEncoder(_$$BoltBufWriter.fromSpan({storage}.ptr, {storage}.len));"
                    ),
                    format!("_m$wireEncode({writer});"),
                ],
                vec![format!("{storage}.ptr"), format!("{writer}.len")],
                vec![format!("_$$BoltStoragePool.releaseStorage({storage});")],
            );
            match (receive, group) {
                (Receive::ByValue | Receive::ByRef, ParameterGroup::Value(index))
                    if function.parameter(*index).ty() == &CBridgeType::Span =>
                {
                    argument = argument.into_span(*index, function)?;
                }
                (Receive::ByMutRef, ParameterGroup::Value(index))
                    if function.parameter(*index).ty()
                        == &CBridgeType::MutPointer(Box::new(CBridgeType::Writeback)) =>
                {
                    let Receiver::EncodedRecord(record_id) = receiver else {
                        return super::super::unsupported("mutable data enum receiver");
                    };
                    let Some(RecordDecl::Encoded(record)) = context.record(*record_id) else {
                        return broken("encoded Dart receiver has no encoded record declaration");
                    };
                    let writeback = OutPointer::from_index(*index, function)?;
                    let [pointer, length] = argument.native_arguments.as_slice() else {
                        return broken(
                            "encoded Dart receiver does not hold one pointer and one length",
                        );
                    };
                    argument.setup.extend([
                        writeback.allocation("_l$selfWriteback")?,
                        format!("_l$selfWriteback.ptr.ref.input.ptr = {pointer};"),
                        format!("_l$selfWriteback.ptr.ref.input.len = {length};"),
                    ]);
                    argument.native_arguments = vec!["_l$selfWriteback.ptr".to_owned()];
                    argument.writeback.push(
                        EncodedRecordWritebackTemplate {
                            name: super::declaration_name(record.name())?,
                            fields: record
                                .fields()
                                .iter()
                                .map(|field| super::field_name(field.key()))
                                .collect::<Result<Vec<_>>>()?,
                        }
                        .render()?,
                    );
                    argument.cleanup.extend([
                        format!(
                            "_f${}(_l$selfWriteback.ptr.ref.output);",
                            bridge.support().buffer_free()?.name(),
                        ),
                        "_l$selfWriteback.dispose();".to_owned(),
                    ]);
                }
                _ => return broken("encoded Dart receiver disagrees with C bridge group"),
            }
            Ok(argument)
        }
    }
}

fn render_direct_argument(
    value: &str,
    ty: &DirectValueType,
    receive: Receive,
    group: &ParameterGroup,
    function: &impl NativeParameterSource,
) -> Result<DartArgument> {
    match ty {
        DirectValueType::Primitive(_) | DirectValueType::Enum(_) => {
            let ParameterGroup::Value(_) = group else {
                return broken("scalar direct Dart parameter disagrees with C bridge group");
            };
            if receive == Receive::ByMutRef {
                return super::super::unsupported("mutable scalar parameter");
            }
            let argument = match ty {
                DirectValueType::Primitive(_) => value.to_owned(),
                DirectValueType::Enum(_) => format!("{value}.value"),
                _ => unreachable!(),
            };
            Ok(DartArgument::new(Vec::new(), vec![argument], Vec::new()))
        }
        DirectValueType::Record(_) => {
            let recv = if value == "this" {
                String::new()
            } else {
                format!("{value}.")
            };
            match (receive, group) {
                (Receive::ByValue, ParameterGroup::Value(_)) => Ok(DartArgument::new(
                    Vec::new(),
                    vec![format!("{recv}_m$toStruct()")],
                    Vec::new(),
                )),
                (Receive::ByRef, ParameterGroup::Value(index)) => {
                    match function.parameter(*index).ty() {
                        CBridgeType::ConstPointer(inner) => {
                            let native = dart_native::NativeType::from_c(inner)?;
                            let storage = format!("_l${}Storage", value.trim_start_matches("this"));
                            Ok(DartArgument::new(
                                vec![
                                    format!(
                                        "final {storage} = _$$BoltCallocPtr<{}>.alloc($$ffi.sizeOf<{}>());",
                                        native.native(),
                                        native.native(),
                                    ),
                                    format!("{recv}_m$writeStruct({storage}.ptr);"),
                                ],
                                vec![format!("{storage}.ptr")],
                                Vec::new(),
                            ))
                        }
                        CBridgeType::DirectRecord(_) | CBridgeType::Named(_) => {
                            Ok(DartArgument::new(
                                Vec::new(),
                                vec![format!("{recv}_m$toStruct()")],
                                Vec::new(),
                            ))
                        }
                        _ => broken("borrowed direct record disagrees with its C parameter type"),
                    }
                }
                (Receive::ByMutRef, ParameterGroup::Value(index)) => {
                    let record = OutPointer::from_index(*index, function)?;
                    let storage = format!("_l${}Storage", value.trim_start_matches("this"));
                    Ok(DartArgument::with_cleanup(
                        vec![
                            record.allocation(&storage)?,
                            format!("{recv}_m$writeStruct({storage}.ptr);"),
                        ],
                        vec![format!("{storage}.ptr")],
                        vec![format!(
                            "{recv}_m$updateFromStruct({});",
                            record.read(&format!("{storage}.ptr"))?
                        )],
                    ))
                }
                _ => broken("direct record Dart parameter disagrees with C bridge group"),
            }
        }
    }
}

pub fn render_return(
    plan: &ReturnPlan<Native, boltffi_binding::OutOfRust>,
    error: &ErrorDecl<Native, boltffi_binding::OutOfRust>,
    function: &impl NativeCallableSource,
    groups: &[ParameterGroup],
    bridge: &CBridgeContract,
    context: &RenderContext<Native>,
) -> Result<DartReturn> {
    if let ReturnPlan::Custom { id, .. } = plan {
        let rendered = render_return(plan.crossing(), error, function, groups, bridge, context)?;
        return Ok(DartReturn {
            public_type: type_name::type_ref(&TypeRef::Custom(*id), context)?,
            ..rendered
        });
    }
    let mut group_index = 0;
    let completion_status = match groups.first() {
        Some(ParameterGroup::CompletionStatusOut(index)) => {
            group_index += 1;
            Some(OutPointer::from_index(*index, function)?)
        }
        _ => None,
    };
    let mut value = match plan {
        ReturnPlan::Void => DartReturn {
            public_type: TypeFragment::new("void"),
            before_call: Vec::new(),
            arguments: Vec::new(),
            call_result: None,
            after_call: Vec::new(),
            finally: Vec::new(),
            expression: None,
        },
        ReturnPlan::DirectViaReturnSlot { ty } => direct_return(ty, context)?,
        ReturnPlan::EncodedViaReturnSlot { ty, codec, .. } => {
            encoded_return(ty, codec, bridge, context)?
        }
        ReturnPlan::HandleViaReturnSlot {
            target, presence, ..
        } => handle_return(target, *presence, context)?,
        ReturnPlan::ScalarOptionViaReturnSlot { primitive, .. } => {
            scalar_option_return(*primitive)?
        }
        ReturnPlan::DirectVecViaReturnSlot { element } => {
            direct_vector_return(element, bridge, context)?
        }
        ReturnPlan::ClosureViaReturnSlot(closure) => {
            let protocol =
                bridge
                    .closure(closure.signature())
                    .ok_or(Error::BrokenBridgeContract {
                        bridge: "c",
                        invariant: "Dart closure return has no C closure call",
                    })?;
            let returned = ReturnedClosure::from_declaration(closure, protocol, bridge, context)?;
            DartReturn {
                public_type: returned.public_type,
                before_call: Vec::new(),
                arguments: Vec::new(),
                call_result: Some(returned.call_result),
                after_call: returned.after_call,
                finally: Vec::new(),
                expression: Some(returned.expression),
            }
        }
        _ => return super::super::unsupported("unknown return crossing"),
    };

    let mut error_checks = Vec::new();
    if let Some(completion_status) = completion_status {
        let (alloc, pointer, release) =
            completion_status.allocation_pooled("_l$completionStatus")?;
        value.before_call.push(alloc);
        error_checks.push(format!(
            "final _l$completionStatusCode = {pointer}.ref.code;"
        ));
        error_checks.push(release);
        error_checks.push(status_check("_l$completionStatusCode"));
        value.arguments.insert(0, pointer);
    }
    match error {
        ErrorDecl::None(_) => {
            if function.returns() == &CBridgeType::Status {
                value.call_result = Some("_l$status".to_owned());
                error_checks.push(status_check("_l$status.code"));
            }
        }
        ErrorDecl::EncodedViaReturnSlot { ty, codec, .. } => {
            value.call_result = Some("_l$fallible".to_owned());
            error_checks.extend(outcome_check(
                "_l$fallible",
                ty,
                codec,
                "call",
                bridge,
                context,
            )?);
            if !matches!(plan, ReturnPlan::Void) {
                error_checks.push("final _l$result = _l$fallible.success;".to_owned());
            }
        }
    }
    if group_index != groups.len() {
        return broken("Dart callable left unconsumed C return parameter groups");
    }
    value.after_call.splice(0..0, error_checks);
    Ok(value)
}

fn status_check(status: &str) -> String {
    format!(
        "if ({status} != 0) {{ throw $$BoltException('BoltFFI call failed with status ${{{status}}}'); }}"
    )
}

pub fn outcome_check(
    fallible: &str,
    ty: &TypeRef,
    codec: &ReadPlan,
    arguments: &str,
    bridge: &CBridgeContract,
    context: &RenderContext<Native>,
) -> Result<Vec<String>> {
    let read = codec
        .render_with(&mut Reader::new("_l$errorReader", context))?
        .into_source();
    Ok(vec![
        format!("if ({fallible}.outcome != 0) {{"),
        "  try {".to_owned(),
        format!(
            "    if ({fallible}.outcome != 1) {{ throw $$BoltException('BoltFFI rejected the {arguments} arguments'); }}"
        ),
        format!(
            "    final _l$errorReader = _$$BoltWireDecoder(_$$BoltBufReader.fromSpan({fallible}.error.ptr, {fallible}.error.len));"
        ),
        format!("    throw {};", error_throw(ty, &read)?),
        "  } finally {".to_owned(),
        format!(
            "    _f${}({fallible}.error);",
            bridge.support().buffer_free()?.name()
        ),
        "  }".to_owned(),
        "}".to_owned(),
    ])
}

pub fn error_throw(ty: &TypeRef, decoded: &str) -> Result<String> {
    Ok(match ty {
        TypeRef::String => format!("$$BoltException({decoded})"),
        TypeRef::Record(_) | TypeRef::Enum(_) => decoded.to_owned(),
        _ => return super::super::unsupported("Dart encoded error payload"),
    })
}

fn direct_return(ty: &DirectValueType, context: &RenderContext<Native>) -> Result<DartReturn> {
    let expression = match ty {
        DirectValueType::Primitive(_) => "_l$result".to_owned(),
        DirectValueType::Enum(_) => format!(
            "{}._m$fromDiscriminant(_l$result)",
            type_name::direct_value(ty, context)?
        ),
        DirectValueType::Record(_) => format!(
            "{}._m$fromStruct(_l$result)",
            type_name::direct_value(ty, context)?
        ),
    };
    value_return(type_name::direct_value(ty, context)?, expression)
}

fn encoded_return(
    ty: &TypeRef,
    codec: &ReadPlan,
    bridge: &CBridgeContract,
    context: &RenderContext<Native>,
) -> Result<DartReturn> {
    let public_type = type_name::type_ref(ty, context)?;
    let decode_body = if matches!(ty, TypeRef::String) {
        "_l$decodedResult = _$$BoltUtil.readString(_l$result.ptr, _l$result.len);".to_owned()
    } else if matches!(ty, TypeRef::Optional(inner) if matches!(inner.as_ref(), TypeRef::String)) {
        "_l$decodedResult = _$$BoltUtil.readOptionString(_l$result.ptr, _l$result.len);".to_owned()
    } else if matches!(ty, TypeRef::Bytes) {
        "_l$decodedResult = _$$BoltUtil.readBytes(_l$result.ptr, _l$result.len);".to_owned()
    } else if matches!(ty, TypeRef::Sequence(inner) if matches!(inner.as_ref(), TypeRef::String)) {
        "_l$decodedResult = _$$BoltUtil.readStringList(_l$result.ptr, _l$result.len);".to_owned()
    } else {
        let expression = codec
            .render_with(&mut Reader::new("_l$resultReader", context))?
            .into_source();
        format!(
            "final _l$resultReader = _$$BoltWireDecoder(_$$BoltBufReader.fromSpan(_l$result.ptr, _l$result.len));\n  _l$decodedResult = {expression};"
        )
    };
    let mut value = value_return(public_type, "_l$decodedResult".to_owned())?;
    value.after_call.push(format!(
        "late final {} _l$decodedResult;\ntry {{\n  {decode_body}\n}} finally {{\n  _f${}(_l$result);\n}}",
        value.public_type.as_str(),
        bridge.support().buffer_free()?.name(),
    ));
    value.expression = Some("_l$decodedResult".to_owned());
    Ok(value)
}

fn handle_return(
    target: &HandleTarget,
    presence: HandlePresence,
    context: &RenderContext<Native>,
) -> Result<DartReturn> {
    let ty = type_name::handle(target, presence, context)?;
    let required = type_name::handle(target, HandlePresence::Required, context)?;
    let expression = match (target, presence) {
        (HandleTarget::Class(_), HandlePresence::Required) => {
            format!("{required}._(_l$result)")
        }
        (HandleTarget::Class(_), HandlePresence::Nullable) => {
            format!("_l$result == 0 ? null : {required}._(_l$result)")
        }
        (HandleTarget::Callback(_), HandlePresence::Required) => {
            format!("_{required}Bridge.wrap(_l$result)")
        }
        (HandleTarget::Callback(_), HandlePresence::Nullable) => {
            format!("_l$result.handle == 0 ? null : _{required}Bridge.wrap(_l$result)")
        }
        (HandleTarget::Stream(_), _) => {
            return super::super::unsupported("stream handle return");
        }
    };
    value_return(ty, expression)
}

fn scalar_option_return(primitive: boltffi_binding::Primitive) -> Result<DartReturn> {
    value_return(
        type_name::primitive_type(primitive)?.optional(),
        dart_native::NativeType::option_value("_l$result"),
    )
}

fn direct_vector_return(
    element: &DirectVectorElementType,
    bridge: &CBridgeContract,
    context: &RenderContext<Native>,
) -> Result<DartReturn> {
    let (setup, expression) = match element {
        DirectVectorElementType::Primitive(primitive) => {
            let primitive = primitive.primitive();
            let vector = PrimitiveVector::new(primitive)?;
            let count = format!(
                "_l$result.len ~/ $$ffi.sizeOf<{}>()",
                vector.native().native()
            );
            let expression = vector.copied_from("_l$result.ptr", &count)?;
            (Vec::new(), expression)
        }
        DirectVectorElementType::Record(record) => {
            let public = type_name::direct_value(&DirectValueType::Record(*record), context)?;
            let native = dart_native::direct_record_struct(bridge, *record)?;
            (
                vec![format!(
                    "final _l$count = _l$result.len ~/ $$ffi.sizeOf<{native}>();"
                )],
                format!(
                    "List<{public}>.generate(_l$count, (_l$index) => {public}._m$fromStruct((_l$result.ptr.cast<{native}>() + _l$index).ref))"
                ),
            )
        }
    };
    let public_type = type_name::direct_vector(element, context)?;
    let mut after_call = setup;
    after_call.push(format!(
        "late final {} _l$decoded;\ntry {{\n  _l$decoded = {expression};\n}} finally {{\n  _f${}(_l$result);\n}}",
        public_type.as_str(),
        bridge.support().buffer_free()?.name(),
    ));
    Ok(DartReturn {
        public_type,
        before_call: Vec::new(),
        arguments: Vec::new(),
        call_result: Some("_l$result".to_owned()),
        after_call,
        finally: Vec::new(),
        expression: Some("_l$decoded".to_owned()),
    })
}

fn value_return(public_type: TypeFragment, expression: String) -> Result<DartReturn> {
    Ok(DartReturn {
        public_type,
        before_call: Vec::new(),
        arguments: Vec::new(),
        call_result: Some("_l$result".to_owned()),
        after_call: Vec::new(),
        finally: Vec::new(),
        expression: Some(expression),
    })
}

fn render_sync_call(
    invocation: &str,
    setup: &[String],
    writeback: &[String],
    cleanup: &[String],
    returns: &DartReturn,
) -> String {
    let mut statements = setup.to_vec();
    statements.extend(returns.before_call.iter().cloned());

    let mut finally = returns.finally.clone();
    finally.extend(cleanup.iter().cloned());

    if writeback.is_empty() && finally.is_empty() {
        statements.push(match &returns.call_result {
            Some(result) => format!("final {result} = {invocation};"),
            None => format!("{invocation};"),
        });
        statements.extend(returns.after_call.iter().cloned());
        if let Some(expression) = &returns.expression {
            statements.push(format!("return {expression};"));
        }
        return statements.join("\n");
    }

    let mut inner = vec![match &returns.call_result {
        Some(result) => format!("final {result} = {invocation};"),
        None => format!("{invocation};"),
    }];
    inner.extend(returns.after_call.iter().cloned());
    inner.extend(writeback.iter().cloned());

    match &returns.expression {
        Some(expression) => {
            statements.push(format!(
                "late final {} _l$callResult;",
                returns.public_type.as_str()
            ));
            inner.push(format!("_l$callResult = {expression};"));
            if finally.is_empty() {
                statements.extend(inner);
            } else {
                statements.push(format!(
                    "try {{\n{}\n}} finally {{\n{}\n}}",
                    indent(&inner.join("\n"), 2),
                    indent(&finally.join("\n"), 2),
                ));
            }
            statements.push("return _l$callResult;".to_owned());
        }
        None => {
            if finally.is_empty() {
                statements.extend(inner);
            } else {
                statements.push(format!(
                    "try {{\n{}\n}} finally {{\n{}\n}}",
                    indent(&inner.join("\n"), 2),
                    indent(&finally.join("\n"), 2),
                ));
            }
        }
    }
    statements.join("\n")
}

fn reserved_cancellation_token_name(parameters: &[Parameter]) -> Result<Identifier> {
    Identifier::parse(super::super::name_style::cancellation_token_name(
        parameters.iter().map(|p| p.name().as_str()),
    ))
}

fn render_async_call(
    invocation: &str,
    asynchronous: AsyncFunctions<'_>,
    setup: &[String],
    cleanup: &[String],
    returns: &DartReturn,
    cancellation_token: Option<&Identifier>,
) -> Result<String> {
    let create_body = {
        let mut statements = setup.to_vec();
        statements.push(format!("final _l$future = {invocation};"));
        statements.extend(cleanup.iter().cloned());
        statements.push("return _l$future;".to_owned());
        statements.join("\n")
    };
    let completion_body = {
        let mut completion_arguments = vec!["_p$handle".to_owned()];
        completion_arguments.extend(returns.arguments.iter().cloned());
        let invocation = format!(
            "_f${}({})",
            asynchronous.completion.name(),
            completion_arguments.join(", ")
        );
        let mut statements = returns.before_call.clone();
        if returns.finally.is_empty() {
            statements.push(match &returns.call_result {
                Some(result) => format!("final {result} = {invocation};"),
                None => format!("{invocation};"),
            });
            statements.extend(returns.after_call.iter().cloned());
            if let Some(expression) = &returns.expression {
                statements.push(format!("return {expression};"));
            }
        } else {
            let mut inner = vec![match &returns.call_result {
                Some(result) => format!("final {result} = {invocation};"),
                None => format!("{invocation};"),
            }];
            inner.extend(returns.after_call.iter().cloned());
            match &returns.expression {
                Some(expression) => {
                    statements.push(format!(
                        "late final {} _l$callResult;",
                        returns.public_type.as_str()
                    ));
                    inner.push(format!("_l$callResult = {expression};"));
                    statements.push(format!(
                        "try {{\n{}\n}} finally {{\n{}\n}}",
                        indent(&inner.join("\n"), 2),
                        indent(&returns.finally.join("\n"), 2),
                    ));
                    statements.push("return _l$callResult;".to_owned());
                }
                None => {
                    statements.push(format!(
                        "try {{\n{}\n}} finally {{\n{}\n}}",
                        indent(&inner.join("\n"), 2),
                        indent(&returns.finally.join("\n"), 2),
                    ));
                }
            }
        }
        statements.join("\n")
    };
    let cancellation_token_argument = match cancellation_token {
        Some(name) => format!("\n  cancellationToken: {name},"),
        None => String::new(),
    };
    Ok(format!(
        "return _$$BoltFFIAsync.create(\n  createFuture: () {{\n{}\n  }},\n  pollFuture: _f${},\n  completeFuture: (_p$handle) {{\n{}\n  }},\n  freeFuture: _f${},\n  cancelFuture: _f${},{}\n);",
        indent(&create_body, 4),
        asynchronous.poll.name().as_str(),
        indent(&completion_body, 4),
        asynchronous.free.name().as_str(),
        asynchronous.cancel.name().as_str(),
        cancellation_token_argument,
    ))
}

fn factory_constructor_name(name: &Identifier) -> Option<Identifier> {
    match name.as_str() {
        "new" | "$new" => None,
        _ => Some(name.clone()),
    }
}

fn broken<T>(invariant: &'static str) -> Result<T> {
    Err(Error::BrokenBridgeContract {
        bridge: "c",
        invariant,
    })
}

fn render_encoded_parameter(
    name: Identifier,
    ty: &TypeRef,
    codec: &boltffi_binding::WritePlan,
    context: &RenderContext<Native>,
) -> Result<DartParameter> {
    let storage = format!("_l${}Storage", name.as_str());
    let public_type = type_name::type_ref(ty, context)?;
    if matches!(ty, TypeRef::String) {
        let written = format!("_l${}Len", name.as_str());
        let argument = DartArgument::with_cleanup(
            vec![
                format!(
                    "final {storage} = _$$BoltStoragePool.acquireStorage(4 + (({name}).length * 3));"
                ),
                format!(
                    "final {written} = _$$BoltUtil.writeString({storage}.ptr, {storage}.len, {name});"
                ),
            ],
            vec![format!("{storage}.ptr"), written],
            vec![format!("_$$BoltStoragePool.releaseStorage({storage});")],
        );
        return Ok(DartParameter::new(name, public_type, argument));
    }
    if matches!(ty, TypeRef::Optional(inner) if matches!(inner.as_ref(), TypeRef::String)) {
        let written = format!("_l${}Len", name.as_str());
        let argument = DartArgument::with_cleanup(
            vec![
                format!(
                    "final {storage} = _$$BoltStoragePool.acquireStorage(1 + ({name} == null ? 0 : 4 + (({name}).length * 3)));"
                ),
                format!(
                    "final {written} = _$$BoltUtil.writeOptionString({storage}.ptr, {storage}.len, {name});"
                ),
            ],
            vec![format!("{storage}.ptr"), written],
            vec![format!("_$$BoltStoragePool.releaseStorage({storage});")],
        );
        return Ok(DartParameter::new(name, public_type, argument));
    }
    if matches!(ty, TypeRef::Bytes) {
        let written = format!("_l${}Len", name.as_str());
        let argument = DartArgument::with_cleanup(
            vec![
                format!(
                    "final {storage} = _$$BoltStoragePool.acquireStorage(4 + ({name}).length);"
                ),
                format!(
                    "final {written} = _$$BoltUtil.writeBytes({storage}.ptr, {storage}.len, {name});"
                ),
            ],
            vec![format!("{storage}.ptr"), written],
            vec![format!("_$$BoltStoragePool.releaseStorage({storage});")],
        );
        return Ok(DartParameter::new(name, public_type, argument));
    }
    if matches!(ty, TypeRef::Sequence(inner) if matches!(inner.as_ref(), TypeRef::String)) {
        let written = format!("_l${}Len", name.as_str());
        let argument = DartArgument::with_cleanup(
            vec![
                format!(
                    "final {storage} = _$$BoltStoragePool.acquireStorage(4 + {name}.fold<int>(0, (_l$size, _l$item) => _l$size + 4 + ((_l$item).length * 3)));"
                ),
                format!(
                    "final {written} = _$$BoltUtil.writeStringList({storage}.ptr, {storage}.len, {name});"
                ),
            ],
            vec![format!("{storage}.ptr"), written],
            vec![format!("_$$BoltStoragePool.releaseStorage({storage});")],
        );
        return Ok(DartParameter::new(name, public_type, argument));
    }
    let writer = format!("_l${}Writer", name.as_str());
    let size = codec
        .size_with(&mut Sizer::new(
            ValueScope::current(name.to_string()),
            context,
        ))?
        .into_source();
    let writes = codec
        .render_with(&mut Writer::new(
            &writer,
            ValueScope::current(name.to_string()),
            context,
        ))
        .into_iter()
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .map(super::super::codec::WriteStatement::into_source)
        .collect::<Vec<_>>();
    Ok(DartParameter::new(
        name,
        public_type,
        DartArgument::with_cleanup(
        std::iter::once(format!(
            "final {storage} = _$$BoltStoragePool.acquireStorage({size});"
        ))
        .chain(std::iter::once(format!(
            "final {writer} = _$$BoltWireEncoder(_$$BoltBufWriter.fromSpan({storage}.ptr, {storage}.len));"
        )))
        .chain(writes)
        .collect(),
        vec![
            format!("{storage}.ptr"),
            format!("{writer}.len"),
        ],
        vec![format!("_$$BoltStoragePool.releaseStorage({storage});")],
        ),
    ))
}
