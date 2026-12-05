use askama::Template as AskamaTemplate;
use boltffi_binding::{
    CallbackDecl, CallbackId, CanonicalName, CustomTypeId, DirectValueType,
    DirectVectorElementType, ExecutionDecl, HandlePresence, HandleTarget, ImportedMethodDecl,
    Native, OutOfRust, OutgoingParam, ParamDecl, ParamPlan, ParamPlanRender, Primitive, ReadPlan,
    TypeRef, VTableSlot, native,
};

use crate::{
    bridge::{
        c::{self, Identifier, TypeFragment},
        python_cext::PythonCExtBridgeContract,
    },
    core::{Emitted, Error, RenderContext, Result},
    target::python::{
        codec::{BorrowedPayload, Marshaling},
        cpython::render::{class, direct, direct_vector, primitive},
        name_style::Name,
        syntax::Identifier as PythonIdentifier,
    },
};

use super::foreign_return::ForeignReturn;

#[derive(AskamaTemplate)]
#[template(path = "target/python/callback.c", escape = "none")]
struct Template {
    vtable_type: TypeFragment,
    vtable: Identifier,
    register: Identifier,
    register_storage: Identifier,
    create_handle_storage: Identifier,
    copy_buffer_storage: Identifier,
    parser: Identifier,
    optional_parser: Identifier,
    free: Identifier,
    clone: Identifier,
    slots: Vec<Slot>,
    methods: Vec<Method>,
}

pub struct Callback {
    symbols: Symbols,
    vtable_type: TypeFragment,
    register_storage: Identifier,
    create_handle_storage: Identifier,
    copy_buffer_storage: Identifier,
    slots: Vec<Slot>,
    methods: Vec<Method>,
}

impl Callback {
    pub fn from_declaration(
        declaration: &CallbackDecl<Native>,
        bridge: &PythonCExtBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let c_callback =
            bridge
                .source_callback(declaration.id())
                .ok_or(Error::UnsupportedTarget {
                    target: "python",
                    shape: "callback without C bridge vtable",
                })?;
        let register = bridge
            .loaded_function(declaration.protocol().register())
            .ok_or(Error::UnsupportedTarget {
                target: "python",
                shape: "callback register symbol not loaded",
            })?;
        let create_handle = bridge
            .loaded_function(declaration.protocol().create_handle())
            .ok_or(Error::UnsupportedTarget {
                target: "python",
                shape: "callback handle constructor symbol not loaded",
            })?;
        let copy_buffer = bridge.buffer_from_bytes()?;
        let symbols = Symbols::from_declaration(declaration)?;
        let methods = declaration
            .protocol()
            .vtable()
            .methods()
            .iter()
            .map(|method| Method::new(method, c_callback, &symbols, bridge, context))
            .collect::<Result<Vec<_>>>()?;
        let slots = std::iter::once(Slot::new(
            Identifier::parse(declaration.protocol().vtable().free_slot().as_str())?,
            symbols.free().clone(),
        ))
        .chain(std::iter::once(Slot::new(
            Identifier::parse(declaration.protocol().vtable().clone_slot().as_str())?,
            symbols.clone().clone(),
        )))
        .chain(
            methods
                .iter()
                .map(|method| Slot::new(method.slot.clone(), method.function.clone())),
        )
        .collect();
        Ok(Self {
            symbols,
            vtable_type: TypeFragment::anonymous(&c::Type::named(c_callback.vtable().name())?)?,
            register_storage: register.storage_name().clone(),
            create_handle_storage: create_handle.storage_name().clone(),
            copy_buffer_storage: copy_buffer.storage_name().clone(),
            slots,
            methods,
        })
    }

    pub fn render(self) -> Result<Emitted> {
        let source = Template {
            vtable_type: self.vtable_type,
            vtable: self.symbols.vtable,
            register: self.symbols.register,
            register_storage: self.register_storage,
            create_handle_storage: self.create_handle_storage,
            copy_buffer_storage: self.copy_buffer_storage,
            parser: self.symbols.parser,
            optional_parser: self.symbols.optional_parser,
            free: self.symbols.free,
            clone: self.symbols.clone,
            slots: self.slots,
            methods: self.methods,
        }
        .render()?;
        Ok(Emitted::primary(source))
    }

    pub fn binding(&self) -> &str {
        self.symbols.register.as_str()
    }

    pub fn parser_declarations(&self) -> Vec<c::Statement> {
        self.symbols.parser_declarations().into_iter().collect()
    }

    pub fn primitives(&self) -> impl Iterator<Item = primitive::Runtime> + '_ {
        self.methods.iter().flat_map(Method::primitives)
    }

    pub fn direct_vector_elements(&self) -> impl Iterator<Item = direct_vector::Element> + '_ {
        self.methods.iter().flat_map(Method::direct_vector_elements)
    }

    pub fn has_string_argument(&self) -> bool {
        self.methods.iter().any(Method::has_string_argument)
    }

    pub fn has_bytes_argument(&self) -> bool {
        self.methods.iter().any(Method::has_bytes_argument)
    }

    pub fn has_raw_wire_argument(&self) -> bool {
        self.methods.iter().any(Method::has_raw_wire_argument)
    }
}

pub struct Symbols {
    parser: Identifier,
    optional_parser: Identifier,
    vtable: Identifier,
    register: Identifier,
    free: Identifier,
    clone: Identifier,
    method_prefix: String,
}

impl Symbols {
    pub fn from_callback_id(
        callback_id: CallbackId,
        bridge: &PythonCExtBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let callback = context
            .callback(callback_id)
            .ok_or(Error::UnsupportedTarget {
                target: "python",
                shape: "callback id without declaration",
            })?;
        bridge
            .source_callback(callback_id)
            .ok_or(Error::UnsupportedTarget {
                target: "python",
                shape: "callback id without C bridge vtable",
            })?;
        Self::from_declaration(callback)
    }

    pub fn parser(&self, presence: HandlePresence) -> &Identifier {
        match presence {
            HandlePresence::Required => &self.parser,
            HandlePresence::Nullable => &self.optional_parser,
        }
    }

    fn parser_declarations(&self) -> [c::Statement; 2] {
        [
            c::Statement::new(format!(
                "static int {}(PyObject *value, BoltFFICallbackHandle *out);",
                self.parser
            )),
            c::Statement::new(format!(
                "static int {}(PyObject *value, BoltFFICallbackHandle *out);",
                self.optional_parser
            )),
        ]
    }

    fn from_declaration(callback: &CallbackDecl<Native>) -> Result<Self> {
        let stem = Identifier::escape(Name::new(callback.name()).function_text()?)?.to_string();
        let stem = format!("callback_{stem}");
        Ok(Self {
            parser: Identifier::parse(format!("boltffi_python_parse_{stem}"))?,
            optional_parser: Identifier::parse(format!("boltffi_python_parse_optional_{stem}"))?,
            vtable: Identifier::parse(format!("boltffi_python_{stem}_vtable"))?,
            register: Identifier::parse(format!("boltffi_python_bind_{stem}"))?,
            free: Identifier::parse(format!("boltffi_python_{stem}_free"))?,
            clone: Identifier::parse(format!("boltffi_python_{stem}_clone"))?,
            method_prefix: format!("boltffi_python_{stem}"),
        })
    }

    fn free(&self) -> &Identifier {
        &self.free
    }

    fn clone(&self) -> &Identifier {
        &self.clone
    }

    fn method(&self, name: &CanonicalName) -> Result<Identifier> {
        Identifier::parse(format!(
            "{}_{}",
            self.method_prefix,
            Identifier::escape(Name::new(name).function_text()?)?
        ))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Slot {
    name: Identifier,
    function: Identifier,
}

impl Slot {
    fn new(name: Identifier, function: Identifier) -> Self {
        Self { name, function }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Method {
    slot: Identifier,
    function: Identifier,
    python_name: PythonIdentifier,
    c_return: TypeFragment,
    returned: ForeignReturn,
    completion: Option<AsyncCompletion>,
    wire_payload: bool,
    params: Vec<MethodParam>,
}

impl Method {
    fn new(
        method: &ImportedMethodDecl<Native, VTableSlot>,
        c_callback: &c::Callback,
        symbols: &Symbols,
        bridge: &PythonCExtBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let c_field = c_callback
            .vtable()
            .fields()
            .iter()
            .find(|field| field.name() == method.target().as_str())
            .ok_or(Error::UnsupportedTarget {
                target: "python",
                shape: "callback method without C vtable slot",
            })?;
        let signature = MethodSignature::from_field(c_field)?;
        let arity = method
            .callable()
            .params()
            .iter()
            .map(MethodParam::arity)
            .collect::<Result<Vec<_>>>()?;
        let (c_params, completion, returned_type) = match method.callable().execution() {
            ExecutionDecl::Synchronous(_) => (
                signature.value_params(&arity)?,
                None,
                signature.returns().clone(),
            ),
            ExecutionDecl::Asynchronous(_) => {
                let parts = signature.async_value_params(&arity)?;
                let completion = AsyncCompletion::new(&parts.completion, &parts.completion_data)?;
                let payload = completion.payload.clone();
                (parts.params, Some(completion), payload)
            }
        };
        let params = method
            .callable()
            .params()
            .iter()
            .zip(c_params.iter())
            .map(|(parameter, c_types)| MethodParam::new(parameter, c_types, bridge, context))
            .collect::<Result<Vec<_>>>()?;
        let returned = ForeignReturn::new(
            method.callable().returns().plan(),
            method.callable().error(),
            &returned_type,
            bridge,
            context,
        )?;
        Ok(Self {
            slot: Identifier::parse(method.target().as_str())?,
            function: symbols.method(method.name())?,
            python_name: Name::new(method.name()).function()?,
            c_return: TypeFragment::anonymous(signature.returns())?,
            wire_payload: returned.uses_wire_payload(),
            returned,
            completion,
            params,
        })
    }

    fn subject(&self) -> String {
        format!("{}()", self.python_name)
    }

    fn primitives(&self) -> impl Iterator<Item = primitive::Runtime> + '_ {
        self.params
            .iter()
            .filter_map(|param| param.marshaling().primitive())
            .chain(self.returned.marshaling().primitive())
    }

    fn direct_vector_elements(&self) -> impl Iterator<Item = direct_vector::Element> + '_ {
        self.params
            .iter()
            .filter_map(|param| param.marshaling().direct_vector_element())
            .chain(self.returned.marshaling().direct_vector_element())
    }

    fn has_string_argument(&self) -> bool {
        self.params
            .iter()
            .any(|param| param.marshaling().has_string())
            || self.returned.marshaling().has_string()
    }

    fn has_bytes_argument(&self) -> bool {
        self.params
            .iter()
            .any(|param| param.marshaling().has_bytes())
            || self.returned.marshaling().has_bytes()
    }

    fn has_raw_wire_argument(&self) -> bool {
        self.params
            .iter()
            .any(|param| param.marshaling().has_raw_wire())
            || self.returned.marshaling().has_raw_wire()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct MethodSignature {
    returns: c::Type,
    params: Vec<c::Type>,
}

impl MethodSignature {
    fn from_field(field: &c::Field) -> Result<Self> {
        match field.ty() {
            c::Type::FunctionPointer { returns, params } => Ok(Self {
                returns: returns.as_ref().clone(),
                params: params.clone(),
            }),
            _ => Err(Error::UnsupportedTarget {
                target: "python",
                shape: "callback vtable slot is not a function pointer",
            }),
        }
    }

    fn returns(&self) -> &c::Type {
        &self.returns
    }

    fn value_params(&self, arity: &[usize]) -> Result<Vec<Vec<c::Type>>> {
        let value_param_count = arity.iter().sum::<usize>();
        let value_start =
            self.params
                .len()
                .checked_sub(value_param_count)
                .ok_or(Error::UnsupportedTarget {
                    target: "python",
                    shape: "callback method parameter ABI mismatch",
                })?;
        if value_start == 0 {
            return Err(Error::UnsupportedTarget {
                target: "python",
                shape: "callback method handle ABI mismatch",
            });
        }
        Ok(arity
            .iter()
            .scan(value_start, |offset, count| {
                let start = *offset;
                *offset += *count;
                Some(self.params[start..*offset].to_vec())
            })
            .collect())
    }

    fn async_value_params(&self, arity: &[usize]) -> Result<AsyncSignature> {
        let value_param_count = arity.iter().sum::<usize>();
        let value_start = 1;
        let value_end = value_start + value_param_count;
        let completion_index = value_end;
        let completion_data_index = completion_index + 1;
        if self.params.len() != completion_data_index + 1 {
            return Err(Error::UnsupportedTarget {
                target: "python",
                shape: "async callback method parameter ABI mismatch",
            });
        }
        if !matches!(&self.returns, c::Type::Void) {
            return Err(Error::UnsupportedTarget {
                target: "python",
                shape: "async callback method return ABI mismatch",
            });
        }
        Ok(AsyncSignature {
            params: arity
                .iter()
                .scan(value_start, |offset, count| {
                    let start = *offset;
                    *offset += *count;
                    Some(self.params[start..*offset].to_vec())
                })
                .collect(),
            completion: self.params[completion_index].clone(),
            completion_data: self.params[completion_data_index].clone(),
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct AsyncSignature {
    params: Vec<Vec<c::Type>>,
    completion: c::Type,
    completion_data: c::Type,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct MethodParam {
    class_release: Option<Identifier>,
    declarations: Vec<c::Statement>,
    name: Identifier,
    object: Identifier,
    expression: c::Expression,
    marshaling: Marshaling,
}

impl MethodParam {
    fn arity(parameter: &ParamDecl<Native, OutOfRust>) -> Result<usize> {
        match parameter.payload() {
            OutgoingParam::Value(plan) => plan.render_with(&mut MethodParamArity),
            OutgoingParam::Closure(_) => Err(Error::UnsupportedTarget {
                target: "python",
                shape: "unknown callback method parameter",
            }),
        }
    }

    fn new(
        parameter: &ParamDecl<Native, OutOfRust>,
        c_types: &[c::Type],
        bridge: &PythonCExtBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let name = Identifier::parse(format!(
            "__boltffi_arg_{}",
            Name::new(parameter.name()).function_text()?
        ))?;
        let object = Identifier::parse(format!("{name}_object"))?;
        match parameter.payload() {
            OutgoingParam::Value(plan) => plan.render_with(&mut MethodParamValue {
                name,
                object,
                c_types: c_types.to_vec(),
                bridge,
                context,
            }),
            OutgoingParam::Closure(_) => Err(Error::UnsupportedTarget {
                target: "python",
                shape: "unknown callback method parameter",
            }),
        }
    }

    fn marshaling(&self) -> &Marshaling {
        &self.marshaling
    }

    fn direct(
        name: Identifier,
        object: Identifier,
        ty: &DirectValueType,
        c_types: &[c::Type],
        bridge: &PythonCExtBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        if c_types.len() != 1 {
            return Err(Error::UnsupportedTarget {
                target: "python",
                shape: "callback direct parameter ABI mismatch",
            });
        }
        let direct = direct::NativeSlot::from_direct_value(ty, bridge, context)?;
        let expression = direct.box_expression(name.clone());
        Ok(Self {
            class_release: None,
            declarations: vec![TypeFragment::declaration(&c_types[0], name.as_str())?],
            name,
            object,
            expression,
            marshaling: Marshaling::direct(direct.primitive()),
        })
    }

    fn encoded(
        name: Identifier,
        object: Identifier,
        codec: &ReadPlan,
        c_types: &[c::Type],
    ) -> Result<Self> {
        let [span] = c_types else {
            return Err(Error::UnsupportedTarget {
                target: "python",
                shape: "callback encoded parameter ABI mismatch",
            });
        };
        let span_name = Identifier::parse(format!("{name}_span"))?;
        let payload = BorrowedPayload::read(codec, span_name.clone())?;
        let marshaling = payload.marshaling();
        let expression = payload.expression();
        Ok(Self {
            class_release: None,
            declarations: vec![TypeFragment::declaration(span, span_name.as_str())?],
            name,
            object,
            expression,
            marshaling,
        })
    }

    fn direct_vector_param(
        name: Identifier,
        object: Identifier,
        element: &DirectVectorElementType,
        c_types: &[c::Type],
        bridge: &PythonCExtBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let [span] = c_types else {
            return Err(Error::UnsupportedTarget {
                target: "python",
                shape: "callback vector parameter ABI mismatch",
            });
        };
        let span_name = Identifier::parse(format!("{name}_span"))?;
        let element = direct_vector::Element::from_element(element, bridge, context)?;
        Ok(Self {
            class_release: None,
            declarations: vec![TypeFragment::declaration(span, span_name.as_str())?],
            name,
            object,
            expression: element.box_span(span_name),
            marshaling: Marshaling::direct_vector(element),
        })
    }
}

struct MethodParamArity;

impl<'plan> ParamPlanRender<'plan, Native, OutOfRust> for MethodParamArity {
    type Output = Result<usize>;

    fn direct(&mut self, _: &DirectValueType, _: ()) -> Self::Output {
        Ok(1)
    }

    fn encoded(
        &mut self,
        _: &TypeRef,
        _: &ReadPlan,
        shape: native::BufferShape,
        _: (),
    ) -> Self::Output {
        match shape {
            native::BufferShape::Span => Ok(1),
            _ => Err(Error::UnsupportedTarget {
                target: "python",
                shape: "unsupported callback method parameter",
            }),
        }
    }

    fn handle(
        &mut self,
        _: &HandleTarget,
        _: native::HandleCarrier,
        _: HandlePresence,
        _: (),
    ) -> Self::Output {
        Ok(1)
    }

    fn scalar_option(&mut self, _: Primitive) -> Self::Output {
        Err(Error::UnsupportedTarget {
            target: "python",
            shape: "unsupported callback method parameter",
        })
    }

    fn direct_vector(
        &mut self,
        _: &DirectVectorElementType,
        _: native::BufferShape,
        _: (),
    ) -> Self::Output {
        Ok(1)
    }

    fn custom(
        &mut self,
        _: CustomTypeId,
        representation: &'plan ParamPlan<Native, OutOfRust>,
    ) -> Self::Output {
        representation.render_with(self)
    }
}

struct MethodParamValue<'render> {
    name: Identifier,
    object: Identifier,
    c_types: Vec<c::Type>,
    bridge: &'render PythonCExtBridgeContract,
    context: &'render RenderContext<'render, Native>,
}

impl<'plan, 'render> ParamPlanRender<'plan, Native, OutOfRust> for MethodParamValue<'render> {
    type Output = Result<MethodParam>;

    fn direct(&mut self, ty: &DirectValueType, _: ()) -> Self::Output {
        MethodParam::direct(
            self.name.clone(),
            self.object.clone(),
            ty,
            &self.c_types,
            self.bridge,
            self.context,
        )
    }

    fn encoded(
        &mut self,
        _: &TypeRef,
        codec: &ReadPlan,
        shape: native::BufferShape,
        _: (),
    ) -> Self::Output {
        match shape {
            native::BufferShape::Span => {
                MethodParam::encoded(self.name.clone(), self.object.clone(), codec, &self.c_types)
            }
            _ => Err(Error::UnsupportedTarget {
                target: "python",
                shape: "unsupported callback method encoded parameter",
            }),
        }
    }

    fn handle(
        &mut self,
        target: &HandleTarget,
        carrier: native::HandleCarrier,
        _: HandlePresence,
        _: (),
    ) -> Self::Output {
        let (HandleTarget::Class(class), [ty]) = (target, self.c_types.as_slice()) else {
            return Err(Error::UnsupportedTarget {
                target: "python",
                shape: "callback class parameter ABI mismatch",
            });
        };
        let declaration = self.context.class(*class).ok_or(Error::UnsupportedTarget {
            target: "python",
            shape: "callback class without declaration",
        })?;
        let symbols = class::Symbols::new(declaration)?;
        let release =
            self.bridge
                .loaded_function(declaration.release())
                .ok_or(Error::UnsupportedTarget {
                    target: "python",
                    shape: "callback class release without C bridge symbol",
                })?;
        let name = self.name.clone();
        Ok(MethodParam {
            class_release: Some(release.storage_name().clone()),
            declarations: vec![TypeFragment::declaration(ty, name.as_str())?],
            expression: c::Expression::call(
                symbols.boxer()?,
                c::ArgumentList::from_iter([c::Expression::identifier(name.clone())]),
            ),
            name,
            object: self.object.clone(),
            marshaling: Marshaling::direct(Some(primitive::Runtime::native_handle(carrier)?)),
        })
    }

    fn scalar_option(&mut self, _: Primitive) -> Self::Output {
        Err(Error::UnsupportedTarget {
            target: "python",
            shape: "unknown callback method parameter",
        })
    }

    fn direct_vector(
        &mut self,
        element: &DirectVectorElementType,
        _: native::BufferShape,
        _: (),
    ) -> Self::Output {
        MethodParam::direct_vector_param(
            self.name.clone(),
            self.object.clone(),
            element,
            &self.c_types,
            self.bridge,
            self.context,
        )
    }

    fn custom(
        &mut self,
        _: CustomTypeId,
        representation: &'plan ParamPlan<Native, OutOfRust>,
    ) -> Self::Output {
        representation.render_with(self)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct AsyncCompletion {
    declaration: c::Statement,
    data_declaration: c::Statement,
    callback: Identifier,
    data: Identifier,
    payload: c::Type,
}

impl AsyncCompletion {
    fn new(completion: &c::Type, completion_data: &c::Type) -> Result<Self> {
        let c::Type::FunctionPointer { returns, params } = completion else {
            return Err(Error::UnsupportedTarget {
                target: "python",
                shape: "async callback completion is not a function pointer",
            });
        };
        let payload = match (returns.as_ref(), params.as_slice()) {
            (c::Type::Void, [c::Type::MutPointer(data), c::Type::Status])
                if matches!(data.as_ref(), c::Type::Void) =>
            {
                c::Type::Void
            }
            (c::Type::Void, [c::Type::MutPointer(data), c::Type::Status, payload])
                if matches!(data.as_ref(), c::Type::Void) =>
            {
                payload.clone()
            }
            _ => {
                return Err(Error::UnsupportedTarget {
                    target: "python",
                    shape: "async callback completion ABI mismatch",
                });
            }
        };
        Ok(Self {
            declaration: TypeFragment::declaration(completion, "completion")?,
            data_declaration: TypeFragment::declaration(completion_data, "completion_data")?,
            callback: Identifier::parse("completion")?,
            data: Identifier::parse("completion_data")?,
            payload,
        })
    }
}
