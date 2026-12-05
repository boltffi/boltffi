use boltffi_binding::{
    CanonicalName, ClosureParameter, DirectVectorElementType, ErrorChannel, HandlePresence, Native,
    OutgoingParam, ParamPlan, Primitive, ReturnPlan, TypeRef, native,
};

use crate::{
    bridge::c::{
        CBridgeContract, ClosureParameter as CClosureParameter, ParameterGroup, Type as CBridgeType,
    },
    core::{Error, HelperId, RenderContext, Result},
};

use super::super::{
    codec::{ReadExpression, Reader, Writer},
    syntax::{Expression, Identifier, Statement, TypeFragment},
    type_name,
};
use super::{
    NativeParameter, OwnedArgument, Parameter, direct_type, direct_vector_element_type,
    lent_elements_reader,
};

pub(super) struct ClosureArgument {
    pub(super) parameter: Parameter,
    pub(super) native_parameters: Vec<NativeParameter>,
    pub(super) invocation_arguments: Vec<Expression>,
    pub ownership: OwnedArgument,
    pub(super) helper: ClosureHelper,
    pub(super) requires_wire_runtime: bool,
    pub(super) requires_copy_buffer: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct ClosureHelper {
    pub(super) id: HelperId,
    pub(super) source: Statement,
}

impl ClosureArgument {
    pub(super) fn from_declaration(
        name: Identifier,
        helper_name: Identifier,
        declaration: &ClosureParameter<Native, boltffi_binding::IntoRust>,
        c_closure: &CClosureParameter,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let c_closure = c_closure.call();
        let all_groups = c_closure.parameter_groups();
        if declaration.invoke().params().len() > all_groups.len() {
            return broken("closure source parameter count");
        }
        let (groups, return_groups) = all_groups.split_at(declaration.invoke().params().len());
        if !return_groups.is_empty() {
            return broken("closure return parameter groups");
        }

        let mut public_parameters = Vec::new();
        let mut native_parameters = vec!["nint context".to_owned()];
        let mut invocation_arguments = Vec::new();
        let mut entry_setup = Vec::new();
        let mut requires_wire_runtime = false;
        for (parameter, group) in declaration.invoke().params().iter().zip(groups) {
            let OutgoingParam::Value(plan) = parameter.payload() else {
                return super::super::unsupported("nested closure parameter");
            };
            match plan.crossing() {
                ParamPlan::Direct { ty, .. } => {
                    let ParameterGroup::Value(index) = group else {
                        return broken("direct closure parameter group");
                    };
                    let parameter_name = Identifier::escape(c_closure.parameter(*index).name())?;
                    let ty = direct_type(ty, context)?;
                    public_parameters.push(ty.clone());
                    native_parameters.push(format!(
                        "{}{} {parameter_name}",
                        if ty.to_string() == "bool" {
                            "[global::System.Runtime.InteropServices.MarshalAs(global::System.Runtime.InteropServices.UnmanagedType.I1)] "
                        } else {
                            ""
                        },
                        ty,
                    ));
                    invocation_arguments.push(parameter_name.to_string());
                }
                ParamPlan::Encoded { ty, codec, .. } => {
                    let ParameterGroup::Value(index) = group else {
                        return broken("encoded closure parameter group");
                    };
                    requires_wire_runtime = true;
                    let span = Identifier::escape(c_closure.parameter(*index).name())?;
                    let reader = Identifier::parse(format!("boltffi{span}Reader"))?;
                    let decode = codec
                        .render_with(&mut Reader::new(reader.clone(), context))
                        .map(ReadExpression::into_expression)?;
                    public_parameters.push(type_name::type_ref(ty, context)?);
                    native_parameters.push(format!("FfiSpan {span}"));
                    entry_setup.push(format!(
                        "WireReader {reader} = new WireReader({span}.ptr, {span}.len);"
                    ));
                    invocation_arguments.push(decode.to_string());
                }
                ParamPlan::DirectVec { element, .. } => {
                    let ParameterGroup::DirectVectorSpan(vector) = group else {
                        return broken("direct-vector closure parameter group");
                    };
                    requires_wire_runtime = true;
                    let span = Identifier::escape(c_closure.parameter(vector.span()).name())?;
                    let element_type = direct_vector_element_type(element, None, context)?;
                    let reader = Identifier::parse(format!("boltffi{span}Reader"))?;
                    public_parameters.push(TypeFragment::new(format!("{element_type}[]")));
                    native_parameters.push(format!("FfiSpan {span}"));
                    entry_setup.push(lent_elements_reader(&reader, &span, &element_type));
                    invocation_arguments.push(match element {
                        DirectVectorElementType::Primitive(primitive)
                            if primitive.primitive() == Primitive::Bool =>
                        {
                            format!("{reader}.ReadRawBoolArray()")
                        }
                        _ => format!("{reader}.ReadRawArray<{element_type}>()"),
                    });
                }
                _ => return super::super::unsupported("closure parameter shape"),
            }
        }

        let implementation = format!("implementation({})", invocation_arguments.join(", "));
        let (public_return, value_type, setup, value, requires_copy_buffer) =
            match declaration.invoke().returns().plan().crossing() {
                ReturnPlan::Void => (
                    None,
                    TypeFragment::void(),
                    vec![format!("{implementation};")],
                    None,
                    false,
                ),
                ReturnPlan::DirectViaReturnSlot { ty } => {
                    let ty = direct_type(ty, context)?;
                    (
                        Some(ty.clone()),
                        ty,
                        Vec::new(),
                        Some(implementation),
                        false,
                    )
                }
                ReturnPlan::EncodedViaReturnSlot { ty, codec, .. } => {
                    requires_wire_runtime = true;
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
                    (
                        Some(type_name::type_ref(ty, context)?),
                        TypeFragment::new("FfiBuf"),
                        std::iter::once(format!("var {value} = {implementation};"))
                            .chain(std::iter::once(format!(
                                "WireWriter {writer} = new WireWriter();"
                            )))
                            .chain(writes.into_iter().map(|statement| statement.to_string()))
                            .collect(),
                        Some(format!("FfiBuf.FromBytes({writer}.ToArray())")),
                        true,
                    )
                }
                _ => return super::super::unsupported("closure return shape"),
            };
        let (native_return, call) = match (
            c_closure.returns(),
            declaration.invoke().error().channel(),
        ) {
            (
                outcome @ CBridgeType::Fallible(success),
                ErrorChannel::Encoded {
                    ty: error_type,
                    codec: error_codec,
                    shape: native::BufferShape::Buffer,
                },
            ) => {
                requires_wire_runtime = true;
                let fallible = super::callback::c_type(outcome, bridge, context)?;
                let succeeded = match (value, success.as_ref()) {
                    (None, _) => "return default;".to_owned(),
                    (Some(value), CBridgeType::Bool) => {
                        format!("return new {fallible} {{ success = (byte)({value} ? 1 : 0) }};")
                    }
                    (Some(value), _) => format!("return new {fallible} {{ success = {value} }};"),
                };
                let (exception, error, failure) =
                    super::caught_error(error_type, error_codec, context, |bytes| {
                        format!("return new {fallible} {{ outcome = 1, error = {bytes} }};")
                    })?;
                let indented = |lines: &[String]| {
                    lines
                        .iter()
                        .map(|line| format!("                {line}"))
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                let mut call = format!(
                    "try\n            {{\n{}\n            }}\n            catch ({exception} {error})\n            {{\n{}\n            }}",
                    indented(
                        &setup
                            .into_iter()
                            .chain(std::iter::once(succeeded))
                            .collect::<Vec<_>>()
                    ),
                    indented(&failure),
                );
                if !matches!(error_type, TypeRef::String) {
                    call.push_str(&format!("\n            catch (global::System.Exception boltffiUnexpectedError)\n            {{\n                return new {fallible} {{ outcome = 1, error = FfiBuf.FromUnexpectedCallbackError(boltffiUnexpectedError) }};\n            }}"));
                }
                (fallible, call)
            }
            (CBridgeType::Fallible(_), _) | (_, ErrorChannel::Encoded { .. }) => {
                return broken("closure error channel does not match its C outcome");
            }
            _ => (
                value_type,
                setup
                    .into_iter()
                    .chain(value.map(|value| format!("return {value};")))
                    .collect::<Vec<_>>()
                    .join("\n            "),
            ),
        };

        let public_type = match &public_return {
            Some(return_type) => TypeFragment::new(format!(
                "global::System.Func<{}>",
                public_parameters
                    .iter()
                    .chain(std::iter::once(return_type))
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
            None if public_parameters.is_empty() => TypeFragment::new("global::System.Action"),
            None => TypeFragment::new(format!(
                "global::System.Action<{}>",
                public_parameters
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
        };
        let call_delegate = Identifier::parse(format!("{helper_name}Call"))?;
        let release_delegate = Identifier::parse(format!("{helper_name}Release"))?;
        let invoke = Identifier::parse(format!("{helper_name}Invoke"))?;
        let release = Identifier::parse(format!("{helper_name}Drop"))?;
        let handle = Identifier::parse(format!("boltffi{name}Handle"))?;
        let return_attribute = matches!(native_return.to_string().as_str(), "bool")
            .then_some("        [return: global::System.Runtime.InteropServices.MarshalAs(global::System.Runtime.InteropServices.UnmanagedType.I1)]\n")
            .unwrap_or("");
        let source = format!(
            "        [global::System.Runtime.InteropServices.UnmanagedFunctionPointer(global::System.Runtime.InteropServices.CallingConvention.Cdecl)]\n{return_attribute}        internal delegate {native_return} {call_delegate}({});\n        internal static readonly {call_delegate} {call_delegate}Instance = {invoke};\n        internal static readonly nint {call_delegate}Pointer = global::System.Runtime.InteropServices.Marshal.GetFunctionPointerForDelegate({call_delegate}Instance);\n\n        [global::System.Runtime.InteropServices.UnmanagedFunctionPointer(global::System.Runtime.InteropServices.CallingConvention.Cdecl)]\n        internal delegate void {release_delegate}(nint context);\n        internal static readonly {release_delegate} {release_delegate}Instance = {release};\n        internal static readonly nint {release_delegate}Pointer = global::System.Runtime.InteropServices.Marshal.GetFunctionPointerForDelegate({release_delegate}Instance);\n\n        private static {native_return} {invoke}({})\n        {{\n            var implementation = ({public_type})global::System.Runtime.InteropServices.GCHandle.FromIntPtr(context).Target!;\n{}            {call}\n        }}\n\n        private static void {release}(nint context)\n        {{\n            if (context != 0) global::System.Runtime.InteropServices.GCHandle.FromIntPtr(context).Free();\n        }}",
            native_parameters.join(", "),
            native_parameters.join(", "),
            entry_setup
                .iter()
                .map(|line| format!("            {line}\n"))
                .collect::<String>(),
        );
        let present = format!(
            "new FfiClosure {{ call = NativeMethods.{call_delegate}Pointer, context = {handle}.Handle, release = NativeMethods.{release_delegate}Pointer }}"
        );
        let (nullable_suffix, closure_argument) = match declaration.presence() {
            HandlePresence::Required => ("", present),
            HandlePresence::Nullable => ("?", format!("{name} is null ? default : {present}")),
        };
        Ok(Self {
            parameter: Parameter {
                name: name.clone(),
                ty: TypeFragment::new(format!("{public_type}{nullable_suffix}")),
                default: None,
            },
            native_parameters: vec![NativeParameter {
                name: Identifier::parse(format!("{name}Closure"))?,
                ty: TypeFragment::new("FfiClosure"),
                modifier: "",
                marshal_i1: false,
                marshal_bool_array: false,
                array_out: false,
                byte_array: false,
            }],
            invocation_arguments: vec![Expression::new(closure_argument)],
            ownership: OwnedArgument::Closure {
                parameter: name,
                local: handle,
                presence: declaration.presence(),
            },
            helper: ClosureHelper {
                id: HelperId::new(CanonicalName::single(helper_name.as_str())),
                source: Statement::new(source),
            },
            requires_wire_runtime,
            requires_copy_buffer,
        })
    }
}

fn broken<T>(invariant: &'static str) -> Result<T> {
    Err(Error::BrokenBridgeContract {
        bridge: "c",
        invariant,
    })
}
