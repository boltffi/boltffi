use boltffi_ast::{
    ClassThreadSafety, CustomTypeId, ParameterDef, ParameterPassing, RecordId as SourceRecordId,
    SourceContract, TypeExpr,
};

use std::any::TypeId;

use crate::{
    CanonicalName, ClosureParameter, ClosureReturn, DirectValueType, Direction, ElementMeta,
    HandleTarget, IntoRust, OutOfRust, ParamDecl, ParamDirection, ParamPlan, Primitive, Receive,
    ValueRef,
};

use super::super::{
    LowerError, codecs, enums,
    error::{SourcePosition, UnsupportedType},
    ids::DeclarationIds,
    index::Index,
    metadata,
    records::RecordCrossing,
    surface::SurfaceLower,
    symbol::SymbolAllocator,
    types,
};

use super::{
    CallableOwner, CallbackHandleSource, ClassHandleSource, ClosureSource, ValueSpecialization,
    substitute_self_type,
};

/// Lowers the parameter list of a callable in direction `D`.
///
/// The caller picks `D` from the enclosing scope's `ParamDirection`:
/// [`IntoRust`](crate::IntoRust) for parameters of a Rust-implemented
/// callable, [`OutOfRust`](crate::OutOfRust) for parameters of a
/// foreign-implemented callable.
///
/// Value parameters lower through [`ParamPlan`]. Closure parameters
/// dispatch through the [`LowerClosure`] trait so each direction
/// supplies the AST-to-IR construction for its closure shape; both
/// directions yield a closure payload whose invoke contract resolves
/// to [`ImportedCallable<S>`] for `IntoRust` and
/// [`ExportedCallable<S>`] for `OutOfRust` through
/// [`Direction::InvokeScope`](crate::Direction::InvokeScope).
///
/// [`ImportedCallable<S>`]: crate::ImportedCallable
/// [`ExportedCallable<S>`]: crate::ExportedCallable
pub fn lower<S: SurfaceLower, D: Direction + LowerClosure<S>>(
    index: &Index,
    ids: &DeclarationIds,
    allocator: &mut SymbolAllocator,
    owner: CallableOwner,
    root_encoding: codecs::RootEncoding,
    parameters: &[ParameterDef],
) -> Result<Vec<ParamDecl<S, D>>, LowerError>
where
    D::Opposite: ParamDirection<S>,
{
    parameters
        .iter()
        .enumerate()
        .map(|(position, parameter)| {
            lower_one::<S, D>(index, ids, allocator, owner, root_encoding, parameter)
                .map_err(|error| error.at(SourcePosition::Parameter(position)))
        })
        .collect()
}

/// Lowers a parameter of the given type, as a Rust function receives it,
/// against the declarations `source` holds, with each record in `decided`
/// crossing the way rustc decided.
///
/// A crate renders these plans as the ways its types cross: the builtin
/// types against no declarations, and each declared type against the
/// declarations its own expansion sees.
pub fn lower_param<S: SurfaceLower>(
    source: &SourceContract,
    decided: &[(SourceRecordId, RecordCrossing)],
    type_expr: &TypeExpr,
    receive: Receive,
) -> Result<ParamPlan<S, IntoRust>, LowerError> {
    super::against(source, decided, |index, ids| {
        lower_plain_plan::<S, IntoRust>(
            index,
            ids,
            codecs::RootEncoding::Surface,
            type_expr,
            ValueRef::named(CanonicalName::single("value")),
            receive,
        )
    })
}

fn lower_one<S: SurfaceLower, D: Direction + LowerClosure<S>>(
    index: &Index,
    ids: &DeclarationIds,
    allocator: &mut SymbolAllocator,
    owner: CallableOwner,
    root_encoding: codecs::RootEncoding,
    parameter: &ParameterDef,
) -> Result<ParamDecl<S, D>, LowerError>
where
    D::Opposite: ParamDirection<S>,
{
    let type_expr = substitute_self_type(owner, &parameter.type_expr)?;
    let receive = receive_for_passing(parameter.passing);
    let canonical_name = CanonicalName::from(&parameter.name);
    let meta = metadata::value_meta(
        index,
        &type_expr,
        parameter.doc.as_ref(),
        None,
        parameter.default.as_ref(),
    )?;
    if let Some(closure) = ClosureSource::from_type_expr(&type_expr) {
        if !matches!(receive, Receive::ByValue) {
            return Err(LowerError::unsupported_type(
                UnsupportedType::BorrowedCallbackParameter,
            ));
        }
        return D::lower_closure_param(index, ids, allocator, canonical_name, meta, closure);
    }
    let value = ValueRef::named(canonical_name.clone());
    let plan = lower_plain_plan::<S, D>(index, ids, root_encoding, &type_expr, value, receive)?;
    Ok(ParamDecl::value(canonical_name, meta, plan))
}

fn lower_plain_plan<S: SurfaceLower, D: Direction>(
    index: &Index,
    ids: &DeclarationIds,
    root_encoding: codecs::RootEncoding,
    type_expr: &TypeExpr,
    value: ValueRef,
    receive: Receive,
) -> Result<ParamPlan<S, D>, LowerError> {
    match specialize_param::<S, D>(index, ids, root_encoding, type_expr, receive)? {
        Some(plan) => Ok(plan),
        None => lower_plan::<S, D>(index, ids, root_encoding, type_expr, value, receive),
    }
}

fn received_from_surface<D: Direction>(root_encoding: codecs::RootEncoding) -> bool {
    matches!(root_encoding, codecs::RootEncoding::Surface)
        && TypeId::of::<D>() == TypeId::of::<IntoRust>()
}

fn encoded_shape<S: SurfaceLower, D: Direction>(
    root_encoding: codecs::RootEncoding,
    type_expr: &TypeExpr,
    receive: Receive,
) -> S::BufferShape {
    let lends_bytes = matches!(
        type_expr,
        TypeExpr::Slice(element)
            if matches!(element.as_ref(), TypeExpr::Primitive(boltffi_ast::Primitive::U8))
    );
    match (received_from_surface::<D>(root_encoding), lends_bytes) {
        (true, true) => S::received_span_shape(receive),
        (true, false) => S::received_encoded_shape(receive),
        (false, _) => S::encoded_param_shape(),
    }
}

fn vector_shape<S: SurfaceLower, D: Direction>(
    root_encoding: codecs::RootEncoding,
    receive: Receive,
) -> S::BufferShape {
    match received_from_surface::<D>(root_encoding) {
        true => S::received_span_shape(receive),
        false => S::encoded_param_shape(),
    }
}

fn specialize_param<S: SurfaceLower, D: Direction>(
    index: &Index,
    ids: &DeclarationIds,
    root_encoding: codecs::RootEncoding,
    type_expr: &TypeExpr,
    receive: Receive,
) -> Result<Option<ParamPlan<S, D>>, LowerError> {
    let specialization = ValueSpecialization::from_parameter::<S>(index, ids, type_expr, receive)?;
    Ok(match specialization {
        Some(ValueSpecialization::ScalarOption(primitive, _)) => {
            Some(ParamPlan::ScalarOption { primitive })
        }
        Some(ValueSpecialization::DirectVector(element)) => Some(ParamPlan::DirectVec {
            element,
            shape: vector_shape::<S, D>(root_encoding, receive),
            receive: D::receive_from(receive),
        }),
        None => None,
    })
}

fn receive_for_passing(passing: ParameterPassing) -> Receive {
    match passing {
        ParameterPassing::Value => Receive::ByValue,
        ParameterPassing::Ref => Receive::ByRef,
        ParameterPassing::RefMut => Receive::ByMutRef,
    }
}

fn lower_plan<S: SurfaceLower, D: Direction>(
    index: &Index,
    ids: &DeclarationIds,
    root_encoding: codecs::RootEncoding,
    type_expr: &TypeExpr,
    value: ValueRef,
    receive: Receive,
) -> Result<ParamPlan<S, D>, LowerError> {
    if let Some(handle) = ClassHandleSource::from_type_expr(type_expr) {
        let target = ids.class(handle.id)?;
        if matches!(receive, Receive::ByMutRef)
            && !index
                .class(handle.id)
                .is_some_and(|class| class.thread_safety == ClassThreadSafety::UnsafeSingleThreaded)
        {
            return Err(LowerError::unsupported_type(
                UnsupportedType::MutableClassParameterRequiresUnsafeSingleThreaded,
            ));
        }
        return Ok(ParamPlan::Handle {
            target: HandleTarget::Class(target),
            carrier: S::class_handle_carrier(),
            presence: handle.presence,
            receive: D::receive_from(receive),
        });
    }
    if let Some(handle) = CallbackHandleSource::from_type_expr(type_expr) {
        if !matches!(receive, Receive::ByValue) {
            return Err(LowerError::unsupported_type(
                UnsupportedType::BorrowedCallbackParameter,
            ));
        }
        return Ok(ParamPlan::Handle {
            target: HandleTarget::Callback(ids.callback(handle.id)?),
            carrier: S::callback_handle_carrier(),
            presence: handle.presence,
            receive: D::receive_from(receive),
        });
    }
    if CallbackHandleSource::bare_dyn(type_expr).is_some() && !matches!(receive, Receive::ByValue) {
        return Err(LowerError::unsupported_type(
            UnsupportedType::BorrowedCallbackParameter,
        ));
    }
    let memory_record = index.is_memory_record(type_expr)?;
    match type_expr {
        TypeExpr::Primitive(primitive) => Ok(ParamPlan::Direct {
            ty: DirectValueType::primitive(Primitive::from(*primitive)),
            receive: D::receive_from(receive),
        }),
        TypeExpr::Record { id, .. } if memory_record => {
            Ok(ParamPlan::Direct {
                ty: DirectValueType::record(ids.record(id)?),
                receive: D::receive_from(receive),
            })
        }
        TypeExpr::Enum { id, .. } if index.enumeration(id).is_some_and(enums::is_c_style) => {
            Ok(ParamPlan::Direct {
                ty: DirectValueType::enumeration(ids.enumeration(id)?),
                receive: D::receive_from(receive),
            })
        }
        TypeExpr::Custom { id, .. } => {
            match custom_representation::<S, D>(index, ids, root_encoding, id, receive)? {
                Some(plan) => Ok(plan),
                None => lower_encoded::<S, D>(index, ids, root_encoding, type_expr, value, receive),
            }
        }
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
        | TypeExpr::Map { .. } => {
            lower_encoded::<S, D>(index, ids, root_encoding, type_expr, value, receive)
        }
        _ if ClosureSource::from_type_expr(type_expr).is_some() => {
            unreachable!(
                "closure source type reached parameter value-plan lowering after the closure classifier should have built a closure parameter plan"
            )
        }
        TypeExpr::Unit
        | TypeExpr::SelfType
        | TypeExpr::Parameter(_)
        | TypeExpr::Class { .. }
        | TypeExpr::FnPtr(_)
        | TypeExpr::ImplTrait(_)
        | TypeExpr::Dyn(_)
        | TypeExpr::Boxed(_)
        | TypeExpr::Arc(_) => {
            Err(types::lower(ids, type_expr).expect_err(
                "parameter value-plan lowering reached a source type reserved for handle, closure, owner-substitution, or generic rejection before the direct/encoded fallback",
            ))
        }
    }
}

fn custom_representation<S: SurfaceLower, D: Direction>(
    index: &Index,
    ids: &DeclarationIds,
    root_encoding: codecs::RootEncoding,
    id: &CustomTypeId,
    receive: Receive,
) -> Result<Option<ParamPlan<S, D>>, LowerError> {
    if !matches!(receive, Receive::ByValue) {
        return Ok(None);
    }
    let custom = index
        .custom(id)
        .ok_or_else(|| LowerError::unknown_custom(id))?;
    let representation = lower_plain_plan::<S, D>(
        index,
        ids,
        root_encoding,
        &custom.repr,
        ValueRef::self_value(),
        Receive::ByValue,
    )?;
    Ok(match representation {
        ParamPlan::Direct {
            ty: DirectValueType::Primitive(_),
            ..
        }
        | ParamPlan::Custom { .. } => Some(ParamPlan::Custom {
            id: ids.custom(id)?,
            representation: Box::new(representation),
        }),
        _ => None,
    })
}

fn lower_encoded<S: SurfaceLower, D: Direction>(
    index: &Index,
    ids: &DeclarationIds,
    root_encoding: codecs::RootEncoding,
    type_expr: &TypeExpr,
    value: ValueRef,
    receive: Receive,
) -> Result<ParamPlan<S, D>, LowerError> {
    let ty = types::lower(ids, type_expr)?;
    let codec_node = root_encoding.node::<S>(index, ids, type_expr, value.clone())?;
    Ok(ParamPlan::Encoded {
        ty,
        codec: D::make_codec(value, codec_node),
        shape: encoded_shape::<S, D>(root_encoding, type_expr, receive),
        receive: D::receive_from(receive),
    })
}

/// Lowers an inline closure crossing in one direction.
///
/// Implemented for [`IntoRust`] (closure travels foreign → Rust; the
/// invoke contract is an [`ImportedCallable<S>`](crate::ImportedCallable))
/// and for [`OutOfRust`] (closure travels Rust → foreign; the invoke
/// contract is an [`ExportedCallable<S>`](crate::ExportedCallable)).
/// The trait dispatches between [`super::lower_closure_param_into_rust`]
/// and [`super::lower_closure_param_out_of_rust`] without exposing a
/// direction-agnostic closure value to the surrounding walk.
///
/// Two wrapping helpers — [`Self::lower_closure_param`] for parameter
/// slots and [`Self::lower_closure_return`] for return slots — produce
/// the right position-shaped IR variant.
pub trait LowerClosure<S: SurfaceLower>: ParamDirection<S> + Sized
where
    Self::Opposite: ParamDirection<S>,
{
    fn lower_closure_parameter(
        index: &Index,
        ids: &DeclarationIds,
        allocator: &mut SymbolAllocator,
        closure: ClosureSource,
    ) -> Result<ClosureParameter<S, Self>, LowerError>;

    fn lower_closure_return(
        index: &Index,
        ids: &DeclarationIds,
        allocator: &mut SymbolAllocator,
        closure: ClosureSource,
    ) -> Result<ClosureReturn<S, Self>, LowerError>;

    fn lower_closure_param(
        index: &Index,
        ids: &DeclarationIds,
        allocator: &mut SymbolAllocator,
        name: CanonicalName,
        meta: ElementMeta,
        closure: ClosureSource,
    ) -> Result<ParamDecl<S, Self>, LowerError>;
}

impl<S: SurfaceLower> LowerClosure<S> for IntoRust {
    fn lower_closure_parameter(
        index: &Index,
        ids: &DeclarationIds,
        allocator: &mut SymbolAllocator,
        closure: ClosureSource,
    ) -> Result<ClosureParameter<S, IntoRust>, LowerError> {
        super::lower_closure_param_into_rust::<S>(index, ids, allocator, closure)
    }

    fn lower_closure_return(
        index: &Index,
        ids: &DeclarationIds,
        allocator: &mut SymbolAllocator,
        closure: ClosureSource,
    ) -> Result<ClosureReturn<S, IntoRust>, LowerError> {
        super::lower_closure_return_into_rust::<S>(index, ids, allocator, closure)
    }

    fn lower_closure_param(
        index: &Index,
        ids: &DeclarationIds,
        allocator: &mut SymbolAllocator,
        name: CanonicalName,
        meta: ElementMeta,
        closure: ClosureSource,
    ) -> Result<ParamDecl<S, IntoRust>, LowerError> {
        let param = Self::lower_closure_parameter(index, ids, allocator, closure)?;
        Ok(<ParamDecl<S, IntoRust>>::closure(name, meta, param))
    }
}

impl<S: SurfaceLower> LowerClosure<S> for OutOfRust {
    fn lower_closure_parameter(
        index: &Index,
        ids: &DeclarationIds,
        allocator: &mut SymbolAllocator,
        closure: ClosureSource,
    ) -> Result<ClosureParameter<S, OutOfRust>, LowerError> {
        super::lower_closure_param_out_of_rust::<S>(index, ids, allocator, closure)
    }

    fn lower_closure_return(
        index: &Index,
        ids: &DeclarationIds,
        allocator: &mut SymbolAllocator,
        closure: ClosureSource,
    ) -> Result<ClosureReturn<S, OutOfRust>, LowerError> {
        super::lower_closure_return_out_of_rust::<S>(index, ids, allocator, closure)
    }

    fn lower_closure_param(
        index: &Index,
        ids: &DeclarationIds,
        allocator: &mut SymbolAllocator,
        name: CanonicalName,
        meta: ElementMeta,
        closure: ClosureSource,
    ) -> Result<ParamDecl<S, OutOfRust>, LowerError> {
        let param = Self::lower_closure_parameter(index, ids, allocator, closure)?;
        Ok(<ParamDecl<S, OutOfRust>>::closure(name, meta, param))
    }
}
