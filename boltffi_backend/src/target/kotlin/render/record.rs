use askama::Template as AskamaTemplate;
use boltffi_binding::{
    CanonicalName, ConstantOwner, DirectFieldDecl, DirectRecordDecl, EncodedFieldDecl,
    EncodedRecordDecl, FieldKey, InitializerDecl, MethodDecl, Native, NativeSymbol, Receive,
    RecordDecl, RecordId, TypeRef,
};

use crate::{
    bridge::jni::JniBridgeContract,
    core::{Emitted, RenderContext, Result},
    target::kotlin::{
        KotlinHost,
        codec::{Sizer, WireBuffer},
        name_style::Name,
        primitive::KotlinPrimitive,
        render::{
            AssociatedConstants, Documentation,
            default_value::DefaultExpression,
            equality::{Comparison, StructuralEquality},
            field::EncodedField,
            function::{ExportedCall, ExportedCallRenderer, ReceiverCarrier, ReceiverMutation},
            signature::validate_exception_fields,
            type_name::KotlinType,
        },
        syntax::{ArgumentList, Expression, Identifier, Statement, TypeName},
    },
};

#[derive(AskamaTemplate)]
#[template(path = "target/kotlin/record.kt", escape = "none")]
struct RecordTemplate {
    record: Record,
    constants: Vec<String>,
    equality: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Record {
    name: TypeName,
    documentation: Documentation,
    body: RecordBody,
    error: bool,
    error_message: Option<Identifier>,
    fields: Vec<Field>,
    constants: AssociatedConstants,
    initializers: Vec<ExportedCall>,
    static_methods: Vec<ExportedCall>,
    instance_methods: Vec<ExportedCall>,
    equality: Option<StructuralEquality>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum RecordBody {
    Direct {
        size: u64,
        wire_size: Option<Expression>,
        trailing_padding: u64,
    },
    Encoded {
        size: Expression,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Receiver {
    carrier: ReceiverCarrier,
    mutation: ReceiverMutation,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Field {
    name: Identifier,
    documentation: Documentation,
    ty: TypeName,
    comparison: Comparison,
    read: Expression,
    read_from_base: Option<Expression>,
    write: Statement,
    write_from_base: Option<Statement>,
    size: Option<Expression>,
    default: Option<Expression>,
}

impl Record {
    pub fn from_declaration(
        declaration: &RecordDecl<Native>,
        host: &KotlinHost,
        bridge: &JniBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let mut record = match declaration {
            RecordDecl::Direct(record) => Self::from_direct(record, host, bridge, context),
            RecordDecl::Encoded(record) => Self::from_encoded(record, host, bridge, context),
        }?;
        if record.error {
            record.error_message = validate_exception_fields(
                record.name(),
                record
                    .fields()
                    .iter()
                    .map(|field| (field.name(), field.ty())),
            )?;
        }
        record.equality = StructuralEquality::new(
            record.name.clone(),
            record
                .fields
                .iter()
                .map(|field| (&field.name, &field.comparison)),
        )?;
        Ok(record)
    }

    pub fn render(self) -> Result<Emitted> {
        let prefix = if self.empty() { "    " } else { "        " };
        let constants = self.constants.render(prefix)?;
        let equality = self
            .equality
            .as_ref()
            .map(|equality| equality.render("    "))
            .transpose()?;
        Ok(Emitted::primary(
            RecordTemplate {
                record: self,
                constants,
                equality,
            }
            .render()?,
        ))
    }

    pub fn name(&self) -> &TypeName {
        &self.name
    }

    pub fn documentation(&self) -> &Documentation {
        &self.documentation
    }

    pub fn size(&self) -> u64 {
        match self.body {
            RecordBody::Direct { size, .. } => size,
            RecordBody::Encoded { .. } => 0,
        }
    }

    pub fn wire_size(&self) -> Option<&Expression> {
        match &self.body {
            RecordBody::Direct { wire_size, .. } => wire_size.as_ref(),
            RecordBody::Encoded { size } => Some(size),
        }
    }

    /// Bytes the C layout carries after the last field; wire codecs must
    /// consume them to stay aligned with the Rust runtime's blit.
    pub fn trailing_padding(&self) -> Option<u64> {
        match self.body {
            RecordBody::Direct {
                trailing_padding, ..
            } if trailing_padding > 0 && self.wire_size().is_some() => Some(trailing_padding),
            _ => None,
        }
    }

    pub fn encoded(&self) -> bool {
        matches!(self.body, RecordBody::Encoded { .. })
    }

    fn field_offset(record: &DirectRecordDecl<Native>, field: &DirectFieldDecl) -> Result<u64> {
        Ok(record
            .layout()
            .field(field.key())
            .ok_or(KotlinHost::broken_bridge_contract(
                "direct record field layout was not found",
            ))?
            .offset()
            .get())
    }

    pub fn error(&self) -> bool {
        self.error
    }

    pub fn error_message(&self) -> Option<&Identifier> {
        self.error_message.as_ref()
    }

    pub fn overrides_message(&self, name: &Identifier) -> bool {
        self.error_message.as_ref() == Some(name)
    }

    pub fn fields(&self) -> &[Field] {
        &self.fields
    }

    pub fn initializers(&self) -> &[ExportedCall] {
        &self.initializers
    }

    pub fn static_methods(&self) -> &[ExportedCall] {
        &self.static_methods
    }

    pub fn instance_methods(&self) -> &[ExportedCall] {
        &self.instance_methods
    }

    pub fn direct_fields(&self) -> &[Field] {
        match self.body {
            RecordBody::Direct { .. } => &self.fields,
            RecordBody::Encoded { .. } => &[],
        }
    }

    pub fn empty(&self) -> bool {
        self.fields.is_empty()
    }

    pub fn type_name_from_id(id: RecordId, context: &RenderContext<Native>) -> Result<TypeName> {
        context
            .record(id)
            .ok_or(KotlinHost::broken_bridge_contract(
                "record type was not found in render context",
            ))
            .map(Self::name_from_declaration)
    }

    pub fn direct_size_from_id(id: RecordId, context: &RenderContext<Native>) -> Result<u64> {
        context
            .record(id)
            .ok_or(KotlinHost::broken_bridge_contract(
                "record type was not found in render context",
            ))
            .and_then(|record| match record {
                RecordDecl::Direct(record) => Ok(record.layout().size().get()),
                RecordDecl::Encoded(_) => Err(KotlinHost::broken_bridge_contract(
                    "direct-vector record was not lowered as a direct record",
                )),
            })
    }

    pub fn encode_expression(value: Expression) -> Result<Expression> {
        Ok(Expression::call(
            value,
            Identifier::parse("toByteArray")?,
            Default::default(),
        ))
    }

    pub fn direct_buffer_expression(value: Expression) -> Result<Expression> {
        Ok(Expression::call(
            value,
            Identifier::parse("toDirectBuffer")?,
            Default::default(),
        ))
    }

    pub fn pooled_direct_buffer(
        name: &Name,
        value: Expression,
        size: u64,
    ) -> Result<(Vec<Statement>, Identifier, Vec<Statement>)> {
        let wire = name.generated("wire")?;
        let buffer = name.generated("buffer")?;
        Self::pooled_direct_buffer_with_locals(wire, buffer, value, size)
    }

    fn pooled_direct_buffer_with_locals(
        wire: Identifier,
        buffer: Identifier,
        value: Expression,
        size: u64,
    ) -> Result<(Vec<Statement>, Identifier, Vec<Statement>)> {
        let setup = vec![
            Statement::value(
                wire.clone(),
                Expression::call(
                    "WireWriterPool",
                    Identifier::parse("acquire")?,
                    [Expression::integer(size)]
                        .into_iter()
                        .collect::<ArgumentList>(),
                ),
            ),
            Statement::value(
                buffer.clone(),
                Expression::call(
                    Expression::identifier(wire.clone()),
                    Identifier::parse("nativeDirectBuffer")?,
                    ArgumentList::default(),
                ),
            ),
            Statement::expression(Expression::call(
                value,
                Identifier::parse("writeTo")?,
                [
                    Expression::identifier(buffer.clone()),
                    Expression::integer(0),
                ]
                .into_iter()
                .collect::<ArgumentList>(),
            )),
        ];
        let cleanup = vec![Statement::expression(Expression::call(
            Expression::identifier(wire),
            Identifier::parse("close")?,
            ArgumentList::default(),
        ))];
        Ok((setup, buffer, cleanup))
    }

    pub fn non_empty_direct_size_from_id(
        id: RecordId,
        context: &RenderContext<Native>,
    ) -> Result<Option<u64>> {
        context
            .record(id)
            .ok_or(KotlinHost::broken_bridge_contract(
                "record type was not found in render context",
            ))
            .and_then(|record| match record {
                RecordDecl::Direct(record) if record.fields().is_empty() => Ok(None),
                RecordDecl::Direct(record) => Ok(Some(record.layout().size().get())),
                RecordDecl::Encoded(_) => Err(KotlinHost::broken_bridge_contract(
                    "direct record parameter was not lowered as a direct record",
                )),
            })
    }

    pub fn decode_expression(record: TypeName, value: Expression) -> Result<Expression> {
        Ok(Expression::call(
            record,
            Identifier::parse("fromByteArray")?,
            [value].into_iter().collect(),
        ))
    }

    fn from_direct(
        record: &DirectRecordDecl<Native>,
        host: &KotlinHost,
        bridge: &JniBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let buffer = Identifier::parse("buffer")?;
        let reader = Identifier::parse("reader")?;
        let writer = Identifier::parse("writer")?;
        let size = record.layout().size().get();
        let (fields, end) = record.fields().iter().try_fold(
            (Vec::new(), 0_u64),
            |(mut fields, end), field| -> Result<(Vec<Field>, u64)> {
                let offset = Self::field_offset(record, field)?;
                let padding = offset
                    .checked_sub(end)
                    .ok_or(KotlinHost::broken_bridge_contract(
                        "direct record field layout moves backwards",
                    ))?;
                fields.push(Field::from_direct(
                    field, record, padding, &buffer, &reader, &writer, context,
                )?);
                let end = offset + KotlinPrimitive::new(field.ty().primitive()).wire_size()?;
                Ok((fields, end))
            },
        )?;
        Ok(Self {
            name: Name::new(record.name()).type_name(),
            documentation: Documentation::new(record.meta().doc()),
            body: RecordBody::Direct {
                size,
                wire_size: record.is_codec_payload().then(|| Expression::integer(size)),
                trailing_padding: size.checked_sub(end).ok_or(
                    KotlinHost::broken_bridge_contract(
                        "direct record size is smaller than its fields",
                    ),
                )?,
            },
            error: record.is_error_payload(),
            error_message: None,
            constants: AssociatedConstants::from_owner(
                ConstantOwner::Record(record.id()),
                host,
                Some(bridge),
                context,
            )?,
            fields,
            initializers: Self::initializer_calls(record.initializers(), host, bridge, context)?,
            static_methods: Self::methods(record.methods(), None, host, bridge, context)?,
            instance_methods: Self::methods(
                record.methods(),
                Some(Self::direct_receiver(
                    record.name(),
                    size,
                    record.fields().is_empty(),
                )?),
                host,
                bridge,
                context,
            )?,
            equality: None,
        })
    }

    fn from_encoded(
        record: &EncodedRecordDecl<Native>,
        host: &KotlinHost,
        bridge: &JniBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let reader = Identifier::parse("reader")?;
        let writer = Identifier::parse("writer")?;
        let current = Expression::this();
        let size = record
            .fields()
            .iter()
            .map(|field| {
                field
                    .write()
                    .size_with(&mut Sizer::new(host, context)?.current(current.clone()))
            })
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .map(|size| size.into_expression())
            .reduce(Expression::add)
            .unwrap_or_else(|| Expression::integer(0));
        Ok(Self {
            name: Name::new(record.name()).type_name(),
            documentation: Documentation::new(record.meta().doc()),
            body: RecordBody::Encoded { size },
            error: record.is_error_payload(),
            error_message: None,
            constants: AssociatedConstants::from_owner(
                ConstantOwner::Record(record.id()),
                host,
                Some(bridge),
                context,
            )?,
            fields: record
                .fields()
                .iter()
                .map(|field| {
                    Field::from_encoded(field, host, context, &reader, &writer, current.clone())
                })
                .collect::<Result<Vec<_>>>()?,
            initializers: Self::initializer_calls(record.initializers(), host, bridge, context)?,
            static_methods: Self::methods(record.methods(), None, host, bridge, context)?,
            instance_methods: Self::methods(
                record.methods(),
                Some(Self::encoded_receiver(record.name())?),
                host,
                bridge,
                context,
            )?,
            equality: None,
        })
    }

    fn name_from_declaration(record: &RecordDecl<Native>) -> TypeName {
        Name::new(record.name()).type_name()
    }

    fn initializer_calls(
        initializers: &[InitializerDecl<Native>],
        host: &KotlinHost,
        bridge: &JniBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Vec<ExportedCall>> {
        let calls = ExportedCallRenderer::new(host, bridge, context);
        initializers
            .iter()
            .map(|initializer| {
                calls
                    .exported(
                        Name::new(initializer.name()).function()?,
                        initializer.symbol(),
                        initializer.callable(),
                        None,
                    )
                    .map(|call| call.documented(initializer.meta().doc()))
            })
            .collect()
    }

    fn methods(
        methods: &[MethodDecl<Native, NativeSymbol>],
        receiver: Option<Receiver>,
        host: &KotlinHost,
        bridge: &JniBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Vec<ExportedCall>> {
        let calls = ExportedCallRenderer::new(host, bridge, context);
        methods
            .iter()
            .filter(|method| method.callable().receiver().is_some() == receiver.is_some())
            .map(|method| {
                match (method.callable().receiver(), receiver.clone()) {
                    (Some(Receive::ByMutRef), Some(receiver)) => calls.with_receiver_mutation(
                        Name::new(method.name()).function()?,
                        method.target(),
                        method.callable(),
                        receiver.carrier,
                        receiver.mutation,
                    ),
                    (Some(Receive::ByRef | Receive::ByValue), Some(receiver)) => calls.exported(
                        Name::new(method.name()).function()?,
                        method.target(),
                        method.callable(),
                        Some(receiver.carrier),
                    ),
                    (None, None) => calls.exported(
                        Name::new(method.name()).function()?,
                        method.target(),
                        method.callable(),
                        None,
                    ),
                    _ => Err(KotlinHost::unsupported("record method receiver")),
                }
                .map(|call| call.documented(method.meta().doc()))
            })
            .collect()
    }

    fn direct_receiver(name: &CanonicalName, size: u64, empty: bool) -> Result<Receiver> {
        let buffer = Identifier::parse("__boltffi_receiver")?;
        let carrier = if empty {
            ReceiverCarrier::direct_writeback(
                buffer.clone(),
                Self::direct_buffer_expression(Expression::this())?,
            )
        } else {
            let wire = Identifier::parse("__boltffi_receiver_wire")?;
            let (setup, buffer, cleanup) =
                Self::pooled_direct_buffer_with_locals(wire, buffer, Expression::this(), size)?;
            ReceiverCarrier::direct_pooled(setup, buffer, cleanup)
        };
        let buffer = Identifier::parse("__boltffi_receiver")?;
        Ok(Receiver {
            carrier,
            mutation: ReceiverMutation::direct(Name::new(name).type_name(), buffer),
        })
    }

    fn encoded_receiver(name: &CanonicalName) -> Result<Receiver> {
        let buffer = WireBuffer::new(&Name::new(name))?;
        let writer = buffer.writer().clone();
        let write = buffer.write_statements(
            Expression::call(
                Expression::this(),
                Identifier::parse("wireSize")?,
                ArgumentList::default(),
            ),
            vec![Statement::expression(Expression::call(
                Expression::this(),
                Identifier::parse("writeTo")?,
                [Expression::identifier(writer)]
                    .into_iter()
                    .collect::<ArgumentList>(),
            ))],
        )?;
        Ok(Receiver {
            carrier: ReceiverCarrier::encoded(write),
            mutation: ReceiverMutation::encoded(Name::new(name).type_name()),
        })
    }
}

impl Field {
    pub fn name(&self) -> &Identifier {
        &self.name
    }

    pub fn documentation(&self) -> &Documentation {
        &self.documentation
    }

    pub fn ty(&self) -> &TypeName {
        &self.ty
    }

    pub fn read(&self) -> &Expression {
        &self.read
    }

    pub fn read_from_base(&self) -> &Expression {
        self.read_from_base
            .as_ref()
            .expect("direct field has offset-based read expression")
    }

    pub fn write(&self) -> &Statement {
        &self.write
    }

    pub fn write_from_base(&self) -> &Statement {
        self.write_from_base
            .as_ref()
            .expect("direct field has offset-based write expression")
    }

    pub fn default(&self) -> Option<&Expression> {
        self.default.as_ref()
    }

    fn from_direct(
        field: &DirectFieldDecl,
        record: &DirectRecordDecl<Native>,
        padding: u64,
        buffer: &Identifier,
        reader: &Identifier,
        writer: &Identifier,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        let name = Self::identifier(field.key())?;
        let offset = Record::field_offset(record, field)?;
        let base = Identifier::parse("offset")?;
        let position = match offset {
            0 => Expression::identifier(base),
            _ => Expression::identifier(base).add(Expression::integer(offset)),
        };
        let primitive = field.ty().primitive();
        let wire_method_suffix = KotlinPrimitive::new(primitive).wire_method_suffix()?;
        let default = field
            .meta()
            .default()
            .map(|value| DefaultExpression::render(&TypeRef::Primitive(primitive), value, context))
            .transpose()?;
        let padded = |cursor: &Identifier, method: &str| -> Result<Expression> {
            let cursor = Expression::identifier(cursor.clone());
            Ok(match padding {
                0 => cursor,
                _ => Expression::call(
                    cursor,
                    Identifier::parse(method)?,
                    [Expression::integer(padding)]
                        .into_iter()
                        .collect::<ArgumentList>(),
                ),
            })
        };
        Ok(Self {
            documentation: Documentation::new(field.meta().doc()),
            ty: KotlinPrimitive::new(primitive).api_type()?,
            comparison: KotlinType::comparison(&TypeRef::Primitive(primitive), context)?,
            read: Expression::call(
                padded(reader, "skip")?,
                Identifier::parse(format!("read{wire_method_suffix}"))?,
                ArgumentList::default(),
            ),
            read_from_base: Some(
                KotlinPrimitive::new(primitive).buffer_read_at(buffer, position.clone())?,
            ),
            write: Statement::expression(Expression::call(
                padded(writer, "pad")?,
                Identifier::parse(format!("write{wire_method_suffix}"))?,
                [Expression::identifier(name.clone())]
                    .into_iter()
                    .collect::<ArgumentList>(),
            )),
            write_from_base: Some(KotlinPrimitive::new(primitive).buffer_write_at(
                buffer,
                position,
                Expression::identifier(name.clone()),
            )?),
            size: Some(Expression::integer(
                KotlinPrimitive::new(primitive).wire_size()?,
            )),
            default,
            name,
        })
    }

    fn from_encoded(
        field: &EncodedFieldDecl,
        host: &KotlinHost,
        context: &RenderContext<Native>,
        reader: &Identifier,
        writer: &Identifier,
        current: Expression,
    ) -> Result<Self> {
        let name = Self::identifier(field.key())?;
        let default = field
            .meta()
            .default()
            .map(|value| DefaultExpression::render(field.ty(), value, context))
            .transpose()?;
        let documentation = Documentation::new(field.meta().doc());
        let field = EncodedField::from_declaration(field, host, context, reader, writer, current)?;
        Ok(Self {
            documentation,
            ty: field.ty().clone(),
            comparison: field.comparison().clone(),
            read: field.read().clone(),
            read_from_base: None,
            write: field.write().clone(),
            write_from_base: None,
            size: Some(field.size().clone()),
            default,
            name,
        })
    }

    fn identifier(key: &FieldKey) -> Result<Identifier> {
        match key {
            FieldKey::Named(name) => Name::new(name).parameter(),
            FieldKey::Position(position) => Identifier::parse(format!("field{position}")),
        }
    }
}
