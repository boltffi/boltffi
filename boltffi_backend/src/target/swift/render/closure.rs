use boltffi_binding::{Closure, HandlePresence, Native};

use crate::{
    bridge::c::{CBridgeContract, Type as CType},
    core::{Error, RenderContext, Result},
    target::swift::{
        SwiftHost,
        name_style::Name,
        render::{
            SwiftType,
            callback::{CallbackError, ErrorDelivery, Parameter, ParameterSource, Return},
        },
        syntax::{ArgumentList, Expression, Identifier, Statement, TypeName},
    },
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClosureArgument {
    source: Identifier,
    ty: TypeName,
    carrier: TypeName,
    presence: HandlePresence,
    box_binding: Identifier,
    context: Identifier,
    call: Identifier,
    release: Identifier,
    parameters: Vec<Parameter>,
    returns: Return,
    error: CallbackError,
}

impl ClosureArgument {
    pub fn new(
        source_name: &Name,
        source: Identifier,
        closure: &Closure<Native>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Self> {
        if !matches!(
            closure.presence(),
            HandlePresence::Required | HandlePresence::Nullable
        ) {
            return Err(SwiftHost::unsupported("closure parameter presence"));
        }
        let callable = closure.invoke();
        let call = bridge
            .closure(closure.signature())
            .ok_or(Error::BrokenBridgeContract {
                bridge: SwiftHost::TARGET,
                invariant: "closure parameter has no C closure group",
            })?;
        let outcome = match call.returns() {
            outcome @ CType::Fallible(_) => Some(SwiftType::c_type(outcome)?),
            _ => None,
        };
        let error = CallbackError::from_error(
            callable.error(),
            outcome.clone(),
            ErrorDelivery::Result,
            bridge,
            context,
        )?;
        let parameters = callable
            .params()
            .iter()
            .enumerate()
            .map(|(index, parameter)| {
                Parameter::from_declaration(
                    parameter,
                    ParameterSource::Indexed(index),
                    bridge,
                    context,
                )
            })
            .collect::<Result<Vec<_>>>()?;
        let returns = Return::lowered(
            callable.returns(),
            outcome,
            ErrorDelivery::Result,
            bridge,
            context,
        )?;
        let ty = Self::closure_type(&parameters, &returns, &error);
        Ok(Self {
            source,
            ty,
            carrier: SwiftType::c_type(call.carrier())?,
            presence: closure.presence(),
            box_binding: source_name.generated("box")?,
            context: source_name.generated("context")?,
            call: source_name.generated("call")?,
            release: source_name.generated("release")?,
            parameters,
            returns,
            error,
        })
    }

    pub fn parameter_ty(&self) -> TypeName {
        match self.presence {
            HandlePresence::Nullable => self.ty.clone().optional_function_pointer(),
            _ => self.ty.clone().escaping(),
        }
    }

    pub fn arguments(&self) -> Vec<Expression> {
        let call = Expression::identifier(self.call.clone());
        let release = Expression::identifier(self.release.clone());
        let (call, release) = match self.presence {
            HandlePresence::Nullable => {
                let present = Expression::not_equal(&self.context, Expression::nil());
                (
                    Expression::conditional(&present, call, Expression::nil()),
                    Expression::conditional(present, release, Expression::nil()),
                )
            }
            _ => (call, release),
        };
        vec![Expression::call(
            &self.carrier,
            [
                Expression::labeled("call", call),
                Expression::labeled("context", Expression::identifier(self.context.clone())),
                Expression::labeled("release", release),
            ]
            .into_iter()
            .collect(),
        )]
    }

    pub fn wrap(&self, body: String, indent: &str) -> String {
        let implementation = match self.presence {
            HandlePresence::Nullable => Expression::new("implementation"),
            _ => Expression::identifier(self.source.clone()),
        };
        let box_value = Expression::call(self.box_type(), [implementation].into_iter().collect());
        let box_value = match self.presence {
            HandlePresence::Nullable => Expression::trailing_closure(
                Expression::member(&self.source, "map"),
                ArgumentList::default(),
                "implementation",
                box_value,
            ),
            _ => box_value,
        };
        let retained_box = match self.presence {
            HandlePresence::Nullable => Expression::new("closureBox"),
            _ => Expression::identifier(self.box_binding.clone()),
        };
        let retained_context = Expression::call(
            Expression::member(
                Expression::call(
                    Expression::member("Unmanaged", "passRetained"),
                    [retained_box].into_iter().collect(),
                ),
                "toOpaque",
            ),
            ArgumentList::default(),
        );
        let retained_context = match self.presence {
            HandlePresence::Nullable => Expression::trailing_closure(
                Expression::member(&self.box_binding, "map"),
                ArgumentList::default(),
                "closureBox",
                retained_context,
            ),
            _ => retained_context,
        };
        [
            Statement::let_value(&self.box_binding, box_value).indented(indent),
            Statement::let_value(&self.context, retained_context).indented(indent),
            self.call_statement(indent),
            self.release_statement(indent),
            body,
        ]
        .join("\n")
    }

    fn box_type(&self) -> TypeName {
        TypeName::new(format!("BoltFFIClosureBox<{}>", self.ty))
    }

    fn closure_type(parameters: &[Parameter], returns: &Return, error: &CallbackError) -> TypeName {
        let parameters = parameters
            .iter()
            .map(|parameter| parameter.public_type().clone());
        match error.public_type() {
            Some(error) => TypeName::closure(
                parameters,
                Some(TypeName::result(
                    returns
                        .public_type()
                        .cloned()
                        .unwrap_or_else(TypeName::void),
                    error.clone(),
                )),
            ),
            None => TypeName::closure(parameters, returns.public_type().cloned()),
        }
    }

    fn call_statement(&self, indent: &str) -> String {
        let bindings = std::iter::once("context".to_owned())
            .chain(
                self.parameters
                    .iter()
                    .flat_map(Parameter::closure_bindings)
                    .map(|(name, _)| name.to_string()),
            )
            .collect::<Vec<_>>()
            .join(", ");
        [
            format!(
                "{indent}let {}: @convention(c) ({}) -> {} = {{ {} in",
                self.call,
                self.c_parameter_types(),
                self.returns.c_type(),
                bindings
            ),
            self.call_body().indented(&format!("{indent}    ")),
            format!("{indent}}}"),
        ]
        .join("\n")
    }

    fn c_parameter_types(&self) -> String {
        std::iter::once(TypeName::new("UnsafeMutableRawPointer?"))
            .chain(
                self.parameters
                    .iter()
                    .flat_map(Parameter::closure_bindings)
                    .map(|(_, ty)| ty.clone()),
            )
            .map(|ty| ty.to_string())
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn call_body(&self) -> Statement {
        let implementation = Expression::member(
            Expression::call(
                Expression::member(
                    Expression::call(
                        Expression::member(
                            Expression::new(format!("Unmanaged<{}>", self.box_type())),
                            "fromOpaque",
                        ),
                        [Expression::forced("context")].into_iter().collect(),
                    ),
                    "takeUnretainedValue",
                ),
                ArgumentList::default(),
            ),
            "invoke",
        );
        let call = Expression::call(
            implementation,
            self.parameters.iter().map(Parameter::value).collect(),
        );
        Statement::new(
            self.parameters
                .iter()
                .flat_map(Parameter::setup)
                .chain(std::iter::once(self.error.statement(call, &self.returns)))
                .map(|statement| statement.to_string())
                .collect::<Vec<_>>()
                .join("\n"),
        )
    }

    fn release_statement(&self, indent: &str) -> String {
        [
            format!(
                "{indent}let {}: @convention(c) (UnsafeMutableRawPointer?) -> Void = {{ context in",
                self.release
            ),
            format!("{indent}    guard let context = context else {{ return }}"),
            format!(
                "{indent}    Unmanaged<{}>.fromOpaque(context).release()",
                self.box_type()
            ),
            format!("{indent}}}"),
        ]
        .join("\n")
    }
}
