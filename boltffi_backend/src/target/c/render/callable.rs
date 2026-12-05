//! Semantic sync callable rendering for the package-prefixed C facade.

use super::{prefix::PackagePrefix, surface};
use crate::{
    bridge::c,
    core::{Emitted, Error, RenderContext, Result},
    target::c::name_style::Name,
};
use boltffi_binding::{
    ErrorChannel, ExportedCallable, HandlePresence, HandleTarget, Native, ParamPlan, Primitive,
    Receive, ReturnPlan, SurfaceLower, TypeRef, native,
};

pub enum Receiver<'a> {
    None,
    Class {
        c_type: &'a str,
        receive: Receive,
    },
    Encoded {
        ty: TypeRef,
        codec: &'a boltffi_binding::ReadPlan,
        receive: Receive,
    },
    DirectValue {
        c_type: &'a str,
        receive: Receive,
    },
}

pub fn render(
    abi: &c::Function,
    callable: &ExportedCallable<Native>,
    wrapper_name: &str,
    result_stem: &str,
    receiver: Receiver<'_>,
    context: &RenderContext<Native>,
) -> Result<Emitted> {
    if callable.execution().uses_async_execution() {
        return unsupported("async callable");
    }
    let parameters = callable
        .params()
        .iter()
        .map(|parameter| {
            let name = c::Identifier::escape(Name::new(parameter.name()).member())?.to_string();
            let plan = parameter
                .payload()
                .as_value()
                .ok_or(Error::UnsupportedTarget {
                    target: "c",
                    shape: "closure callable parameter",
                })?;
            Ok((name, plan))
        })
        .collect::<Result<Vec<_>>>()?;
    let mut state = State::new(
        abi,
        context,
        parameters.iter().map(|(name, _)| name.clone()).collect(),
    );
    state.receiver(receiver)?;
    parameters
        .into_iter()
        .try_for_each(|(name, plan)| state.param(name, plan))?;
    let params = if state.params.is_empty() {
        "void".to_owned()
    } else {
        state.params.join(", ")
    };
    let args = state.args.join(", ");
    let error = callable.error().channel();
    let output = match error {
        ErrorChannel::None => {
            state.render_infallible(callable.returns().plan(), wrapper_name, &params, &args)?
        }
        ErrorChannel::Encoded { ty, codec, .. } => state.render_result(
            callable.returns().plan(),
            wrapper_name,
            result_stem,
            ty,
            codec,
        )?,
    };
    Ok(Emitted::primary(output))
}

struct State<'a> {
    abi: &'a c::Function,
    context: &'a RenderContext<'a, Native>,
    params: Vec<String>,
    /// Semantic parameter identifiers already used in the wrapper signature;
    /// generated locals must never shadow them.
    param_names: Vec<String>,
    args: Vec<String>,
    setup: Vec<String>,
    cleanup: Vec<String>,
    next: usize,
}
impl<'a> State<'a> {
    fn new(
        abi: &'a c::Function,
        context: &'a RenderContext<'a, Native>,
        param_names: Vec<String>,
    ) -> Self {
        Self {
            abi,
            context,
            params: vec![],
            param_names,
            args: vec![],
            setup: vec![],
            cleanup: vec![],
            next: 0,
        }
    }
    fn local(&mut self, stem: &str) -> String {
        loop {
            let n = format!("boltffi_{stem}_{}", self.next);
            self.next += 1;
            if !self.param_names.iter().any(|name| name == &n) {
                return n;
            }
        }
    }
    /// Allocates a wrapper local preferring the unsuffixed spelling, falling
    /// back to the numbered counter when a parameter claims it.
    fn reserved_local(&mut self, stem: &str) -> String {
        let base = format!("boltffi_{stem}");
        if !self.param_names.iter().any(|name| name == &base) {
            return base;
        }
        self.local(stem)
    }
    fn receiver(&mut self, receiver: Receiver<'_>) -> Result<()> {
        match receiver {
            Receiver::None => {}
            Receiver::Class { c_type, receive } => {
                let q = if receive == Receive::ByRef {
                    "const "
                } else {
                    ""
                };
                self.params.push(format!("{q}{c_type} *receiver"));
                self.param_names.push("receiver".to_owned());
                self.args.push("receiver->_boltffi_handle".into());
                if receive == Receive::ByValue {
                    self.cleanup
                        .push("receiver->_boltffi_handle = 0;".to_owned());
                }
            }
            Receiver::Encoded { ty, codec, receive } => {
                if receive == Receive::ByMutRef {
                    return self.mutable_encoded(
                        "receiver",
                        &ty,
                        &codec.write_self_value(),
                        <Native as SurfaceLower>::received_encoded_shape(receive),
                    );
                }
                let c_type = surface::value_type(&ty, self.context, surface::ValueUse::Param)?;
                self.params.push(format!("const {c_type} *receiver"));
                self.param_names.push("receiver".to_owned());
                let (pointer, length) = self.pack_encoded(
                    "(*receiver)",
                    &codec.write_self_value(),
                    surface::ValueUse::Param,
                )?;
                self.args.push(Self::span(&pointer, &length));
            }
            Receiver::DirectValue { c_type, receive } => match receive {
                Receive::ByRef => {
                    self.params.push(format!("const {c_type} *receiver"));
                    self.param_names.push("receiver".to_owned());
                    self.args.push("*receiver".into())
                }
                Receive::ByValue => {
                    self.params.push(format!("{c_type} receiver"));
                    self.param_names.push("receiver".to_owned());
                    self.args.push("receiver".into())
                }
                Receive::ByMutRef => {
                    self.params.push(format!("{c_type} *receiver"));
                    self.param_names.push("receiver".to_owned());
                    self.args.push("receiver".to_owned());
                }
            },
        }
        Ok(())
    }
    fn param(
        &mut self,
        name: String,
        plan: &ParamPlan<Native, boltffi_binding::IntoRust>,
    ) -> Result<()> {
        match plan {
            ParamPlan::Direct { ty, receive } => {
                let c = surface::direct_value_type(ty, self.context)?;
                match (ty, receive) {
                    (boltffi_binding::DirectValueType::Record(_), Receive::ByRef) => {
                        self.params.push(format!("const {c} *{name}"));
                        self.args.push(name)
                    }
                    (_, Receive::ByMutRef) => {
                        self.params.push(format!("{c} *{name}"));
                        self.args.push(name);
                    }
                    _ => {
                        self.params.push(format!("{c} {name}"));
                        self.args.push(name)
                    }
                }
            }
            ParamPlan::Encoded {
                ty,
                codec,
                receive,
                shape,
            } => {
                if *receive == Receive::ByMutRef {
                    return self.mutable_encoded(&name, ty, codec, *shape);
                }
                let c_type = surface::value_type(ty, self.context, surface::ValueUse::Param)?;
                let borrowed_record =
                    *receive == Receive::ByRef && matches!(ty, TypeRef::Record(_));
                let value = if borrowed_record {
                    self.params.push(format!("const {c_type} *{name}"));
                    format!("(*{name})")
                } else {
                    self.params.push(format!("{c_type} {name}"));
                    name
                };
                let (pointer, length) =
                    self.pack_encoded(&value, codec, surface::ValueUse::Param)?;
                self.args.push(Self::span(&pointer, &length));
            }
            ParamPlan::ScalarOption { primitive } => {
                let c = surface::value_type(
                    &TypeRef::Optional(Box::new(TypeRef::Primitive(*primitive))),
                    self.context,
                    surface::ValueUse::Param,
                )?;
                self.params.push(format!("{c} {name}"));
                self.pack_scalar_option(&name, *primitive)?;
            }
            ParamPlan::DirectVec {
                element,
                receive,
                shape,
            } => {
                let mutable = *receive == Receive::ByMutRef;
                let use_ = if mutable {
                    surface::ValueUse::ParamMut
                } else {
                    surface::ValueUse::Param
                };
                let c = surface::direct_vector_type(element, self.context, use_)?;
                self.params.push(format!("{c} {name}"));
                let count = format!("{name}.len");
                match shape {
                    native::BufferShape::Span => self
                        .args
                        .push(Self::span(&format!("(const uint8_t *){name}.ptr"), &count)),
                    native::BufferShape::SpanMut => self
                        .args
                        .push(Self::span_mut(&format!("(uint8_t *){name}.ptr"), &count)),
                    _ => return unsupported("direct-vector parameter shape"),
                }
            }
            ParamPlan::Handle {
                target: HandleTarget::Callback(id),
                receive,
                presence,
                ..
            } => {
                let c_type = super::callback::handle_type_name(*id, self.context)?;
                let qualifier = if *receive == Receive::ByValue {
                    ""
                } else {
                    "const "
                };
                self.params.push(format!("{qualifier}{c_type} *{name}"));
                self.args.push(if *presence == HandlePresence::Nullable {
                    format!("{name} == NULL ? (BoltFFICallbackHandle){{0}} : {name}->raw")
                } else {
                    format!("{name}->raw")
                });
                if *receive == Receive::ByValue {
                    self.cleanup.push(format!(
                        "if ({name} != NULL) memset(&{name}->raw, 0, sizeof({name}->raw));"
                    ));
                }
            }
            ParamPlan::Handle {
                target: HandleTarget::Class(id),
                receive,
                presence,
                ..
            } => {
                let class = self.context.class(*id).ok_or(Error::BrokenBridgeContract {
                    bridge: "c",
                    invariant: "missing class parameter",
                })?;
                let c = PackagePrefix::from_context(self.context).type_name(class.name());
                let nullable = *presence == HandlePresence::Nullable;
                if nullable {
                    self.args
                        .push(format!("{name} == NULL ? 0 : {name}->_boltffi_handle"));
                } else {
                    self.args.push(format!("{name}->_boltffi_handle"));
                }
                if *receive == Receive::ByValue {
                    self.params.push(format!("{c} *{name}"));
                    self.cleanup.push(if nullable {
                        format!("    if ({name} != NULL) {name}->_boltffi_handle = 0;")
                    } else {
                        format!("    {name}->_boltffi_handle = 0;")
                    });
                } else {
                    self.params.push(format!("const {c} *{name}"));
                }
            }
            ParamPlan::Custom { id, .. } => {
                let c = surface::value_type(
                    &TypeRef::Custom(*id),
                    self.context,
                    surface::ValueUse::Param,
                )?;
                self.params.push(format!("{c} {name}"));
                self.args.push(name);
            }
            _ => return unsupported("callable parameter plan"),
        }
        Ok(())
    }
    fn mutable_encoded(
        &mut self,
        name: &str,
        ty: &TypeRef,
        codec: &boltffi_binding::WritePlan,
        shape: native::BufferShape,
    ) -> Result<()> {
        match shape {
            native::BufferShape::SpanMut => {
                let slice = surface::direct_vector_type(
                    &boltffi_binding::DirectVectorElementType::Primitive(
                        boltffi_binding::DirectVectorPrimitive::writable_bytes(),
                    ),
                    self.context,
                    surface::ValueUse::ParamMut,
                )?;
                self.params.push(format!("{slice} {name}"));
                self.args.push(Self::span_mut(
                    &format!("(uint8_t *){name}.ptr"),
                    &format!("{name}.len"),
                ));
                return Ok(());
            }
            native::BufferShape::Writeback => {}
            _ => return unsupported("mutable encoded parameter shape"),
        }
        let owned_type = surface::value_type(ty, self.context, surface::ValueUse::Return)?;
        self.params.push(format!("{owned_type} *{name}"));
        let (pointer, length) =
            self.pack_encoded(&format!("(*{name})"), codec, surface::ValueUse::Return)?;
        let writeback = self.local("writeback");
        let raw = format!("{writeback}.output");
        let updated = self.local("updated");
        let reader_name = self.local("reader");
        self.setup.push(format!(
            "FfiWriteback {writeback} = boltffi_writeback({pointer}, {length});"
        ));
        self.args.push(format!("&{writeback}"));
        let mut reader =
            crate::target::c::codec::read::Reader::new(self.context, format!("&{reader_name}"));
        let decode = reader.decode(&codec.read_plan(), &updated)?;
        let free_original = surface::free_owned(ty, &format!("(*{name})"), self.context)?;
        let free_updated = surface::free_owned(ty, &updated, self.context)?;
        self.cleanup.push(format!(
            "{owned_type} {updated} = {{0}};\n\
            BoltFFICWireReader {reader_name} = {{{raw}.ptr, {raw}.len, 0, true}};\n\
            {{\n{decode}\n}}\n\
            if ({reader_name}.ok && {reader_name}.offset == {reader_name}.len) {{\n\
                {free_original}\n*{name} = {updated};\n\
            }} else {{\n{free_updated}\n}}\nboltffi_free_buf({raw});"
        ));
        Ok(())
    }
    fn span_mut(pointer: &str, length: &str) -> String {
        format!("boltffi_span_mut({pointer}, {length})")
    }

    fn span(pointer: &str, length: &str) -> String {
        format!("boltffi_span({pointer}, {length})")
    }

    fn pack_encoded(
        &mut self,
        value: &str,
        codec: &boltffi_binding::WritePlan,
        usage: surface::ValueUse,
    ) -> Result<(String, String)> {
        if matches!(
            codec.root().owned_wire_encoding(),
            boltffi_binding::OwnedWireEncoding::Utf8String
                | boltffi_binding::OwnedWireEncoding::RawBytes
        ) {
            return Ok((
                format!("(const uint8_t *)({value}).ptr"),
                format!("({value}).len"),
            ));
        }
        let size = self.local("size");
        let buffer = self.local("buffer");
        let writer_name = self.local("writer");
        let mut sizer = crate::target::c::codec::size::Sizer::new(self.context, value, usage);
        let size_statements = sizer.measure(codec, &size)?;
        let mut writer = crate::target::c::codec::write::Writer::new(
            self.context,
            format!("&{writer_name}"),
            value,
            usage,
        );
        let encode = writer.encode(codec)?;
        self.setup.push(format!(
            "uintptr_t {size} = 0;\n{{\n{size_statements}\n}}\n\
             FfiBuf_u8 {buffer} = boltffi_buf_with_len({size});\n\
             BoltFFICWireWriter {writer_name} = {{{buffer}.ptr, {buffer}.len, 0, true}};\n\
             {{\n{encode}\n}}"
        ));
        self.cleanup.push(format!("boltffi_free_buf({buffer});"));
        Ok((format!("{buffer}.ptr"), format!("{buffer}.len")))
    }
    fn pack_scalar_option(&mut self, name: &str, primitive: Primitive) -> Result<()> {
        let carrier = c::TypeFragment::anonymous(&c::Type::option(primitive)?)?;
        let option = self.local("option");
        self.setup.push(format!(
            "    {carrier} {option}; memset(&{option},0,sizeof({option})); if ({name}.has_value) {{ {option}.is_some = true; {option}.value = {name}.value; }}"
        ));
        self.args.push(option);
        Ok(())
    }
    fn render_infallible(
        &mut self,
        plan: &ReturnPlan<Native, boltffi_binding::OutOfRust>,
        name: &str,
        params: &str,
        args: &str,
    ) -> Result<String> {
        let semantic = return_type(plan, self.context)?;
        let mut b = format!("static inline {semantic} {name}({params}) {{\n");
        for l in &self.setup {
            b.push_str(l);
            b.push('\n')
        }
        match plan {
            ReturnPlan::Void => {
                b.push_str(&format!("    {}({args});\n", self.abi.name()));
                for l in &self.cleanup {
                    b.push_str(l);
                    b.push('\n')
                }
            }
            ReturnPlan::DirectViaReturnSlot { .. } | ReturnPlan::Custom { .. } => {
                let result = self.reserved_local("result");
                b.push_str(&format!(
                    "    {semantic} {result} = {}({args});\n",
                    self.abi.name()
                ));
                for l in &self.cleanup {
                    b.push_str(l);
                    b.push('\n')
                }
                b.push_str(&format!("    return {result};\n"))
            }
            ReturnPlan::HandleViaReturnSlot { carrier, .. } => {
                let result = self.reserved_local("result");
                let field = match carrier {
                    native::HandleCarrier::U64 | native::HandleCarrier::USize => "_boltffi_handle",
                    native::HandleCarrier::CallbackHandle => "raw",
                };
                b.push_str(&format!(
                    "    {semantic} {result}; {result}.{field} = {}({args});\n",
                    self.abi.name()
                ));
                for l in &self.cleanup {
                    b.push_str(l);
                    b.push('\n')
                }
                b.push_str(&format!("    return {result};\n"))
            }
            ReturnPlan::EncodedViaReturnSlot { ty, codec, .. } => {
                let raw = self.reserved_local("raw");
                let result = self.reserved_local("result");
                b.push_str(&format!(
                    "    FfiBuf_u8 {raw} = {}({args});\n",
                    self.abi.name()
                ));
                for l in &self.cleanup {
                    b.push_str(l);
                    b.push('\n')
                }
                b.push_str(&self.decode_owned(ty, codec, &raw, &result, true)?);
                b.push_str(&format!("    return {result};\n"))
            }
            ReturnPlan::ScalarOptionViaReturnSlot {
                primitive: scalar,
                enum_target,
            } => {
                let carrier = c::TypeFragment::anonymous(&c::Type::option(*scalar)?)?;
                let raw = self.reserved_local("raw");
                let result = self.reserved_local("result");
                b.push_str(&format!(
                    "    {carrier} {raw} = {}({args});\n",
                    self.abi.name()
                ));
                for l in &self.cleanup {
                    b.push_str(l);
                    b.push('\n');
                }
                b.push_str(&format!("    {semantic} {result};\n"));
                b.push_str(&self.decode_success(
                    &ReturnPlan::ScalarOptionViaReturnSlot {
                        primitive: *scalar,
                        enum_target: enum_target.clone(),
                    },
                    &raw,
                    &result,
                )?);
                b.push_str(&format!("    return {result};\n"));
            }
            ReturnPlan::DirectVecViaReturnSlot { .. } => {
                let raw = self.reserved_local("raw");
                let result = self.reserved_local("result");
                b.push_str(&format!(
                    "    FfiBuf_u8 {raw} = {}({args});\n",
                    self.abi.name()
                ));
                for l in &self.cleanup {
                    b.push_str(l);
                    b.push('\n')
                }
                b.push_str(&format!("    {semantic} {result};\n"));
                b.push_str(&self.decode_success(plan, &raw, &result)?);
                b.push_str(&format!("    return {result};\n"));
            }
            _ => return unsupported("callable return plan"),
        }
        b.push_str("}\n");
        Ok(b)
    }
    fn render_result(
        &mut self,
        plan: &ReturnPlan<Native, boltffi_binding::OutOfRust>,
        name: &str,
        stem: &str,
        error_type: &TypeRef,
        error_codec: &boltffi_binding::ReadPlan,
    ) -> Result<String> {
        let params = if self.params.is_empty() {
            "void".to_owned()
        } else {
            self.params.join(", ")
        };
        let args = self.args.join(", ");
        let ok = return_type(plan, self.context)?;
        let error_c_type =
            surface::value_type(error_type, self.context, surface::ValueUse::Return)?;
        let result_ty = format!("{stem}Result");
        let outcome_ty = c::TypeFragment::anonymous(self.abi.returns())?;
        let fallible = self.reserved_local("fallible");
        let result = self.reserved_local("result");
        let success_field = match plan {
            ReturnPlan::Void => String::new(),
            _ => format!("{ok} value;"),
        };
        let mut b = format!(
            "typedef struct {{ bool ok; union {{ {success_field} {error_c_type} error; }} data; }} {result_ty};\nstatic inline {result_ty} {name}({params}) {{\n"
        );
        for l in &self.setup {
            b.push_str(l);
            b.push('\n')
        }
        b.push_str(&format!(
            "    {outcome_ty} {fallible} = {}({args});\n",
            self.abi.name()
        ));
        for l in &self.cleanup {
            b.push_str(l);
            b.push('\n')
        }
        b.push_str(&format!("    {result_ty} {result}; memset(&{result},0,sizeof({result}));\n    if ({fallible}.outcome == 0) {{ {result}.ok=true;\n"));
        b.push_str(&self.decode_success(
            plan,
            &format!("{fallible}.success"),
            &format!("{result}.data.value"),
        )?);
        b.push_str(&format!(
            "        return {result};\n    }}\n    {result}.ok=false;\n    if ({fallible}.outcome != 1) {{ boltffi_free_buf({fallible}.error); return {result}; }}\n"
        ));
        b.push_str(&self.decode_owned(
            error_type,
            error_codec,
            &format!("{fallible}.error"),
            &format!("{result}.data.error"),
            false,
        )?);
        b.push_str(&format!("    return {result};\n}}\n"));
        let free_success = free_success_stmt(plan, "value", self.context)?;
        let free_error = surface::free_owned(error_type, "value->data.error", self.context)?;
        b.push_str(&format!("static inline void {name}_result_free({result_ty} *value) {{ if (value == NULL) return; if (value->ok) {{ {free_success} }} else {{ {free_error} }} memset(value,0,sizeof(*value)); }}\n"));
        Ok(b)
    }
    fn decode_success(
        &mut self,
        plan: &ReturnPlan<Native, boltffi_binding::OutOfRust>,
        raw: &str,
        out: &str,
    ) -> Result<String> {
        match plan {
            ReturnPlan::Void => Ok(String::new()),
            ReturnPlan::DirectViaReturnSlot { .. } | ReturnPlan::Custom { .. } => {
                Ok(format!("        {out}={raw};\n"))
            }
            ReturnPlan::HandleViaReturnSlot { carrier, .. } => {
                let field = match carrier {
                    native::HandleCarrier::U64 | native::HandleCarrier::USize => "_boltffi_handle",
                    native::HandleCarrier::CallbackHandle => "raw",
                };
                Ok(format!("        {out}.{field}={raw};\n"))
            }
            ReturnPlan::EncodedViaReturnSlot { ty, codec, .. } => {
                self.decode_owned(ty, codec, raw, out, false)
            }
            ReturnPlan::ScalarOptionViaReturnSlot { enum_target, .. } => {
                let value = match enum_target {
                    Some(target) => format!(
                        "({}){raw}.value",
                        surface::value_type(target, self.context, surface::ValueUse::Return)?
                    ),
                    None => format!("{raw}.value"),
                };
                Ok(format!(
                    "        memset(&{out},0,sizeof({out})); if ({raw}.is_some) {{ {out}.has_value=true; {out}.value={value}; }}\n"
                ))
            }
            ReturnPlan::DirectVecViaReturnSlot { element } => {
                let elem = surface::direct_vector_element_type(element, self.context)?;
                Ok(format!(
                    "    memset(&{out},0,sizeof({out}));\n\
                    if ({raw}.len != 0 && {raw}.len % sizeof({elem}) == 0) {{\n\
                        {out}.ptr = ({elem} *)malloc({raw}.len);\n\
                        if ({out}.ptr != NULL) {{\n\
                            memcpy({out}.ptr, {raw}.ptr, {raw}.len);\n\
                            {out}.len = {raw}.len / sizeof({elem});\n\
                        }}\n}}\nboltffi_free_buf({raw});\n"
                ))
            }
            _ => unsupported("fallible success decode"),
        }
    }
    fn decode_owned(
        &mut self,
        ty: &TypeRef,
        codec: &boltffi_binding::ReadPlan,
        raw: &str,
        destination: &str,
        declare: bool,
    ) -> Result<String> {
        let value_type = surface::value_type(ty, self.context, surface::ValueUse::Return)?;
        let declaration = if declare {
            format!("{value_type} {destination};")
        } else {
            String::new()
        };
        let reader_name = self.local("reader");
        let mut reader =
            crate::target::c::codec::read::Reader::new(self.context, format!("&{reader_name}"));
        let decode = reader.decode(codec, destination)?;
        let free = surface::free_owned(ty, destination, self.context)?;
        Ok(format!(
            "{declaration}\nmemset(&{destination}, 0, sizeof({destination}));\n\
         BoltFFICWireReader {reader_name} = {{{raw}.ptr, {raw}.len, 0, true}};\n\
         {{\n{decode}\n}}\n\
         if (!{reader_name}.ok || {reader_name}.offset != {reader_name}.len) {{\n\
         {free}\nmemset(&{destination}, 0, sizeof({destination}));\n}}\n\
         boltffi_free_buf({raw});\n"
        ))
    }
}

fn return_type(
    plan: &ReturnPlan<Native, boltffi_binding::OutOfRust>,
    context: &RenderContext<Native>,
) -> Result<String> {
    match plan {
        ReturnPlan::Void => Ok("void".into()),
        ReturnPlan::DirectViaReturnSlot { ty } => surface::direct_value_type(ty, context),
        ReturnPlan::Custom { id, .. } => {
            surface::value_type(&TypeRef::Custom(*id), context, surface::ValueUse::Return)
        }
        ReturnPlan::EncodedViaReturnSlot { ty, .. } => {
            surface::value_type(ty, context, surface::ValueUse::Return)
        }
        ReturnPlan::HandleViaReturnSlot {
            target: HandleTarget::Class(id),
            ..
        } => {
            let c = context.class(*id).ok_or(Error::BrokenBridgeContract {
                bridge: "c",
                invariant: "missing returned class",
            })?;
            Ok(PackagePrefix::from_context(context).type_name(c.name()))
        }
        ReturnPlan::HandleViaReturnSlot {
            target: HandleTarget::Callback(id),
            ..
        } => super::callback::handle_type_name(*id, context),
        ReturnPlan::ScalarOptionViaReturnSlot {
            primitive,
            enum_target,
        } => surface::value_type(
            &TypeRef::Optional(Box::new(
                enum_target
                    .clone()
                    .unwrap_or(TypeRef::Primitive(*primitive)),
            )),
            context,
            surface::ValueUse::Return,
        ),
        ReturnPlan::DirectVecViaReturnSlot { element } => {
            surface::direct_vector_type(element, context, surface::ValueUse::Return)
        }
        _ => unsupported("semantic return type"),
    }
}
fn free_success_stmt(
    plan: &ReturnPlan<Native, boltffi_binding::OutOfRust>,
    field: &str,
    context: &RenderContext<Native>,
) -> Result<String> {
    match plan {
        ReturnPlan::EncodedViaReturnSlot { ty, .. } => {
            surface::free_owned(ty, &format!("value->data.{field}"), context)
        }
        ReturnPlan::HandleViaReturnSlot {
            target: HandleTarget::Class(id),
            ..
        } => {
            let class = context.class(*id).expect("class");
            Ok(format!(
                "if (value->data.{field}._boltffi_handle) {}(value->data.{field}._boltffi_handle);",
                class.release().name().as_str()
            ))
        }
        ReturnPlan::HandleViaReturnSlot {
            target: HandleTarget::Callback(id),
            ..
        } => {
            let callback = context.callback(*id).ok_or(Error::BrokenBridgeContract {
                bridge: "c",
                invariant: "missing returned callback",
            })?;
            let free = PackagePrefix::from_context(context)
                .member(&format!("{}_free", Name::new(callback.name()).member()));
            Ok(format!("{free}(&value->data.{field});"))
        }
        ReturnPlan::DirectVecViaReturnSlot { .. } => {
            Ok(format!("free((void *)value->data.{field}.ptr);"))
        }
        ReturnPlan::Void
        | ReturnPlan::DirectViaReturnSlot { .. }
        | ReturnPlan::ScalarOptionViaReturnSlot { .. } => Ok(String::new()),
        _ => unsupported("result success free"),
    }
}
fn unsupported<T>(shape: &'static str) -> Result<T> {
    Err(Error::UnsupportedTarget { target: "c", shape })
}
