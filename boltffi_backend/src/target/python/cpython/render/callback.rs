use askama::Template as AskamaTemplate;
use boltffi_binding::{
    CallbackDecl, CallbackId, CanonicalName, HandlePresence, MethodDecl, Native, VTableSlot,
};

use crate::{
    bridge::{
        c::{self, Identifier, TypeFragment},
        python_cext::PythonCExtBridgeContract,
    },
    core::{Emitted, Error, RenderContext, Result},
    target::python::{
        cpython::render::{direct_vector, primitive},
        name_style::Name,
        syntax::Identifier as PythonIdentifier,
    },
};

use super::{
    foreign_param::{ForeignParam, Position},
    foreign_return::ForeignReturn,
};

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
    params: Vec<ForeignParam>,
}

impl Method {
    fn new(
        method: &MethodDecl<Native, VTableSlot>,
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
            .map(|parameter| ForeignParam::arity(parameter, Position::Callback))
            .collect::<Result<Vec<_>>>()?;
        let (c_params, completion, returned_type) = match method.callable().execution() {
            None => (
                signature.value_params(&arity)?,
                None,
                signature.returns().clone(),
            ),
            Some(_) => {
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
            .map(|(parameter, c_types)| {
                ForeignParam::new(parameter, Position::Callback, c_types, bridge, context)
            })
            .collect::<Result<Vec<_>>>()?;
        let returned = ForeignReturn::new(
            method.callable().returns(),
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
            .filter_map(|param| param.marshaling.primitive())
            .chain(self.returned.marshaling().primitive())
    }

    fn direct_vector_elements(&self) -> impl Iterator<Item = direct_vector::Element> + '_ {
        self.params
            .iter()
            .filter_map(|param| param.marshaling.direct_vector_element())
            .chain(self.returned.marshaling().direct_vector_element())
    }

    fn has_string_argument(&self) -> bool {
        self.params
            .iter()
            .any(|param| param.marshaling.has_string())
            || self.returned.marshaling().has_string()
    }

    fn has_bytes_argument(&self) -> bool {
        self.params.iter().any(|param| param.marshaling.has_bytes())
            || self.returned.marshaling().has_bytes()
    }

    fn has_raw_wire_argument(&self) -> bool {
        self.params
            .iter()
            .any(|param| param.marshaling.has_raw_wire())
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
