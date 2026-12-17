use boltffi_ast::{ReturnDef, SourceContract, TypeExpr};

use crate::{Body, Crossing, DirectValueType, Encoded, HandleTarget, Primitive, ValueRef};

use super::super::{
    LowerError, codecs, enums,
    error::{SourcePosition, UnsupportedType},
    ids::DeclarationIds,
    index::Index,
    surface::SurfaceLower,
    symbol::SymbolAllocator,
    types,
};
use super::{
    CallableOwner, CallbackHandleSource, ClassHandleSource, ClosureSource, Flow,
    ValueSpecialization, substitute_self_type,
};

pub type Lowered<S> = (Option<Crossing<S>>, Option<Encoded<S>>);

pub fn lower<S: SurfaceLower>(
    index: &Index,
    ids: &DeclarationIds,
    allocator: &mut SymbolAllocator,
    owner: CallableOwner,
    body: Body,
    return_def: &ReturnDef,
) -> Result<Lowered<S>, LowerError> {
    lower_def::<S>(index, ids, allocator, owner, body, return_def)
        .map_err(|error| error.at(SourcePosition::Return))
}

fn lower_def<S: SurfaceLower>(
    index: &Index,
    ids: &DeclarationIds,
    allocator: &mut SymbolAllocator,
    owner: CallableOwner,
    body: Body,
    return_def: &ReturnDef,
) -> Result<Lowered<S>, LowerError> {
    match return_def {
        ReturnDef::Void => Ok((None, None)),
        ReturnDef::Value(TypeExpr::Result { ok, err }) => {
            let ok = substitute_self_type(owner, ok)?;
            let err = substitute_self_type(owner, err)?;
            let success = lower_plain_return::<S>(index, ids, allocator, body, &ok)?;
            let error = lower_error::<S>(index, ids, &err)?;
            Ok((success, Some(error)))
        }
        ReturnDef::Value(TypeExpr::Unit) => Err(LowerError::unsupported_type(
            UnsupportedType::UnitInValuePosition,
        )),
        ReturnDef::Value(type_expr) => {
            let type_expr = substitute_self_type(owner, type_expr)?;
            let success = lower_plain_return::<S>(index, ids, allocator, body, &type_expr)?;
            Ok((success, None))
        }
    }
}

/// Lowers how a value of `type_expr` crosses out of Rust as a return.
pub fn lower_return<S: SurfaceLower>(
    source: &SourceContract,
    type_expr: &TypeExpr,
) -> Result<Option<Crossing<S>>, LowerError> {
    super::against(source, &[], |index, ids| {
        lower_plain_return::<S>(
            index,
            ids,
            &mut SymbolAllocator::new(),
            Body::Rust,
            type_expr,
        )
    })
}

fn lower_plain_return<S: SurfaceLower>(
    index: &Index,
    ids: &DeclarationIds,
    allocator: &mut SymbolAllocator,
    body: Body,
    type_expr: &TypeExpr,
) -> Result<Option<Crossing<S>>, LowerError> {
    match ValueSpecialization::from_return::<S>(index, ids, type_expr, body)? {
        Some(ValueSpecialization::ScalarOption(primitive, enumeration)) => {
            Ok(Some(Crossing::ScalarOption {
                primitive,
                enumeration,
            }))
        }
        Some(ValueSpecialization::DirectVector(element)) => Ok(Some(Crossing::DirectVec {
            element,
            shape: S::encoded_return_shape(),
        })),
        None => lower_return_plan::<S>(index, ids, allocator, body, type_expr),
    }
}

fn lower_error<S: SurfaceLower>(
    index: &Index,
    ids: &DeclarationIds,
    type_expr: &TypeExpr,
) -> Result<Encoded<S>, LowerError> {
    Ok(Encoded::new(
        types::lower(ids, type_expr)?,
        codecs::rooted(codecs::node(index, ids, type_expr)?, ValueRef::self_value()),
        S::encoded_return_shape(),
    ))
}

fn lower_return_plan<S: SurfaceLower>(
    index: &Index,
    ids: &DeclarationIds,
    allocator: &mut SymbolAllocator,
    body: Body,
    type_expr: &TypeExpr,
) -> Result<Option<Crossing<S>>, LowerError> {
    if let TypeExpr::Custom { id, .. } = type_expr {
        let custom = index
            .custom(id)
            .ok_or_else(|| LowerError::unknown_custom(id))?;
        if let Some(
            representation @ (Crossing::Direct(DirectValueType::Primitive(_))
            | Crossing::Custom { .. }),
        ) = lower_plain_return::<S>(index, ids, allocator, body, &custom.repr)?
        {
            return Ok(Some(Crossing::Custom {
                id: ids.custom(id)?,
                representation: Box::new(representation),
            }));
        }
    }
    if let Some(handle) = ClassHandleSource::from_type_expr(type_expr) {
        return Ok(Some(Crossing::Handle {
            target: HandleTarget::Class(ids.class(handle.id)?),
            carrier: S::class_handle_carrier(),
            presence: handle.presence,
        }));
    }
    if let Some(handle) = CallbackHandleSource::from_type_expr(type_expr) {
        return Ok(Some(Crossing::Handle {
            target: HandleTarget::Callback(ids.callback(handle.id)?),
            carrier: S::callback_handle_carrier(),
            presence: handle.presence,
        }));
    }
    if let Some(closure) = ClosureSource::from_type_expr(type_expr) {
        return Ok(Some(Crossing::Closure(Box::new(super::closure::<S>(
            index,
            ids,
            allocator,
            closure,
            Flow::of_returns(body),
        )?))));
    }
    let memory_record = index.is_memory_record(type_expr)?;
    match type_expr {
        TypeExpr::Unit => Ok(None),
        TypeExpr::Primitive(primitive) => Ok(Some(Crossing::Direct(DirectValueType::primitive(
            Primitive::from(*primitive),
        )))),
        TypeExpr::Record { id, .. } if memory_record => Ok(Some(Crossing::Direct(
            DirectValueType::record(ids.record(id)?),
        ))),
        TypeExpr::Enum { id, .. } if index.enumeration(id).is_some_and(enums::is_c_style) => Ok(
            Some(Crossing::Direct(DirectValueType::enumeration(ids.enumeration(id)?))),
        ),
        TypeExpr::String
        | TypeExpr::Str
        | TypeExpr::InternedString { .. }
        | TypeExpr::Builtin(_)
        | TypeExpr::Slice(_)
        | TypeExpr::Record { .. }
        | TypeExpr::Enum { .. }
        | TypeExpr::Vec(_)
        | TypeExpr::Option(_)
        | TypeExpr::Tuple(_)
        | TypeExpr::Result { .. }
        | TypeExpr::Map { .. }
        | TypeExpr::Custom { .. } => Ok(Some(Crossing::Encoded(Encoded::new(
            types::lower(ids, type_expr)?,
            codecs::rooted(
                codecs::RootEncoding::returned(body).node::<S>(index, ids, type_expr)?,
                ValueRef::self_value(),
            ),
            S::encoded_return_shape(),
        )))),
        TypeExpr::SelfType
        | TypeExpr::Parameter(_)
        | TypeExpr::Class { .. }
        | TypeExpr::FnPtr(_)
        | TypeExpr::ImplTrait(_)
        | TypeExpr::Dyn(_)
        | TypeExpr::Boxed(_)
        | TypeExpr::Arc(_) => {
            Err(types::lower(ids, type_expr).expect_err(
                "return value-plan lowering reached a source type reserved for handle, closure, owner-substitution, or generic rejection before the direct/encoded fallback",
            ))
        }
    }
}
