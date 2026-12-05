use askama::Template as AskamaTemplate;
use boltffi_binding::{CallbackDecl, DirectValueType, ExecutionDecl, ReturnPlan, Wasm32, wasm32};

use crate::core::{Emitted, Error, RenderContext, Result};

use super::super::{
    codec::{Sizer, Writer},
    name_style::Name,
    primitive::Scalar,
    syntax::{
        ArgumentList, Expression, Identifier, InterfaceMemberName, MethodDeclaration, Statement,
        StringLiteral, TypeName,
    },
};

use super::{foreign_return::ForeignReturn, function::Function, imported::Parameter};

#[derive(AskamaTemplate)]
#[template(path = "target/typescript/callback.ts", escape = "none")]
pub struct Callback {
    name: TypeName,
    registry_name: StringLiteral,
    registry: Identifier,
    register: Identifier,
    unregister: Identifier,
    create_handle: Identifier,
    free_import: StringLiteral,
    clone_import: StringLiteral,
    methods: Vec<Method>,
    async_methods: Vec<AsyncMethod>,
    local: Option<Local>,
}

struct Method {
    method_lookup: Option<Expression>,
    name: InterfaceMemberName,
    import: StringLiteral,
    parameters: Vec<Parameter>,
    invocation: Expression,
    returns: ForeignReturn,
}

struct AsyncMethod {
    name: InterfaceMemberName,
    import: StringLiteral,
    complete: Identifier,
    parameters: Vec<Parameter>,
    public_return: TypeName,
    invocation: Expression,
    success_setup: Vec<Statement>,
    returns_void: bool,
    fallible: Option<AsyncFallible>,
}

struct AsyncFallible {
    error_setup: Vec<Statement>,
}

struct Local {
    proxy: TypeName,
    wrap: Identifier,
    finalizer: Identifier,
    free: Identifier,
    methods: Vec<MethodDeclaration>,
}

impl Callback {
    pub fn from_declaration(
        declaration: &CallbackDecl<Wasm32>,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        let name = Name::new(declaration.name());
        let ty = name.type_name();
        Ok(Self {
            registry_name: StringLiteral::new(&ty.to_string()),
            registry: Identifier::parse(format!("_{}Registry", name.identifier()?))?,
            register: Identifier::parse(format!("register{ty}"))?,
            unregister: Identifier::parse(format!("unregister{ty}"))?,
            create_handle: Identifier::parse(
                declaration.protocol().create_handle().name().as_str(),
            )?,
            free_import: StringLiteral::new(declaration.protocol().free().name().as_str()),
            clone_import: StringLiteral::new(declaration.protocol().clone_import().name().as_str()),
            methods: declaration
                .protocol()
                .methods()
                .iter()
                .filter(|method| {
                    matches!(method.callable().execution(), ExecutionDecl::Synchronous(_))
                })
                .map(|method| Method::from_declaration(method, context))
                .collect::<Result<Vec<_>>>()?,
            async_methods: declaration
                .protocol()
                .methods()
                .iter()
                .filter(|method| {
                    matches!(
                        method.callable().execution(),
                        ExecutionDecl::Asynchronous(_)
                    )
                })
                .map(|method| AsyncMethod::from_declaration(method, context))
                .collect::<Result<Vec<_>>>()?,
            local: declaration
                .local_protocol()
                .map(|protocol| Local::from_protocol(protocol, &ty, context))
                .transpose()?,
            name: ty,
        })
    }

    pub fn render(&self) -> Result<Emitted> {
        Ok(Emitted::primary(AskamaTemplate::render(self)?))
    }
}

impl Local {
    fn from_protocol(
        protocol: &boltffi_binding::CallbackLocalProtocol<Wasm32>,
        name: &TypeName,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        let target = |function: &boltffi_binding::CallbackLocalFunction| {
            function
                .segments()
                .last()
                .map(|segment| Identifier::parse(segment.as_str()))
                .transpose()?
                .ok_or(Error::UnsupportedTarget {
                    target: "typescript",
                    shape: "callback local target",
                })
        };
        Ok(Self {
            proxy: TypeName::named(format!("{name}Proxy")),
            wrap: Identifier::parse(format!("wrap{name}"))?,
            finalizer: Identifier::parse(format!("_{name}Finalizer"))?,
            free: target(protocol.free())?,
            methods: protocol
                .methods()
                .iter()
                .map(|method| Function::callback_method(method, context))
                .collect::<Result<Vec<_>>>()?,
        })
    }
}

impl Method {
    fn transfers_classes(&self) -> bool {
        self.method_lookup.is_some()
    }

    fn from_declaration(
        method: &boltffi_binding::ImportedMethodDecl<Wasm32, boltffi_binding::ImportSymbol>,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        if !matches!(method.callable().execution(), ExecutionDecl::Synchronous(_)) {
            return Err(Self::unsupported("callback method execution"));
        }
        let returns = ForeignReturn::new(
            method.callable().returns().plan(),
            method.callable().error(),
            context,
        )?;
        let mut parameters = method
            .callable()
            .params()
            .iter()
            .map(|parameter| Parameter::from_declaration(parameter, context))
            .collect::<Result<Vec<_>>>()?;
        let transfers_classes = parameters
            .iter()
            .any(|parameter| parameter.class_release.is_some());
        if transfers_classes {
            parameters
                .iter_mut()
                .enumerate()
                .filter(|(_, parameter)| parameter.class_release.is_none())
                .try_for_each(|(index, parameter)| {
                    let local = Identifier::parse(format!("__boltffiArgument{index}"))?;
                    parameter.setup.push(Statement::constant(
                        local.clone(),
                        parameter.argument.clone(),
                    ));
                    parameter.argument = Expression::identifier(local);
                    Ok::<_, Error>(())
                })?;
        }
        let callback = Expression::identifier(Identifier::known("callback"));
        let member = Name::new(method.name()).member()?;
        let arguments = parameters
            .iter()
            .map(|parameter| parameter.argument.clone());
        let method_lookup =
            transfers_classes.then(|| Expression::member(callback.clone(), &member));
        let invocation = match method_lookup {
            Some(_) => Expression::call(
                Expression::identifier(Identifier::known("__boltffiInvoke")),
                Identifier::known("call"),
                std::iter::once(callback)
                    .chain(arguments)
                    .collect::<ArgumentList>(),
            ),
            None => Expression::call_member(callback, &member, arguments.collect::<ArgumentList>()),
        };
        Ok(Self {
            method_lookup,
            name: InterfaceMemberName::new(Name::new(method.name()).member()?),
            import: StringLiteral::new(method.target().name().as_str()),
            parameters,
            invocation,
            returns,
        })
    }

    fn unsupported(shape: &'static str) -> Error {
        Error::UnsupportedTarget {
            target: "typescript",
            shape,
        }
    }
}

impl AsyncMethod {
    fn from_declaration(
        method: &boltffi_binding::ImportedMethodDecl<Wasm32, boltffi_binding::ImportSymbol>,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        let ExecutionDecl::Asynchronous(wasm32::AsyncProtocol::CallbackCompletion { complete }) =
            method.callable().execution()
        else {
            return Err(Method::unsupported("callback async protocol"));
        };
        let parameters = method
            .callable()
            .params()
            .iter()
            .map(|parameter| Parameter::from_declaration(parameter, context))
            .collect::<Result<Vec<_>>>()?;
        let invocation = Expression::call_member(
            Expression::identifier(Identifier::known("callback")),
            &Name::new(method.name()).member()?,
            parameters
                .iter()
                .map(|parameter| parameter.argument.clone())
                .collect::<ArgumentList>(),
        );
        let (public_return, success_setup, returns_void, fallible) = match method.callable().error()
        {
            boltffi_binding::ErrorDecl::None(_) => {
                let (public_return, success_setup, returns_void) = Self::completion_return(
                    method.callable().returns().plan(),
                    Expression::identifier(Identifier::known("result")),
                    context,
                )?;
                (public_return, success_setup, returns_void, None)
            }
            boltffi_binding::ErrorDecl::EncodedViaReturnSlot {
                ty: error_type,
                codec: error_codec,
                shape: wasm32::BufferShape::Buffer,
            } => {
                let (success, success_setup, returns_void) = Self::completion_return(
                    method.callable().returns().plan(),
                    Expression::identifier(Identifier::known("success")),
                    context,
                )?;
                let error = super::Type::from_ref(error_type, context)?;
                (
                    TypeName::union(
                        success.clone(),
                        TypeName::union(
                            TypeName::generic("WireResult", [success, error]),
                            TypeName::named("Error"),
                        ),
                    ),
                    success_setup,
                    returns_void,
                    Some(AsyncFallible {
                        error_setup: Self::encoding(
                            error_codec,
                            Expression::identifier(Identifier::known("error")),
                            context,
                        )?,
                    }),
                )
            }
            _ => return Err(Method::unsupported("callback async error")),
        };
        Ok(Self {
            name: InterfaceMemberName::new(Name::new(method.name()).member()?),
            import: StringLiteral::new(method.target().name().as_str()),
            complete: Identifier::parse(complete.name().as_str())?,
            parameters,
            public_return,
            invocation,
            success_setup,
            returns_void,
            fallible,
        })
    }

    fn completion_return(
        plan: &ReturnPlan<Wasm32, boltffi_binding::IntoRust>,
        value: Expression,
        context: &RenderContext<Wasm32>,
    ) -> Result<(TypeName, Vec<Statement>, bool)> {
        match plan {
            ReturnPlan::Void => Ok((TypeName::void(), Vec::new(), true)),
            ReturnPlan::DirectViaReturnSlot {
                ty: DirectValueType::Primitive(primitive),
            } => {
                let scalar = Scalar::new(*primitive)?;
                let writer = Identifier::known("resultWriter");
                Ok((
                    scalar.ty(),
                    vec![
                        Statement::constant(
                            writer.clone(),
                            Expression::call(
                                Expression::identifier(Identifier::known("_module")),
                                Identifier::known("allocWriter"),
                                [Expression::integer(primitive.byte_size::<Wasm32>().get())]
                                    .into_iter()
                                    .collect::<ArgumentList>(),
                            ),
                        ),
                        Statement::expression(Expression::call(
                            Expression::identifier(writer),
                            scalar.write_method(),
                            [value].into_iter().collect::<ArgumentList>(),
                        )),
                    ],
                    false,
                ))
            }
            ReturnPlan::EncodedViaReturnSlot {
                ty,
                codec,
                shape: wasm32::BufferShape::Buffer,
            } => Ok((
                super::Type::from_ref(ty, context)?,
                Self::encoding(codec, value, context)?,
                false,
            )),
            ReturnPlan::DirectViaReturnSlot {
                ty: DirectValueType::Record(id),
            } => Ok((
                context
                    .record(*id)
                    .map(|record| Name::new(record.name()).type_name())
                    .ok_or_else(|| Method::unsupported("callback record without declaration"))?,
                Self::record_encoding(*id, value, context)?,
                false,
            )),
            _ => Err(Method::unsupported("callback async return")),
        }
    }

    fn encoding(
        codec: &boltffi_binding::WritePlan,
        value: Expression,
        context: &RenderContext<Wasm32>,
    ) -> Result<Vec<Statement>> {
        let size = codec.size_with(&mut Sizer::new(value.clone(), context))?;
        let writer = Identifier::known("resultWriter");
        let writes = codec
            .render_with(&mut Writer::new(writer.clone(), value, context))
            .into_iter()
            .collect::<Result<Vec<_>>>()?;
        Ok(std::iter::once(Statement::constant(
            writer,
            Expression::call(
                Expression::identifier(Identifier::known("_module")),
                Identifier::known("allocWriter"),
                [size.into_expression()]
                    .into_iter()
                    .collect::<ArgumentList>(),
            ),
        ))
        .chain(writes.into_iter().map(|write| write.into_statement()))
        .collect())
    }

    fn record_encoding(
        id: boltffi_binding::RecordId,
        value: Expression,
        context: &RenderContext<Wasm32>,
    ) -> Result<Vec<Statement>> {
        let record = context
            .record(id)
            .ok_or_else(|| Method::unsupported("callback record without declaration"))?;
        let boltffi_binding::RecordDecl::Direct(record) = record else {
            return Err(Method::unsupported("encoded callback direct record"));
        };
        let writer = Identifier::known("resultWriter");
        Ok(vec![
            Statement::constant(
                writer.clone(),
                Expression::call(
                    Expression::identifier(Identifier::known("_module")),
                    Identifier::known("allocWriter"),
                    [Expression::integer(record.layout().size().get())]
                        .into_iter()
                        .collect(),
                ),
            ),
            Statement::expression(Expression::call(
                Expression::identifier(Name::new(record.name()).codec_identifier()?),
                Identifier::known("encode"),
                [Expression::identifier(writer), value]
                    .into_iter()
                    .collect(),
            )),
        ])
    }
}
