use super::*;

struct Boundary {
    dart_type: String,
    ty: TypeRef,
}

pub(super) fn web_default(
    ty: &TypeRef,
    value: &DefaultValue,
    context: &RenderContext<Wasm32>,
) -> Result<crate::target::dart::default_value::DefaultExpression> {
    use crate::core::default_value::{Field, Representation};
    use crate::target::dart::{
        default_value::DefaultExpression,
        syntax::{Expression, Literal},
    };
    match ty {
        TypeRef::Optional(inner) if !matches!(value, DefaultValue::Null) => {
            return match web_default(inner, value, context)? {
                value @ DefaultExpression::Constant(_) => Ok(value),
                _ => Err(unsupported("optional constructed default")),
            };
        }
        TypeRef::Custom(id) => {
            return match Representation::resolve(*id, context)? {
                Representation::Transparent(ty) => web_default(ty, value, context),
                Representation::Record(record) => {
                    let ty = match record.field() {
                        Field::Direct(field) => TypeRef::Primitive(field.ty().primitive()),
                        Field::Encoded(field) => field.ty().clone(),
                    };
                    let value = match web_default(&ty, value, context)? {
                        DefaultExpression::Constant(value) => value.to_string(),
                        DefaultExpression::Runtime(value) => value.to_string(),
                    };
                    Ok(DefaultExpression::Runtime(Expression::new(format!(
                        "{}({}: {value})",
                        Name::new(record.name()).dart_type_name(),
                        field_dart_name(record.field().key())
                    ))))
                }
            };
        }
        _ => {}
    }
    if let (TypeRef::Builtin(boltffi_binding::BuiltinType::Uuid), DefaultValue::String(value)) =
        (ty, value)
    {
        let uuid = crate::core::default_value::UuidLiteral::parse(value)
            .ok_or_else(|| unsupported("invalid UUID default"))?;
        let hex = format!("{:016x}{:016x}", uuid.high_bits(), uuid.low_bits());
        let text = format!(
            "{}-{}-{}-{}-{}",
            &hex[..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..]
        );
        return Ok(DefaultExpression::Constant(Literal::new(format!(
            "const $$BoltUUIDValue._text('{text}')"
        ))));
    }
    if let DefaultValue::Integer(value) = value
        && (value.get() < -9007199254740991 || value.get() > 9007199254740991)
    {
        return Err(unsupported(
            "integer default outside the exact web integer range",
        ));
    }
    DefaultExpression::render(ty, value, context).map_err(|error| match error {
        Error::UnsupportedTarget { shape, .. } => unsupported(shape),
        error => error,
    })
}

pub(super) fn direct_primitive(ty: &DirectValueType) -> Result<TypeRef> {
    match ty {
        DirectValueType::Primitive(primitive) => Ok(TypeRef::Primitive(*primitive)),
        DirectValueType::Record(id) => Ok(TypeRef::Record(*id)),
        DirectValueType::Enum(id) => Ok(TypeRef::Enum(*id)),
    }
}

fn direct_vector_type(element: &DirectVectorElementType) -> Result<TypeRef> {
    let ty = match element {
        DirectVectorElementType::Primitive(primitive) => TypeRef::Primitive(primitive.primitive()),
        DirectVectorElementType::Record(id) => TypeRef::Record(*id),
    };
    Ok(TypeRef::Sequence(Box::new(ty)))
}

fn boundary_for(crossing: &Crossing<Wasm32>, context: &RenderContext<Wasm32>) -> Result<Boundary> {
    let ty = match crossing {
        Crossing::Direct(ty) => direct_primitive(ty)?,
        Crossing::Encoded(encoded) => encoded.ty().clone(),
        Crossing::Handle {
            target, presence, ..
        } => apply_handle_presence(handle_type_ref(target)?, *presence),
        Crossing::ScalarOption { primitive, .. } => {
            TypeRef::Optional(Box::new(TypeRef::Primitive(*primitive)))
        }
        Crossing::DirectVec { element, .. } => direct_vector_type(element)?,
        Crossing::Custom { id, .. } => TypeRef::Custom(*id),
        Crossing::Closure(_) => return Err(unsupported("closure return")),
    };
    Ok(Boundary {
        dart_type: interop::dart_type(&ty, context)?,
        ty,
    })
}

fn handle_type_ref(target: &boltffi_binding::HandleTarget) -> Result<TypeRef> {
    match target {
        boltffi_binding::HandleTarget::Class(id) => Ok(TypeRef::Class(*id)),
        boltffi_binding::HandleTarget::Callback(id) => Ok(TypeRef::Callback(*id)),
        boltffi_binding::HandleTarget::Stream(_) => Err(unsupported("stream handle")),
    }
}

fn apply_handle_presence(ty: TypeRef, presence: HandlePresence) -> TypeRef {
    match presence {
        HandlePresence::Nullable => TypeRef::Optional(Box::new(ty)),
        _ => ty,
    }
}

pub(super) struct ParamInfo {
    pub(super) name: String,
    pub(super) default: Option<String>,
    pub(super) setup: Option<String>,
    pub(super) writeback: Option<String>,
    pub(super) dart_type: String,
    pub(super) js_call_expr: String,
    pub(super) value_ty: Option<TypeRef>,
}

pub(super) struct CallSignature {
    pub(super) cancellation_name: String,
    pub(super) params: Vec<ParamInfo>,
    pub(super) return_dart_type: String,
    pub(super) return_ty: Option<TypeRef>,
    pub(super) error_ty: Option<TypeRef>,
    pub(super) asynchronous: bool,
}

impl CallSignature {
    pub(super) fn parameter_declarations(&self, cancellation: bool) -> String {
        let positional = self
            .params
            .iter()
            .position(|p| p.default.is_some())
            .unwrap_or(self.params.len());
        let mut parts = self.params[..positional]
            .iter()
            .map(|p| format!("{} {}", p.dart_type, p.name))
            .collect::<Vec<_>>();
        let mut named = self.params[positional..]
            .iter()
            .map(|p| match &p.default {
                Some(value) => format!("{} {} = {value}", p.dart_type, p.name),
                None => format!("required {} {}", p.dart_type, p.name),
            })
            .collect::<Vec<_>>();
        if cancellation {
            named.push(format!(
                "$$BoltCancellationToken? {}",
                self.cancellation_name
            ));
        }
        if !named.is_empty() {
            parts.push(format!("{{ {} }}", named.join(", ")));
        }
        parts.join(", ")
    }

    pub(super) fn dart_params_decl(&self) -> String {
        self.parameter_declarations(false)
    }

    pub(super) fn call_body(&self, body: &str) -> String {
        let setup = self
            .params
            .iter()
            .filter_map(|p| p.setup.as_deref())
            .collect::<Vec<_>>()
            .join("\n");
        let writeback = self
            .params
            .iter()
            .filter_map(|p| p.writeback.as_deref())
            .collect::<Vec<_>>()
            .join("\n");
        if writeback.is_empty() {
            return format!("{setup}\n{body}");
        }
        format!("{setup}\ntry {{\n{body}\n}} finally {{\n{writeback}\n}}")
    }

    pub(super) fn invoke(
        &self,
        direct: &str,
        reference: &str,
        receiver: &str,
        arguments: &str,
        context: &RenderContext<Wasm32>,
    ) -> Result<String> {
        if !self.asynchronous && self.error_ty.is_none() {
            return Ok(direct.to_owned());
        }
        let decoder = match &self.error_ty {
            None => "null".to_owned(),
            Some(ty) => {
                let exception = error_exception_type(ty, context)?;
                let name = if matches!(ty, TypeRef::String) { "Error".to_owned() } else { format!("{exception}Exception") };
                let property = if matches!(ty, TypeRef::String) { "message" } else { "value" };
                let value = interop::from_js(&format!("error.getProperty('{property}'.toJS)"), ty, context)?;
                let value = if matches!(ty, TypeRef::String) { format!("$$BoltException({value})") } else { value };
                format!("(error) => (error.getProperty('name'.toJS) as JSString?).toDart == '{name}' ? {value} : error")
            }
        }.replace("as JSString?).toDart", "as JSString?)?.toDart");
        let result = if self.asynchronous {
            format!("await _boltffiCaptureAsync({direct} as JSPromise<JSAny?>).toDart")
        } else {
            format!("_boltffiCapture({reference}, {receiver}, <JSAny?>[{arguments}].toJS)")
        };
        let decoded = format!("_boltffiUnwrap({result}, {decoder})");
        if self.asynchronous && self.error_ty.is_none() {
            return Ok(format!(
                "{} == null ? await ({direct} as JSPromise<JSAny?>).toDart : {decoded}",
                self.cancellation_name
            ));
        }
        Ok(decoded)
    }

    pub(super) fn dart_arguments(&self, arguments: &[String]) -> String {
        let positional = self
            .params
            .iter()
            .position(|p| p.default.is_some())
            .unwrap_or(self.params.len());
        arguments
            .iter()
            .enumerate()
            .map(|(i, value)| {
                if i < positional {
                    value.clone()
                } else {
                    format!("{}: {value}", self.params[i].name)
                }
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub(super) fn js_call_arguments(&self) -> String {
        self.params
            .iter()
            .map(|param| param.js_call_expr.clone())
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub(super) fn dart_return_signature(&self) -> String {
        if self.asynchronous {
            format!("Future<{}>", self.return_dart_type)
        } else {
            self.return_dart_type.clone()
        }
    }

    pub(super) fn decode_return(
        &self,
        raw_expr: &str,
        context: &RenderContext<Wasm32>,
    ) -> Result<String> {
        match &self.return_ty {
            None => Ok(String::new()),
            Some(ty) => interop::from_js(raw_expr, ty, context),
        }
    }

    pub(super) fn encode_return(
        &self,
        dart_expr: &str,
        context: &RenderContext<Wasm32>,
    ) -> Result<String> {
        match &self.return_ty {
            None => Ok(String::new()),
            Some(ty) => interop::to_js(dart_expr, ty, context),
        }
    }

    pub(super) fn dart_params_decl_with_cancellation(&self) -> String {
        self.parameter_declarations(self.asynchronous)
    }

    // Options remain absent for calls without cancellation.
    pub(super) fn js_call_arguments_with_cancellation(&self) -> String {
        let arguments = self.js_call_arguments();
        if !self.asynchronous {
            return arguments;
        }
        if arguments.is_empty() {
            format!("_boltffiCancellationOptions({})", self.cancellation_name)
        } else {
            format!(
                "{arguments}, _boltffiCancellationOptions({})",
                self.cancellation_name
            )
        }
    }

    pub(super) fn wrap_cancellable_async_call(&self, body_statement: &str) -> String {
        format!(
            "if ({}?.isCancelled ?? false) {{\n    throw const $$BoltCancelledException();\n  }}\n  {body_statement}",
            self.cancellation_name
        )
    }
}
fn apply_parameter_default(
    info: &mut ParamInfo,
    value: Option<&DefaultValue>,
    context: &RenderContext<Wasm32>,
) -> Result<()> {
    if let (Some(value), Some(ty)) = (value, info.value_ty.as_ref()) {
        use crate::target::dart::default_value::DefaultExpression;
        match web_default(ty, value, context)? {
            DefaultExpression::Constant(value) => info.default = Some(value.to_string()),
            DefaultExpression::Runtime(value) => {
                if !info.dart_type.ends_with('?') {
                    info.dart_type.push('?');
                }
                info.default = Some("null".to_owned());
                info.setup = Some(format!("{} ??= {value};", info.name));
            }
        }
    }
    Ok(())
}

pub(super) fn call_signature(
    callable: &Signature<Wasm32>,
    context: &RenderContext<Wasm32>,
) -> Result<CallSignature> {
    let rust_body = callable.body() == Body::Rust;
    let error_ty = match callable.error().map(Encoded::ty) {
        None => None,
        Some(ty) if rust_body => Some(ty.clone()),
        Some(ty @ (TypeRef::String | TypeRef::Record(_) | TypeRef::Enum(_))) => Some(ty.clone()),
        Some(_) => return Err(unsupported("callback method error channel")),
    };
    let mut params = Vec::new();

    for (index, param) in callable.params().iter().enumerate() {
        let dart_name = Name::new(param.name()).dart_identifier();
        match param.crossing() {
            Crossing::Closure(closure) if rust_body => {
                params.push(closure_param_info(closure, &dart_name, context)?);
            }
            Crossing::Closure(_) => {
                return Err(unsupported("closure parameter on a callback/closure body"));
            }
            crossing => {
                let boundary = boundary_for(crossing, context)?;
                let js_call_expr = interop::to_js(&dart_name, &boundary.ty, context)?;
                params.push(ParamInfo {
                    name: dart_name.clone(),
                    default: None,
                    setup: None,
                    writeback: None,
                    dart_type: boundary.dart_type,
                    js_call_expr,
                    value_ty: Some(boundary.ty),
                });
            }
        }
        let info = params.last_mut().unwrap();
        let mutable = rust_body
            && param.receive() == Receive::ByMutRef
            && matches!(
                param.crossing(),
                Crossing::Direct(_) | Crossing::Encoded(_) | Crossing::DirectVec { .. }
            );
        if mutable && matches!(param.crossing(), Crossing::Encoded(_)) {
            return Err(unsupported("mutable encoded parameter"));
        }
        apply_parameter_default(info, param.meta().default(), context)?;
        if mutable {
            let raw = format!("__boltffiArg{index}");
            let conversion = format!("final {raw} = {};", info.js_call_expr);
            info.setup = Some(format!(
                "{}\n{conversion}",
                info.setup.take().unwrap_or_default()
            ));
            info.js_call_expr = raw.clone();
            match info.value_ty.as_ref().unwrap() {
                TypeRef::Record(_) if callable.is_async() => {
                    return Err(unsupported("asynchronous mutable record parameter"));
                }
                TypeRef::Record(_) => {
                    info.writeback = Some(format!("{dart_name}._updateFromJS({raw});"))
                }
                TypeRef::Sequence(_) | TypeRef::Bytes => {
                    let decoded = interop::from_js(&raw, info.value_ty.as_ref().unwrap(), context)?;
                    info.writeback = Some(format!("{dart_name}.setAll(0, {decoded});"));
                }
                _ => return Err(unsupported("mutable value parameter")),
            }
        }
    }

    let (return_dart_type, return_ty) = match callable.returns() {
        None => ("void".to_owned(), None),
        Some(crossing) => {
            let boundary = boundary_for(crossing, context)?;
            (boundary.dart_type, Some(boundary.ty))
        }
    };

    Ok(CallSignature {
        cancellation_name: crate::target::dart::name_style::cancellation_token_name(
            params.iter().map(|p| p.name.as_str()),
        )
        .to_owned(),
        params,
        return_dart_type,
        return_ty,
        error_ty,
        asynchronous: callable.is_async(),
    })
}

fn closure_param_info(
    closure: &Closure<Wasm32>,
    dart_name: &str,
    context: &RenderContext<Wasm32>,
) -> Result<ParamInfo> {
    if matches!(closure.presence(), HandlePresence::Nullable) {
        return Err(unsupported("nullable closure parameter"));
    }
    let inner = call_signature(closure.invoke(), context)?;
    if inner.error_ty.is_some() {
        return Err(unsupported("fallible closure parameter"));
    }
    let dart_type = format!(
        "{} Function({})",
        inner.dart_return_signature(),
        inner
            .params
            .iter()
            .map(|param| param.dart_type.clone())
            .collect::<Vec<_>>()
            .join(", ")
    );
    let js_call_expr = wrap_dart_callable_as_js_function(dart_name, &inner, context)?;
    Ok(ParamInfo {
        name: dart_name.to_owned(),
        default: None,
        setup: None,
        writeback: None,
        dart_type,
        js_call_expr,
        value_ty: None,
    })
}

fn wrap_dart_callable_as_js_function(
    dart_callable_expr: &str,
    signature: &CallSignature,
    context: &RenderContext<Wasm32>,
) -> Result<String> {
    let js_params = (0..signature.params.len())
        .map(|i| format!("JSAny? __jsArg{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let decoded_args = signature
        .params
        .iter()
        .enumerate()
        .map(|(i, param)| {
            let ty = param
                .value_ty
                .as_ref()
                .ok_or_else(|| unsupported("nested closure parameter"))?;
            interop::from_js(&format!("__jsArg{i}"), ty, context)
        })
        .collect::<Result<Vec<_>>>()?;
    let decoded_args = signature.dart_arguments(&decoded_args);
    let call_expr = format!("{dart_callable_expr}({decoded_args})");
    let await_keyword = if signature.asynchronous { "await " } else { "" };
    let body = if signature.return_ty.is_none() {
        format!("{{ {await_keyword}{call_expr}; }}")
    } else {
        let encoded = signature.encode_return("__boltffiResult", context)?;
        format!("{{ final __boltffiResult = {await_keyword}{call_expr}; return {encoded}; }}")
    };
    let body = if signature.asynchronous {
        format!("{{ return (() async {body})().toJS; }}")
    } else {
        body
    };
    Ok(format!("(({js_params}) {body}).toJS"))
}

pub(super) fn error_exception_type(
    ty: &TypeRef,
    context: &RenderContext<Wasm32>,
) -> Result<String> {
    match ty {
        TypeRef::String => Ok("$$BoltException".to_owned()),
        TypeRef::Record(_) | TypeRef::Enum(_) => interop::dart_type(ty, context),
        _ => Err(unsupported("callback error payload type")),
    }
}

// Builds the expression thrown on the Dart-implementation side once the
// wire error value (already decoded to `decoded_expr`) is known.
pub(super) fn error_throw_expression(ty: &TypeRef, decoded_expr: &str) -> Result<String> {
    match ty {
        TypeRef::String => Ok(format!("$$BoltException({decoded_expr})")),
        TypeRef::Record(_) | TypeRef::Enum(_) => Ok(decoded_expr.to_owned()),
        _ => Err(unsupported("callback error payload type")),
    }
}

// The expression that recovers the wire-encodable error value from a
// caught Dart exception of `error_exception_type(ty, ..)`.
pub(super) fn error_caught_value(ty: &TypeRef, caught_expr: &str) -> String {
    match ty {
        TypeRef::String => format!("{caught_expr}.message"),
        _ => caught_expr.to_owned(),
    }
}
