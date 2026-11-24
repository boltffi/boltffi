use super::super::class::OwnedClassArgument;
use boltffi_binding::{
    DirectValueType, DirectVectorElementType, HandlePresence, HandleTarget, Native, OutOfRust,
    OutgoingParam, ParamPlan, TypeRef,
};

use crate::{
    bridge::c::{CBridgeContract, ParameterGroup, ParameterIndex},
    core::{Error, RenderContext, Result},
};

use super::super::super::{
    codec::{Reader, Sizer, ValueScope, Writer},
    name_style::Name,
    native::{self, NativeParameterSource, NativeType},
    render::direct_vector::PrimitiveVector,
    syntax::{Identifier, Parameter, TypeFragment},
    type_name,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CallbackParameter {
    received_class: Option<ReceivedClass>,
    signature: Parameter,
    entry_setup: Vec<String>,
    entry_argument: String,
    proxy_setup: Vec<String>,
    proxy_arguments: Vec<String>,
    proxy_cleanup: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReceivedClass {
    pub owned: OwnedClassArgument,
    pub carrier: String,
    pub pending: Identifier,
    pub wrapper: Identifier,
    pub class: TypeFragment,
}

impl CallbackParameter {
    pub fn received_class(&self) -> Option<&ReceivedClass> {
        self.received_class.as_ref()
    }

    pub fn owned_class(&self) -> Option<&OwnedClassArgument> {
        self.received_class.as_ref().map(|class| &class.owned)
    }

    pub fn from_declaration(
        parameter: &boltffi_binding::ParamDecl<Native, OutOfRust>,
        group: &ParameterGroup,
        parameters: &impl NativeParameterSource,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let OutgoingParam::Value(plan) = parameter.payload() else {
            return super::unsupported("callback closure parameter");
        };
        let name = Name::new(parameter.name()).lower_camel()?;
        let rendered = Self::from_plan(name, plan.crossing(), group, parameters, bridge, context)?;
        match plan {
            ParamPlan::Custom { id, .. } => Ok(Self {
                signature: rendered
                    .signature
                    .with_type(type_name::type_ref(&TypeRef::Custom(*id), context)?),
                ..rendered
            }),
            _ => Ok(rendered),
        }
    }

    fn from_plan(
        name: Identifier,
        plan: &ParamPlan<Native, OutOfRust>,
        group: &ParameterGroup,
        parameters: &impl NativeParameterSource,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        match plan {
            ParamPlan::Direct { ty, .. } => Self::direct(name, ty, group, parameters, context),
            ParamPlan::Encoded { ty, codec, .. } => {
                let ParameterGroup::Value(index) = group else {
                    return broken("encoded callback parameter group");
                };
                let span = super::super::super::native::parameter_name(
                    parameters.parameter(*index).name(),
                )?;
                let reader = format!("_l${name}Reader");
                let storage = format!("_l${name}Storage");
                let writer = format!("_l${name}Writer");
                let public_type = type_name::type_ref(ty, context)?;
                let source = name.to_string();
                let size = codec
                    .write_self_value()
                    .size_with(&mut Sizer::new(
                        ValueScope::current(source.clone()),
                        context,
                    ))?
                    .into_source();
                let writes = codec
                    .write_self_value()
                    .render_with(&mut Writer::new(
                        &writer,
                        ValueScope::current(source),
                        context,
                    ))
                    .into_iter()
                    .collect::<Result<Vec<_>>>()?
                    .into_iter()
                    .map(super::super::super::codec::WriteStatement::into_source)
                    .collect::<Vec<_>>();
                let lent = Self::lent_span(
                    *index,
                    parameters,
                    &format!("{storage}.ptr"),
                    &format!("{writer}.len"),
                )?;
                Ok(Self::new(
                    name,
                    public_type,
                    vec![format!(
                        "final {reader} = _$$BoltWireDecoder(_$$BoltBufReader.fromSpan({span}.ptr, {span}.len));"
                    )],
                    codec
                        .render_with(&mut Reader::new(&reader, context))?
                        .into_source(),
                    vec![
                        format!("final {storage} = _$$BoltStoragePool.acquireStorage({size});"),
                        format!(
                            "final {writer} = _$$BoltWireEncoder(_$$BoltBufWriter.fromSpan({storage}.ptr, {storage}.len));"
                        ),
                        writes.join("\n"),
                    ],
                    vec![lent],
                )
                .released(&storage))
            }
            ParamPlan::ScalarOption { primitive } => {
                let ParameterGroup::Value(index) = group else {
                    return broken("scalar-option callback parameter group");
                };
                let parameter = parameters.parameter(*index);
                let native_name = native::parameter_name(parameter.name())?;
                let carrier = NativeType::from_c(parameter.ty())?;
                let lent = carrier.lent_option(index.position(), name.as_str());
                Ok(Self::new(
                    name,
                    type_name::primitive_type(*primitive)?.optional(),
                    Vec::new(),
                    NativeType::option_value(&native_name),
                    Vec::new(),
                    vec![lent],
                ))
            }
            ParamPlan::DirectVec { element, .. } => {
                Self::direct_vector(name, element, group, parameters, bridge, context)
            }
            ParamPlan::Handle {
                target, presence, ..
            } => Self::handle(name, target, *presence, group, parameters, context),
            _ => super::unsupported("unknown callback parameter crossing"),
        }
    }

    fn direct(
        name: Identifier,
        ty: &DirectValueType,
        group: &ParameterGroup,
        parameters: &impl NativeParameterSource,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let ParameterGroup::Value(index) = group else {
            return broken("direct callback parameter group");
        };
        let native_name =
            super::super::super::native::parameter_name(parameters.parameter(*index).name())?;
        let (entry_argument, proxy_argument) = match ty {
            DirectValueType::Primitive(_) => (native_name.to_owned(), name.to_string()),
            DirectValueType::Enum(_) => (
                format!(
                    "{}._m$fromDiscriminant({native_name})",
                    type_name::direct_value(ty, context)?
                ),
                format!("{name}.value"),
            ),
            DirectValueType::Record(_) => (
                format!(
                    "{}._m$fromStruct({native_name})",
                    type_name::direct_value(ty, context)?
                ),
                format!("{name}._m$toStruct()"),
            ),
        };
        let public_type = type_name::direct_value(ty, context)?;
        Ok(Self::new(
            name,
            public_type,
            Vec::new(),
            entry_argument,
            Vec::new(),
            vec![proxy_argument],
        ))
    }

    fn direct_vector(
        name: Identifier,
        element: &DirectVectorElementType,
        group: &ParameterGroup,
        parameters: &impl NativeParameterSource,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let ParameterGroup::DirectVectorSpan(vector) = group else {
            return broken("direct-vector callback parameter group");
        };
        let span_index = vector.span();
        let span =
            super::super::super::native::parameter_name(parameters.parameter(span_index).name())?;
        let pointer = format!("{span}.ptr");
        let public_type = type_name::direct_vector(element, context)?;
        match element {
            DirectVectorElementType::Primitive(primitive) => {
                let primitive = primitive.primitive();
                let vector = PrimitiveVector::new(primitive)?;
                let native = vector.native();
                let storage = format!("_l${name}Storage");
                let entry_argument = vector.copied_from(&pointer, &format!("{span}.len"))?;
                let populate = vector.populate(&storage, name.as_str())?;
                let lent = Self::lent_span(
                    span_index,
                    parameters,
                    &format!("{storage}.ptr"),
                    &format!("{name}.length"),
                )?;
                let proxy_setup = vec![
                    format!(
                        "final {storage} = _$$BoltStoragePool.acquireStorage($$ffi.sizeOf<{}>() * {name}.length);",
                        native.native()
                    ),
                    populate,
                ];
                Ok(Self::new(
                    name,
                    public_type,
                    Vec::new(),
                    entry_argument,
                    proxy_setup,
                    vec![lent],
                )
                .released(&storage))
            }
            DirectVectorElementType::Record(record) => {
                let public_record =
                    type_name::direct_value(&DirectValueType::Record(*record), context)?;
                let native = super::super::super::native::direct_record_struct(bridge, *record)?;
                let storage = format!("_l${name}Storage");
                let entry_argument = format!(
                    "List<{public_record}>.generate({span}.len, (_l$index) => {public_record}._m$fromStruct(({pointer}.cast<{native}>() + _l$index).ref))"
                );
                let lent = Self::lent_span(
                    span_index,
                    parameters,
                    &format!("{storage}.ptr"),
                    &format!("{name}.length"),
                )?;
                let proxy_setup = vec![
                    format!(
                        "final {storage} = _$$BoltStoragePool.acquireStorage($$ffi.sizeOf<{native}>() * {name}.length);"
                    ),
                    format!(
                        "for (var _l$index = 0; _l$index < {name}.length; _l$index++) {{ {name}[_l$index]._m$writeStruct(({storage}.ptr.cast<{native}>() + _l$index)); }}"
                    ),
                ];
                Ok(Self::new(
                    name,
                    public_type,
                    Vec::new(),
                    entry_argument,
                    proxy_setup,
                    vec![lent],
                )
                .released(&storage))
            }
        }
    }

    fn handle(
        name: Identifier,
        target: &HandleTarget,
        presence: HandlePresence,
        group: &ParameterGroup,
        parameters: &impl NativeParameterSource,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let ParameterGroup::Value(index) = group else {
            return broken("handle callback parameter group");
        };
        let native_name =
            super::super::super::native::parameter_name(parameters.parameter(*index).name())?;
        let required_type = type_name::handle(target, HandlePresence::Required, context)?;
        let public_type = type_name::handle(target, presence, context)?;
        match target {
            HandleTarget::Class(class) => {
                let declaration = context.class(*class).ok_or(Error::BrokenBridgeContract {
                    bridge: "c",
                    invariant: "missing class declaration for ownership transfer",
                })?;
                let owned = OwnedClassArgument {
                    parameter: name.clone(),
                    local: Identifier::parse(format!("_l${name}OwnedHandle"))?,
                    release: Identifier::parse(declaration.release().name().as_str())?,
                    presence,
                };
                let received = ReceivedClass {
                    carrier: native_name,
                    pending: Identifier::parse(format!("_l${name}Pending"))?,
                    wrapper: Identifier::parse(format!("_l${name}Received"))?,
                    class: required_type,
                    owned,
                };
                let mut parameter = Self::new(
                    name,
                    public_type,
                    Vec::new(),
                    received.wrapper.to_string(),
                    Vec::new(),
                    vec![received.owned.local.to_string()],
                );
                parameter.received_class = Some(received);
                Ok(parameter)
            }
            HandleTarget::Callback(_) => {
                let entry_argument = match presence {
                    HandlePresence::Required => {
                        format!("_{required_type}Bridge.wrap({native_name})")
                    }
                    HandlePresence::Nullable => format!(
                        "{native_name}.handle == 0 ? null : _{required_type}Bridge.wrap({native_name})"
                    ),
                };
                let proxy_argument = format!("_{required_type}Bridge.create({name})");
                Ok(Self::new(
                    name,
                    public_type,
                    Vec::new(),
                    entry_argument,
                    Vec::new(),
                    vec![proxy_argument],
                ))
            }
            HandleTarget::Stream(_) => super::unsupported("callback stream handle parameter"),
        }
    }

    fn new(
        name: Identifier,
        public_type: TypeFragment,
        entry_setup: Vec<String>,
        entry_argument: String,
        proxy_setup: Vec<String>,
        proxy_arguments: Vec<String>,
    ) -> Self {
        Self {
            received_class: None,
            signature: Parameter::new(name, public_type),
            entry_setup,
            entry_argument,
            proxy_setup,
            proxy_arguments,
            proxy_cleanup: Vec::new(),
        }
    }

    fn released(mut self, storage: &str) -> Self {
        self.proxy_cleanup
            .push(format!("_$$BoltStoragePool.releaseStorage({storage});"));
        self
    }

    pub fn signature(&self) -> &Parameter {
        &self.signature
    }

    fn lent_span(
        index: ParameterIndex,
        parameters: &impl NativeParameterSource,
        pointer: &str,
        length: &str,
    ) -> Result<String> {
        Ok(
            NativeType::from_c(parameters.parameter(index).ty())?.lent_span(
                index.position(),
                pointer,
                length,
            ),
        )
    }

    pub fn public_type(&self) -> &TypeFragment {
        self.signature.ty()
    }

    pub fn entry_setup(&self) -> &[String] {
        &self.entry_setup
    }

    pub fn entry_argument(&self) -> &str {
        &self.entry_argument
    }

    pub fn proxy_setup(&self) -> &[String] {
        &self.proxy_setup
    }

    pub fn proxy_arguments(&self) -> &[String] {
        &self.proxy_arguments
    }

    pub fn proxy_cleanup(&self) -> &[String] {
        &self.proxy_cleanup
    }
}

pub fn group_indices(group: &ParameterGroup) -> Result<Vec<usize>> {
    match group {
        ParameterGroup::Value(index) => Ok(vec![index.position()]),
        ParameterGroup::DirectVectorSpan(vector) => Ok(vec![vector.span().position()]),
        _ => broken("callback source parameter group"),
    }
}

fn broken<T>(invariant: &'static str) -> Result<T> {
    Err(Error::BrokenBridgeContract {
        bridge: "c",
        invariant,
    })
}
