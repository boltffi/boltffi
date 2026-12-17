use askama::Template;
use boltffi_binding::{
    CanonicalName, ConstantOwner, DirectRecordDecl, DirectValueType, EncodedRecordDecl, FieldKey,
    Native, Primitive, RecordDecl,
};

use crate::{
    bridge::c::{CBridgeContract, Type as CBridgeType},
    core::{Diagnostic, Emitted, Error, Result},
};

use super::super::{
    codec::{
        ReadExpression, Reader, ValueScope, Writer, primitive_read_method, primitive_write_method,
    },
    name_style::{Name, Namespace},
    syntax::{Expression, Identifier, Statement, TypeFragment},
    type_name,
};
use super::Context;
use super::{AssociatedConstants, Documentation, Function, Runtime, primitive_type};
use super::{
    default_value::DefaultExpression,
    parameter::{Overload, Parameter},
};

#[derive(Template)]
#[template(path = "target/csharp/record.cs", escape = "none")]
struct RecordTemplate<'record> {
    record: &'record Record,
    constants: &'record [String],
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::target::csharp) struct Record {
    documentation: Documentation,
    namespace: Namespace,
    name: Identifier,
    direct: bool,
    explicit_size: Option<u64>,
    codec_payload: bool,
    error_payload: bool,
    error_message_field: Option<Identifier>,
    trailing_padding: u64,
    fields: Vec<Field>,
    default_constructors: Vec<Overload>,
    constants: AssociatedConstants,
    methods: Vec<Function>,
    diagnostics: Vec<Diagnostic>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Field {
    parameter_documentation: Documentation,
    name: Identifier,
    ty: TypeFragment,
    offset: Option<u64>,
    marshal_i1: bool,
    /// Byte field that stores this `bool`, so that the record stays blittable.
    backing: Option<Identifier>,
    default: Option<Expression>,
    read: Expression,
    write: Vec<Statement>,
}

impl Record {
    pub(in crate::target::csharp) fn from_declaration(
        declaration: &RecordDecl<Native>,
        namespace: Namespace,
        bridge: &CBridgeContract,
        context: &Context,
    ) -> Result<Self> {
        match declaration {
            RecordDecl::Direct(record) => Self::from_direct(record, namespace, bridge, context),
            RecordDecl::Encoded(record) => Self::from_encoded(record, namespace, bridge, context),
        }
    }

    fn from_direct(
        declaration: &DirectRecordDecl<Native>,
        namespace: Namespace,
        bridge: &CBridgeContract,
        context: &Context,
    ) -> Result<Self> {
        let c_record =
            bridge
                .source_direct_record(declaration.id())
                .ok_or(Error::BrokenBridgeContract {
                    bridge: "c",
                    invariant: "direct record is missing from the C bridge",
                })?;
        if declaration.fields().len() != c_record.fields().len() {
            return Err(Error::BrokenBridgeContract {
                bridge: "c",
                invariant: "direct record field count does not match the C bridge",
            });
        }
        let padding = crate::core::direct_padding::DirectPadding::of(declaration)?;
        let explicit_layout = declaration
            .fields()
            .iter()
            .any(|field| field.ty().primitive() == Primitive::Bool)
            .then(|| declaration.layout());
        let fields = declaration
            .fields()
            .iter()
            .zip(c_record.fields())
            .enumerate()
            .map(|(index, (field, c_field))| {
                let pad = padding.before(index);
                let primitive = field.ty().primitive();
                if c_field.ty() != &CBridgeType::primitive(primitive)? {
                    return Err(Error::BrokenBridgeContract {
                        bridge: "c",
                        invariant: "direct record field type does not match the C bridge",
                    });
                }
                let name = field_name(field.key())?;
                let backing = (primitive == Primitive::Bool
                    && !context.features().flexible_struct_interop)
                    .then(|| {
                        Identifier::parse(format!(
                            "boltffi{}",
                            name.as_str().trim_start_matches('@')
                        ))
                    })
                    .transpose()?;
                Ok(Field {
                    parameter_documentation: Documentation::parameter(
                        field.meta().doc(),
                        name.as_str(),
                        "    ",
                    ),
                    name,
                    ty: primitive_type(primitive),
                    offset: explicit_layout.map(|layout| layout.fields()[index].offset().get()),
                    marshal_i1: primitive == Primitive::Bool && backing.is_none(),
                    backing,
                    default: field
                        .meta()
                        .default()
                        .map(|value| {
                            DefaultExpression::render(
                                &boltffi_binding::TypeRef::Primitive(primitive),
                                value,
                                None,
                                context,
                            )
                            .map(DefaultExpression::into_expression)
                        })
                        .transpose()?,
                    read: Expression::new(match pad {
                        0 => format!("reader.{}()", primitive_read_method(primitive)),
                        _ => format!("reader.Skip({pad}).{}()", primitive_read_method(primitive)),
                    }),
                    write: (pad > 0)
                        .then(|| Statement::new(format!("writer.Pad({pad});")))
                        .into_iter()
                        .chain([Statement::new(format!(
                            "writer.{}(this.{});",
                            primitive_write_method(primitive),
                            field_name(field.key())?
                        ))])
                        .collect(),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let name = Name::new(declaration.name()).pascal()?;
        let owner = DirectValueType::Record(declaration.id());
        let mut methods = Vec::new();
        let mut diagnostics = Vec::new();
        for initializer in declaration.initializers() {
            collect_associated(
                &mut methods,
                &mut diagnostics,
                "initializer",
                initializer.name(),
                Function::from_initializer(
                    initializer,
                    owner.clone(),
                    &name,
                    false,
                    Some(&namespace),
                    bridge,
                    context,
                ),
            )?;
        }
        for method in declaration.methods() {
            collect_associated(
                &mut methods,
                &mut diagnostics,
                "method",
                method.name(),
                Function::from_method(
                    method,
                    owner.clone(),
                    &name,
                    false,
                    Some(&namespace),
                    bridge,
                    context,
                ),
            )?;
        }
        let constants = AssociatedConstants::from_owner(
            ConstantOwner::Record(declaration.id()),
            &namespace,
            bridge,
            context,
        )?;
        let default_constructors = Self::default_constructors(&fields);
        Ok(Self {
            documentation: Documentation::summary(declaration.meta().doc(), "    "),
            namespace,
            name,
            direct: true,
            explicit_size: explicit_layout.map(|layout| layout.size().get()),
            codec_payload: true,
            trailing_padding: padding.trailing(),
            error_payload: declaration.is_error_payload(),
            error_message_field: fields
                .iter()
                .find(|field| field.name.as_str() == "Message")
                .map(|field| field.name.clone()),
            fields,
            default_constructors,
            constants,
            methods,
            diagnostics,
        })
    }

    fn from_encoded(
        declaration: &EncodedRecordDecl<Native>,
        namespace: Namespace,
        bridge: &CBridgeContract,
        context: &Context,
    ) -> Result<Self> {
        let name = Name::new(declaration.name()).pascal()?;
        let reader = Identifier::parse("reader")?;
        let writer = Identifier::parse("writer")?;
        let scope = ValueScope::fields(
            declaration
                .fields()
                .iter()
                .map(|field| {
                    Ok((
                        field.key().clone(),
                        Expression::new(format!("this.{}", field_name(field.key())?)),
                    ))
                })
                .collect::<Result<Vec<_>>>()?,
        );
        let fields = declaration
            .fields()
            .iter()
            .map(|field| {
                Ok(Field {
                    parameter_documentation: Documentation::parameter(
                        field.meta().doc(),
                        field_name(field.key())?.as_str(),
                        "    ",
                    ),
                    name: field_name(field.key())?,
                    ty: type_name::type_ref(field.ty(), context)?,
                    offset: None,
                    marshal_i1: false,
                    backing: None,
                    default: field
                        .meta()
                        .default()
                        .map(|value| {
                            DefaultExpression::render(field.ty(), value, None, context)
                                .map(DefaultExpression::into_expression)
                        })
                        .transpose()?,
                    read: field
                        .read()
                        .render_with(&mut Reader::new(reader.clone(), context))
                        .map(ReadExpression::into_expression)?,
                    write: field
                        .write()
                        .render_with(&mut Writer::new(writer.clone(), scope.clone(), context))
                        .into_iter()
                        .collect::<Result<Vec<_>>>()?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let owner = DirectValueType::Record(declaration.id());
        let mut methods = Vec::new();
        let mut diagnostics = Vec::new();
        for initializer in declaration.initializers() {
            collect_associated(
                &mut methods,
                &mut diagnostics,
                "initializer",
                initializer.name(),
                Function::from_initializer(
                    initializer,
                    owner.clone(),
                    &name,
                    false,
                    Some(&namespace),
                    bridge,
                    context,
                ),
            )?;
        }
        for method in declaration.methods() {
            collect_associated(
                &mut methods,
                &mut diagnostics,
                "method",
                method.name(),
                Function::from_encoded_method(
                    method,
                    owner.clone(),
                    &name,
                    declaration.read(),
                    declaration.write(),
                    Some(&namespace),
                    bridge,
                    context,
                ),
            )?;
        }
        let constants = AssociatedConstants::from_owner(
            ConstantOwner::Record(declaration.id()),
            &namespace,
            bridge,
            context,
        )?;
        let default_constructors = Self::default_constructors(&fields);
        Ok(Self {
            documentation: Documentation::summary(declaration.meta().doc(), "    "),
            namespace,
            name,
            direct: false,
            explicit_size: None,
            trailing_padding: 0,
            codec_payload: true,
            error_payload: declaration.is_error_payload(),
            error_message_field: fields
                .iter()
                .find(|field| field.name.as_str() == "Message")
                .map(|field| field.name.clone()),
            fields,
            default_constructors,
            constants,
            methods,
            diagnostics,
        })
    }

    pub(in crate::target::csharp) fn namespace_type_names(&self) -> Result<Vec<Identifier>> {
        let mut names = vec![self.name.clone()];
        if self.error_payload {
            names.push(Identifier::parse(format!("{}Exception", self.name))?);
        }
        Ok(names)
    }

    pub(in crate::target::csharp) fn render(&self) -> Result<Emitted> {
        let constants = self.constants.members()?;
        let emitted = Emitted::primary(
            RecordTemplate {
                record: self,
                constants: &constants,
            }
            .render()?,
        )
        .with_diagnostics(self.diagnostics.iter().cloned());
        let emitted = self
            .methods
            .iter()
            .try_fold(emitted, |emitted, method| method.add_support(emitted))?;
        let mut emitted = self.constants.add_support(emitted)?;
        if self.codec_payload {
            emitted = emitted.with_aux(Runtime::Wire.forward_decl());
        }
        Ok(emitted)
    }
}

impl Record {
    fn default_constructors(fields: &[Field]) -> Vec<Overload> {
        let trailing_defaults = fields
            .iter()
            .rev()
            .take_while(|field| field.default.is_some())
            .count();
        (1..=trailing_defaults)
            .map(|omitted| {
                let included = fields.len() - omitted;
                Overload {
                    parameters: fields
                        .iter()
                        .take(included)
                        .map(|field| Parameter {
                            name: field.name.clone(),
                            ty: field.ty.clone(),
                            default: None,
                        })
                        .collect(),
                    arguments: fields
                        .iter()
                        .enumerate()
                        .map(|(index, field)| match index < included {
                            true => Expression::identifier(field.name.clone()),
                            false => field
                                .default
                                .clone()
                                .expect("omitted record fields have defaults"),
                        })
                        .collect(),
                }
            })
            .collect()
    }
}

fn collect_associated(
    methods: &mut Vec<Function>,
    diagnostics: &mut Vec<Diagnostic>,
    kind: &'static str,
    name: &CanonicalName,
    result: Result<Function>,
) -> Result<()> {
    match result {
        Ok(function) => methods.push(function),
        Err(Error::UnsupportedTarget { shape, .. } | Error::UnsupportedCAbi { shape }) => {
            diagnostics.push(Diagnostic::new(format!(
                "{kind} {}: {shape}",
                Name::new(name).pascal()?
            )));
        }
        Err(error) => return Err(error),
    }
    Ok(())
}

fn field_name(key: &FieldKey) -> Result<Identifier> {
    match key {
        FieldKey::Named(name) => Name::new(name).pascal(),
        FieldKey::Position(position) => Identifier::parse(format!("Field{position}")),
    }
}
