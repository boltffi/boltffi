mod params;
mod returns;

pub use params::lower_param;
pub use returns::lower_return;

use boltffi_ast::{
    BaseTrait, CanonicalName as SourceName, ClassId, ConstantOwner as SourceConstantOwner,
    ExecutionKind, FnSig, FnTrait, FunctionDef, MethodDef, ParameterDef, Receiver,
    RecordId as SourceRecordId, ReturnDef, SourceContract, TraitBounds, TraitId, TypeExpr,
};

use crate::{
    Body, Closure, ClosureForm, ClosureRegistration, ClosureSignature, DirectVectorElementType,
    DirectVectorPrimitive, EnumId, HandlePresence, Primitive, Receive, Signature,
};

use super::{
    LowerError, enums, error::UnsupportedType, ids::DeclarationIds, index::Index,
    records::RecordCrossing, surface::SurfaceLower, symbol::SymbolAllocator,
};

/// Names the declaration that owns a callable.
///
/// Used to resolve `Self` inside parameter and return types and to
/// drive the symbol-naming convention. Carries a borrow into the
/// source AST so the lowering pass does not duplicate identity.
#[derive(Clone, Copy)]
pub enum CallableOwner<'src> {
    /// Owned by a record.
    Record(&'src boltffi_ast::RecordDef),
    /// Owned by an enum.
    Enum(&'src boltffi_ast::EnumDef),
    /// Owned by a class.
    Class(&'src boltffi_ast::ClassDef),
    /// Owned by a trait.
    Trait(&'src boltffi_ast::TraitDef),
    /// A top-level free function. Free functions have no `Self` and no
    /// owning type, so type-expression substitution rejects any `Self`
    /// reference encountered in this position.
    Function,
}

impl<'src> CallableOwner<'src> {
    pub fn from_constant(
        index: &'src Index<'src>,
        owner: Option<&SourceConstantOwner>,
    ) -> Result<Self, LowerError> {
        match owner {
            Some(SourceConstantOwner::Record(id)) => index
                .record(id)
                .map(Self::Record)
                .ok_or_else(|| LowerError::unknown_record(id)),
            Some(SourceConstantOwner::Enum(id)) => index
                .enumeration(id)
                .map(Self::Enum)
                .ok_or_else(|| LowerError::unknown_enum(id)),
            Some(SourceConstantOwner::Class(id)) => index
                .class(id)
                .map(Self::Class)
                .ok_or_else(|| LowerError::unknown_class(id)),
            None => Ok(Self::Function),
        }
    }

    fn self_type_expr(self) -> Result<boltffi_ast::TypeExpr, LowerError> {
        match self {
            Self::Record(record) => Ok(boltffi_ast::TypeExpr::record(
                record.id.clone(),
                boltffi_ast::Path::single("Self"),
            )),
            Self::Enum(enumeration) => Ok(boltffi_ast::TypeExpr::enumeration(
                enumeration.id.clone(),
                boltffi_ast::Path::single("Self"),
            )),
            Self::Class(class) => Ok(boltffi_ast::TypeExpr::class(
                class.id.clone(),
                boltffi_ast::Path::single("Self"),
            )),
            Self::Trait(_) => Err(LowerError::unsupported_type(
                UnsupportedType::SelfInCallbackTrait,
            )),
            Self::Function => Err(LowerError::unsupported_type(UnsupportedType::SelfType)),
        }
    }

    pub fn owns_type_expr(self, type_expr: &boltffi_ast::TypeExpr) -> bool {
        match (self, type_expr) {
            (Self::Trait(_) | Self::Function, boltffi_ast::TypeExpr::SelfType) => false,
            (_, boltffi_ast::TypeExpr::SelfType) => true,
            (Self::Record(record), boltffi_ast::TypeExpr::Record { id, .. }) => id == &record.id,
            (Self::Enum(enumeration), boltffi_ast::TypeExpr::Enum { id, .. }) => {
                id == &enumeration.id
            }
            (Self::Class(class), boltffi_ast::TypeExpr::Class { id, .. }) => id == &class.id,
            (
                Self::Trait(source_trait),
                boltffi_ast::TypeExpr::ImplTrait(bounds) | boltffi_ast::TypeExpr::Dyn(bounds),
            ) => match &bounds.base {
                boltffi_ast::BaseTrait::Named { id, .. } => id == &source_trait.id,
                boltffi_ast::BaseTrait::Function(_) => false,
            },
            _ => false,
        }
    }
}

enum ValueSpecialization {
    ScalarOption(Primitive, Option<EnumId>),
    DirectVector(DirectVectorElementType),
}

impl ValueSpecialization {
    fn from_return<S: SurfaceLower>(
        index: &Index,
        ids: &DeclarationIds,
        type_expr: &TypeExpr,
        body: Body,
    ) -> Result<Option<Self>, LowerError> {
        if let Some(specialized) =
            Self::from_parameter::<S>(index, ids, type_expr, Receive::ByValue)?
        {
            return Ok(Some(specialized));
        }
        // Returns produced by Rust additionally fold an optional C-style enum
        // into the scalar slot. Params keep the wire encoding, and so do
        // callback returns, whose Rust side still decodes a buffer.
        let TypeExpr::Option(inner) = type_expr else {
            return Ok(None);
        };
        if body == Body::Foreign {
            return Ok(None);
        }
        Ok(Self::scalar_option_enum::<S>(index, ids, inner)?
            .map(|(primitive, target)| Self::ScalarOption(primitive, Some(target))))
    }

    fn from_parameter<S: SurfaceLower>(
        index: &Index,
        ids: &DeclarationIds,
        type_expr: &TypeExpr,
        receive: Receive,
    ) -> Result<Option<Self>, LowerError> {
        match (type_expr, receive) {
            (TypeExpr::Option(inner), Receive::ByValue) => Ok(Self::primitive(inner)
                .and_then(S::scalar_option)
                .map(|primitive| Self::ScalarOption(primitive, None))),
            (TypeExpr::Vec(inner), Receive::ByValue) => {
                Self::direct_vector_element(index, ids, inner)
                    .map(|element| element.map(Self::DirectVector))
            }
            (TypeExpr::Slice(inner), Receive::ByMutRef)
                if S::writable_byte_slice_is_direct_vector()
                    && Self::primitive(inner) == Some(Primitive::U8) =>
            {
                Ok(Some(Self::DirectVector(
                    DirectVectorElementType::Primitive(DirectVectorPrimitive::writable_bytes()),
                )))
            }
            (TypeExpr::Slice(inner), Receive::ByRef | Receive::ByMutRef) => {
                Ok(Self::primitive(inner)
                    .and_then(DirectVectorElementType::primitive)
                    .map(Self::DirectVector))
            }
            _ => Ok(None),
        }
    }

    /// A C-style enum crosses as its discriminant, so an `Option` of one can
    /// ride the scalar slot instead of being wire-encoded.
    fn scalar_option_enum<S: SurfaceLower>(
        index: &Index,
        ids: &DeclarationIds,
        type_expr: &TypeExpr,
    ) -> Result<Option<(Primitive, EnumId)>, LowerError> {
        let TypeExpr::Enum { id, .. } = type_expr else {
            return Ok(None);
        };
        let Some(repr) = index.enumeration(id).and_then(enums::c_style_repr) else {
            return Ok(None);
        };
        let Some(primitive) = S::scalar_option_enum(repr) else {
            return Ok(None);
        };
        Ok(Some((primitive, ids.enumeration(id)?)))
    }

    fn primitive(type_expr: &TypeExpr) -> Option<Primitive> {
        if let TypeExpr::Primitive(primitive) = type_expr {
            Some(Primitive::from(*primitive))
        } else {
            None
        }
    }

    fn direct_vector_element(
        index: &Index,
        ids: &DeclarationIds,
        type_expr: &TypeExpr,
    ) -> Result<Option<DirectVectorElementType>, LowerError> {
        let memory_record = index.is_memory_record(type_expr)?;
        match type_expr {
            TypeExpr::Primitive(primitive) => Ok(DirectVectorElementType::primitive(
                Primitive::from(*primitive),
            )),
            TypeExpr::Record { id, .. } if memory_record => {
                Ok(Some(DirectVectorElementType::record(ids.record(id)?)))
            }
            _ => Ok(None),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Flow {
    IntoRust,
    OutOfRust,
}

impl Flow {
    pub fn of_params(body: Body) -> Self {
        match body {
            Body::Rust => Self::IntoRust,
            Body::Foreign => Self::OutOfRust,
        }
    }

    pub fn of_returns(body: Body) -> Self {
        match body {
            Body::Rust => Self::OutOfRust,
            Body::Foreign => Self::IntoRust,
        }
    }
}

pub fn lower_exported_method<S: SurfaceLower>(
    index: &Index,
    ids: &DeclarationIds,
    allocator: &mut SymbolAllocator,
    owner: CallableOwner,
    method: &MethodDef,
    start_symbol_name: &str,
) -> Result<Signature<S>, LowerError> {
    allocator.enter_callable(start_symbol_name);
    signature::<S>(
        index,
        ids,
        allocator,
        Callable {
            owner,
            body: Body::Rust,
            receiver: lower_receiver(method.receiver),
            parameters: &method.parameters,
            returns: &method.returns,
        },
        |allocator| lower_execution::<S>(allocator, method.execution, start_symbol_name),
    )
}

pub fn lower_imported_method<S: SurfaceLower>(
    index: &Index,
    ids: &DeclarationIds,
    allocator: &mut SymbolAllocator,
    owner: CallableOwner,
    method: &MethodDef,
    execution: Option<S::AsyncProtocol>,
) -> Result<Signature<S>, LowerError> {
    signature::<S>(
        index,
        ids,
        allocator,
        Callable {
            owner,
            body: Body::Foreign,
            receiver: lower_receiver(method.receiver),
            parameters: &method.parameters,
            returns: &method.returns,
        },
        |_| Ok(execution),
    )
}

pub fn lower_local_callback_method<S: SurfaceLower>(
    index: &Index,
    ids: &DeclarationIds,
    allocator: &mut SymbolAllocator,
    owner: CallableOwner,
    method: &MethodDef,
) -> Result<Signature<S>, LowerError> {
    signature::<S>(
        index,
        ids,
        allocator,
        Callable {
            owner,
            body: Body::Rust,
            receiver: None,
            parameters: &method.parameters,
            returns: &method.returns,
        },
        |_| Ok(None),
    )
}

pub fn lower_function<S: SurfaceLower>(
    index: &Index,
    ids: &DeclarationIds,
    allocator: &mut SymbolAllocator,
    function: &FunctionDef,
    start_symbol_name: &str,
) -> Result<Signature<S>, LowerError> {
    allocator.enter_callable(start_symbol_name);
    signature::<S>(
        index,
        ids,
        allocator,
        Callable {
            owner: CallableOwner::Function,
            body: Body::Rust,
            receiver: None,
            parameters: &function.parameters,
            returns: &function.returns,
        },
        |allocator| lower_execution::<S>(allocator, function.execution, start_symbol_name),
    )
}

pub fn lower_constant_accessor<S: SurfaceLower>(
    index: &Index,
    ids: &DeclarationIds,
    allocator: &mut SymbolAllocator,
    owner: CallableOwner<'_>,
    type_expr: &TypeExpr,
    accessor_symbol_name: &str,
) -> Result<Signature<S>, LowerError> {
    allocator.enter_callable(accessor_symbol_name);
    signature::<S>(
        index,
        ids,
        allocator,
        Callable {
            owner,
            body: Body::Rust,
            receiver: None,
            parameters: &[],
            returns: &ReturnDef::value(type_expr.clone()),
        },
        |_| Ok(None),
    )
}

struct Callable<'src> {
    owner: CallableOwner<'src>,
    body: Body,
    receiver: Option<Receive>,
    parameters: &'src [ParameterDef],
    returns: &'src ReturnDef,
}

fn signature<S: SurfaceLower>(
    index: &Index,
    ids: &DeclarationIds,
    allocator: &mut SymbolAllocator,
    callable: Callable<'_>,
    execution: impl FnOnce(&mut SymbolAllocator) -> Result<Option<S::AsyncProtocol>, LowerError>,
) -> Result<Signature<S>, LowerError> {
    let Callable {
        owner,
        body,
        receiver,
        parameters,
        returns,
    } = callable;
    let params = params::lower::<S>(index, ids, allocator, owner, body, parameters)?;
    let (returns, error) = returns::lower::<S>(index, ids, allocator, owner, body, returns)?;
    let execution = execution(allocator)?;
    Ok(Signature::new(
        body, receiver, params, returns, error, execution,
    )?)
}

fn closure<S: SurfaceLower>(
    index: &Index,
    ids: &DeclarationIds,
    allocator: &mut SymbolAllocator,
    closure: ClosureSource,
    flow: Flow,
) -> Result<Closure<S>, LowerError> {
    let parameters = closure
        .signature
        .parameters
        .iter()
        .enumerate()
        .map(|(position, type_expr)| {
            ParameterDef::value(
                SourceName::single(format!("arg{position}")),
                type_expr.clone(),
            )
        })
        .collect::<Vec<_>>();
    let body = match flow {
        Flow::IntoRust => Body::Foreign,
        Flow::OutOfRust => Body::Rust,
    };
    let invoke = signature::<S>(
        index,
        ids,
        allocator,
        Callable {
            owner: CallableOwner::Function,
            body,
            receiver: None,
            parameters: &parameters,
            returns: &closure.signature.returns,
        },
        |_| Ok(None),
    )?;
    let registration = match flow {
        Flow::IntoRust => {
            ClosureRegistration::Incoming(S::incoming_closure_registration(closure.signature)?)
        }
        Flow::OutOfRust => {
            ClosureRegistration::Outgoing(S::outgoing_closure_registration(allocator)?)
        }
    };
    Ok(Closure::new(
        closure.form,
        ClosureSignature::from_fn_signature(closure.signature),
        closure.presence,
        registration,
        invoke,
    ))
}

fn lower_execution<S: SurfaceLower>(
    allocator: &mut SymbolAllocator,
    execution: ExecutionKind,
    start_symbol_name: &str,
) -> Result<Option<S::AsyncProtocol>, LowerError> {
    match execution {
        ExecutionKind::Sync => Ok(None),
        ExecutionKind::Async => S::build_protocol(allocator, start_symbol_name).map(Some),
    }
}

fn lower_receiver(receiver: Receiver) -> Option<Receive> {
    match receiver {
        Receiver::None => None,
        Receiver::Shared => Some(Receive::ByRef),
        Receiver::Mutable => Some(Receive::ByMutRef),
        Receiver::Owned => Some(Receive::ByValue),
    }
}

#[derive(Clone, Copy)]
struct ClosureSource<'source> {
    form: ClosureForm,
    signature: &'source FnSig,
    presence: HandlePresence,
}

impl<'source> ClosureSource<'source> {
    fn from_type_expr(type_expr: &'source TypeExpr) -> Option<Self> {
        Self::required(type_expr).or_else(|| match type_expr {
            TypeExpr::Option(inner) => Self::required(inner).map(Self::nullable),
            _ => None,
        })
    }

    fn required(type_expr: &'source TypeExpr) -> Option<Self> {
        match type_expr {
            TypeExpr::FnPtr(signature) => Some(Self {
                form: ClosureForm::FunctionPointer,
                signature,
                presence: HandlePresence::Required,
            }),
            TypeExpr::ImplTrait(bounds) => match &bounds.base {
                BaseTrait::Function(function_trait) => Some(Self {
                    form: ClosureForm::from(function_trait.kind),
                    signature: &function_trait.signature,
                    presence: HandlePresence::Required,
                }),
                BaseTrait::Named { .. } => None,
            },
            TypeExpr::Boxed(inner) => match inner.as_ref() {
                TypeExpr::Dyn(bounds) => match &bounds.base {
                    BaseTrait::Function(function_trait) => Some(Self {
                        form: ClosureForm::from(function_trait.kind),
                        signature: &function_trait.signature,
                        presence: HandlePresence::Required,
                    }),
                    BaseTrait::Named { .. } => None,
                },
                _ => None,
            },
            _ => None,
        }
    }

    fn nullable(mut self) -> Self {
        self.presence = HandlePresence::Nullable;
        self
    }
}

#[derive(Clone, Copy)]
struct ClassHandleSource<'source> {
    id: &'source ClassId,
    presence: HandlePresence,
}

impl<'source> ClassHandleSource<'source> {
    fn from_type_expr(type_expr: &'source TypeExpr) -> Option<Self> {
        Self::required(type_expr).or_else(|| match type_expr {
            TypeExpr::Option(inner) => Self::required(inner).map(Self::nullable),
            _ => None,
        })
    }

    fn required(type_expr: &'source TypeExpr) -> Option<Self> {
        match type_expr {
            TypeExpr::Class { id, .. } => Some(Self {
                id,
                presence: HandlePresence::Required,
            }),
            _ => None,
        }
    }

    fn nullable(mut self) -> Self {
        self.presence = HandlePresence::Nullable;
        self
    }
}

#[derive(Clone, Copy)]
struct CallbackHandleSource<'source> {
    id: &'source TraitId,
    presence: HandlePresence,
}

impl<'source> CallbackHandleSource<'source> {
    fn from_type_expr(type_expr: &'source TypeExpr) -> Option<Self> {
        Self::required(type_expr).or_else(|| match type_expr {
            TypeExpr::Option(inner) => Self::required(inner).map(Self::nullable),
            _ => None,
        })
    }

    fn bare_dyn(type_expr: &'source TypeExpr) -> Option<Self> {
        match type_expr {
            TypeExpr::Dyn(bounds) => match &bounds.base {
                BaseTrait::Named { id, .. } => Some(Self {
                    id,
                    presence: HandlePresence::Required,
                }),
                BaseTrait::Function(_) => None,
            },
            _ => None,
        }
    }

    fn required(type_expr: &'source TypeExpr) -> Option<Self> {
        match type_expr {
            TypeExpr::ImplTrait(bounds) => match &bounds.base {
                BaseTrait::Named { id, .. } => Some(Self {
                    id,
                    presence: HandlePresence::Required,
                }),
                BaseTrait::Function(_) => None,
            },
            TypeExpr::Boxed(inner) | TypeExpr::Arc(inner) => match inner.as_ref() {
                TypeExpr::Dyn(bounds) => match &bounds.base {
                    BaseTrait::Named { id, .. } => Some(Self {
                        id,
                        presence: HandlePresence::Required,
                    }),
                    BaseTrait::Function(_) => None,
                },
                _ => None,
            },
            _ => None,
        }
    }

    fn nullable(mut self) -> Self {
        self.presence = HandlePresence::Nullable;
        self
    }
}

/// Substitutes occurrences of [`TypeExpr::SelfType`] with the owner's
/// concrete type expression.
///
/// Walks the expression once. Other `Self`-shaped sub-expressions
/// (`Vec<Self>`, `Option<Self>`, tuple elements, map keys/values,
/// closure parameters and returns, optional/sequence inner) all
/// recurse so a method like `fn neighbours(&self) -> Vec<Self>`
/// resolves correctly.
pub fn substitute_self_type(
    owner: CallableOwner,
    type_expr: &boltffi_ast::TypeExpr,
) -> Result<boltffi_ast::TypeExpr, LowerError> {
    use boltffi_ast::TypeExpr;
    Ok(match type_expr {
        TypeExpr::SelfType => owner.self_type_expr()?,
        TypeExpr::Vec(inner) => TypeExpr::Vec(Box::new(substitute_self_type(owner, inner)?)),
        TypeExpr::Slice(inner) => TypeExpr::Slice(Box::new(substitute_self_type(owner, inner)?)),
        TypeExpr::Option(inner) => TypeExpr::Option(Box::new(substitute_self_type(owner, inner)?)),
        TypeExpr::Boxed(inner) => TypeExpr::Boxed(Box::new(substitute_self_type(owner, inner)?)),
        TypeExpr::Arc(inner) => TypeExpr::Arc(Box::new(substitute_self_type(owner, inner)?)),
        TypeExpr::Tuple(elements) => TypeExpr::Tuple(
            elements
                .iter()
                .map(|element| substitute_self_type(owner, element))
                .collect::<Result<Vec<_>, LowerError>>()?,
        ),
        TypeExpr::Map { kind, key, value } => TypeExpr::Map {
            kind: *kind,
            key: Box::new(substitute_self_type(owner, key)?),
            value: Box::new(substitute_self_type(owner, value)?),
        },
        TypeExpr::Result { ok, err } => TypeExpr::Result {
            ok: Box::new(substitute_self_type(owner, ok)?),
            err: Box::new(substitute_self_type(owner, err)?),
        },
        TypeExpr::FnPtr(signature) => {
            TypeExpr::FnPtr(Box::new(substitute_self_signature(owner, signature)?))
        }
        TypeExpr::Dyn(bound) => TypeExpr::Dyn(substitute_self_trait_bound(owner, bound)?),
        TypeExpr::ImplTrait(bound) => {
            TypeExpr::ImplTrait(substitute_self_trait_bound(owner, bound)?)
        }
        TypeExpr::Primitive(_)
        | TypeExpr::Unit
        | TypeExpr::String
        | TypeExpr::Str
        | TypeExpr::InternedString { .. }
        | TypeExpr::Builtin(_)
        | TypeExpr::Record { .. }
        | TypeExpr::Enum { .. }
        | TypeExpr::Class { .. }
        | TypeExpr::Custom { .. }
        | TypeExpr::Parameter(_) => type_expr.clone(),
    })
}

fn substitute_self_signature(owner: CallableOwner, signature: &FnSig) -> Result<FnSig, LowerError> {
    Ok(FnSig::new(
        signature
            .parameters
            .iter()
            .map(|parameter| substitute_self_type(owner, parameter))
            .collect::<Result<Vec<_>, LowerError>>()?,
        match &signature.returns {
            ReturnDef::Void => ReturnDef::Void,
            ReturnDef::Value(value) => ReturnDef::Value(substitute_self_type(owner, value)?),
        },
    ))
}

fn substitute_self_trait_bound(
    owner: CallableOwner,
    bounds: &TraitBounds,
) -> Result<TraitBounds, LowerError> {
    let base = match &bounds.base {
        BaseTrait::Named { .. } => bounds.base.clone(),
        BaseTrait::Function(function_trait) => BaseTrait::Function(Box::new(FnTrait::new(
            function_trait.kind,
            substitute_self_signature(owner, &function_trait.signature)?,
        ))),
    };
    Ok(TraitBounds::new(base, bounds.bounds.clone()))
}

pub fn against<Lowered>(
    source: &SourceContract,
    decided: &[(SourceRecordId, RecordCrossing)],
    lower: impl FnOnce(&Index, &DeclarationIds) -> Result<Lowered, LowerError>,
) -> Result<Lowered, LowerError> {
    let ids = DeclarationIds::from_source(source)?;
    lower(&Index::new(source).deciding(decided), &ids)
}

#[cfg(test)]
mod tests {
    use boltffi_ast::{PackageInfo, Primitive as SourcePrimitive, SourceContract, TypeExpr};

    use super::{lower_param, lower_return};
    use crate::{Crossing, DirectVectorElementType, Native, Primitive, Receive, Wasm32};

    fn no_declarations() -> SourceContract {
        SourceContract::new(PackageInfo::new("demo", None))
    }

    #[test]
    fn a_vector_of_numbers_is_received_as_direct_elements() {
        let readings = TypeExpr::Vec(Box::new(TypeExpr::Primitive(SourcePrimitive::F64)));

        let plan =
            lower_param::<Native>(&no_declarations(), &[], &readings, Receive::ByValue).unwrap();

        assert!(matches!(
            plan,
            Crossing::DirectVec { element, .. }
                if element == DirectVectorElementType::primitive(Primitive::F64).unwrap()
        ));
    }

    #[test]
    fn an_optional_number_follows_its_surface() {
        let wide = TypeExpr::Option(Box::new(TypeExpr::Primitive(SourcePrimitive::I64)));

        let native =
            lower_param::<Native>(&no_declarations(), &[], &wide, Receive::ByValue).unwrap();
        let wasm32 =
            lower_param::<Wasm32>(&no_declarations(), &[], &wide, Receive::ByValue).unwrap();

        assert!(matches!(native, Crossing::ScalarOption { .. }));
        assert!(matches!(wasm32, Crossing::Encoded(_)));
    }

    #[test]
    fn unit_is_only_returned() {
        assert!(
            lower_param::<Native>(&no_declarations(), &[], &TypeExpr::Unit, Receive::ByValue)
                .is_err()
        );
        assert!(matches!(
            lower_return::<Native>(&no_declarations(), &TypeExpr::Unit),
            Ok(None)
        ));
    }
}
