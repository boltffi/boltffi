use boltffi_ast::{
    ClassThreadSafety, CustomTypeId, ParameterDef, ParameterPassing, RecordId as SourceRecordId,
    SourceContract, TypeExpr,
};

use crate::{
    Body, CanonicalName, Crossing, DirectValueType, Encoded, HandleTarget, Param, Primitive,
    Receive, ValueRef,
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
    CallableOwner, CallbackHandleSource, ClassHandleSource, ClosureSource, Flow,
    ValueSpecialization, substitute_self_type,
};

pub fn lower<S: SurfaceLower>(
    index: &Index,
    ids: &DeclarationIds,
    allocator: &mut SymbolAllocator,
    owner: CallableOwner,
    body: Body,
    parameters: &[ParameterDef],
) -> Result<Vec<Param<S>>, LowerError> {
    let root_encoding = codecs::RootEncoding::param(body);
    parameters
        .iter()
        .enumerate()
        .map(|(position, parameter)| {
            lower_one::<S>(index, ids, allocator, owner, body, root_encoding, parameter)
                .map_err(|error| error.at(SourcePosition::Parameter(position)))
        })
        .collect()
}

/// Lowers how a value of `type_expr` crosses into Rust as a parameter.
pub fn lower_param<S: SurfaceLower>(
    source: &SourceContract,
    decided: &[(SourceRecordId, RecordCrossing)],
    type_expr: &TypeExpr,
    receive: Receive,
) -> Result<Crossing<S>, LowerError> {
    super::against(source, decided, |index, ids| {
        lower_plain::<S>(
            index,
            ids,
            codecs::RootEncoding::Surface,
            type_expr,
            ValueRef::named(CanonicalName::single("value")),
            receive,
        )
    })
}

fn lower_one<S: SurfaceLower>(
    index: &Index,
    ids: &DeclarationIds,
    allocator: &mut SymbolAllocator,
    owner: CallableOwner,
    body: Body,
    root_encoding: codecs::RootEncoding,
    parameter: &ParameterDef,
) -> Result<Param<S>, LowerError> {
    let type_expr = substitute_self_type(owner, &parameter.type_expr)?;
    let receive = receive_for_passing(parameter.passing);
    let name = CanonicalName::from(&parameter.name);
    let meta = metadata::value_meta(
        index,
        &type_expr,
        parameter.doc.as_ref(),
        None,
        parameter.default.as_ref(),
    )?;
    let crossing = match ClosureSource::from_type_expr(&type_expr) {
        Some(_) if !matches!(receive, Receive::ByValue) => {
            return Err(LowerError::unsupported_type(
                UnsupportedType::BorrowedCallbackParameter,
            ));
        }
        Some(closure) => Crossing::Closure(Box::new(super::closure::<S>(
            index,
            ids,
            allocator,
            closure,
            Flow::of_params(body),
        )?)),
        None => lower_plain::<S>(
            index,
            ids,
            root_encoding,
            &type_expr,
            ValueRef::named(name.clone()),
            receive,
        )?,
    };
    Ok(Param::new(name, meta, receive, crossing))
}

fn lower_plain<S: SurfaceLower>(
    index: &Index,
    ids: &DeclarationIds,
    root_encoding: codecs::RootEncoding,
    type_expr: &TypeExpr,
    value: ValueRef,
    receive: Receive,
) -> Result<Crossing<S>, LowerError> {
    match ValueSpecialization::from_parameter::<S>(index, ids, type_expr, receive)? {
        Some(ValueSpecialization::ScalarOption(primitive, _)) => Ok(Crossing::ScalarOption {
            primitive,
            enumeration: None,
        }),
        Some(ValueSpecialization::DirectVector(element)) => Ok(Crossing::DirectVec {
            element,
            shape: vector_shape::<S>(root_encoding, receive),
        }),
        None => lower_plan::<S>(index, ids, root_encoding, type_expr, value, receive),
    }
}

fn received_from_surface(root_encoding: codecs::RootEncoding) -> bool {
    matches!(root_encoding, codecs::RootEncoding::Surface)
}

fn encoded_shape<S: SurfaceLower>(
    root_encoding: codecs::RootEncoding,
    type_expr: &TypeExpr,
    receive: Receive,
) -> S::BufferShape {
    let lends_bytes = matches!(
        type_expr,
        TypeExpr::Slice(element)
            if matches!(element.as_ref(), TypeExpr::Primitive(boltffi_ast::Primitive::U8))
    );
    match (received_from_surface(root_encoding), lends_bytes) {
        (true, true) => S::received_span_shape(receive),
        (true, false) => S::received_encoded_shape(receive),
        (false, _) => S::encoded_param_shape(),
    }
}

fn vector_shape<S: SurfaceLower>(
    root_encoding: codecs::RootEncoding,
    receive: Receive,
) -> S::BufferShape {
    match received_from_surface(root_encoding) {
        true => S::received_span_shape(receive),
        false => S::encoded_param_shape(),
    }
}

fn receive_for_passing(passing: ParameterPassing) -> Receive {
    match passing {
        ParameterPassing::Value => Receive::ByValue,
        ParameterPassing::Ref => Receive::ByRef,
        ParameterPassing::RefMut => Receive::ByMutRef,
    }
}

fn lower_plan<S: SurfaceLower>(
    index: &Index,
    ids: &DeclarationIds,
    root_encoding: codecs::RootEncoding,
    type_expr: &TypeExpr,
    value: ValueRef,
    receive: Receive,
) -> Result<Crossing<S>, LowerError> {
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
        return Ok(Crossing::Handle {
            target: HandleTarget::Class(target),
            carrier: S::class_handle_carrier(),
            presence: handle.presence,
        });
    }
    if let Some(handle) = CallbackHandleSource::from_type_expr(type_expr) {
        if !matches!(receive, Receive::ByValue) {
            return Err(LowerError::unsupported_type(
                UnsupportedType::BorrowedCallbackParameter,
            ));
        }
        return Ok(Crossing::Handle {
            target: HandleTarget::Callback(ids.callback(handle.id)?),
            carrier: S::callback_handle_carrier(),
            presence: handle.presence,
        });
    }
    if CallbackHandleSource::bare_dyn(type_expr).is_some() && !matches!(receive, Receive::ByValue) {
        return Err(LowerError::unsupported_type(
            UnsupportedType::BorrowedCallbackParameter,
        ));
    }
    let memory_record = index.is_memory_record(type_expr)?;
    match type_expr {
        TypeExpr::Primitive(primitive) => Ok(Crossing::Direct(DirectValueType::primitive(
            Primitive::from(*primitive),
        ))),
        TypeExpr::Record { id, .. } if memory_record => {
            Ok(Crossing::Direct(DirectValueType::record(ids.record(id)?)))
        }
        TypeExpr::Enum { id, .. } if index.enumeration(id).is_some_and(enums::is_c_style) => Ok(
            Crossing::Direct(DirectValueType::enumeration(ids.enumeration(id)?)),
        ),
        TypeExpr::Custom { id, .. } => {
            match custom_representation::<S>(index, ids, root_encoding, id, receive)? {
                Some(crossing) => Ok(crossing),
                None => lower_encoded::<S>(index, ids, root_encoding, type_expr, value, receive),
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
            lower_encoded::<S>(index, ids, root_encoding, type_expr, value, receive)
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

fn custom_representation<S: SurfaceLower>(
    index: &Index,
    ids: &DeclarationIds,
    root_encoding: codecs::RootEncoding,
    id: &CustomTypeId,
    receive: Receive,
) -> Result<Option<Crossing<S>>, LowerError> {
    if !matches!(receive, Receive::ByValue) {
        return Ok(None);
    }
    let custom = index
        .custom(id)
        .ok_or_else(|| LowerError::unknown_custom(id))?;
    let representation = lower_plain::<S>(
        index,
        ids,
        root_encoding,
        &custom.repr,
        ValueRef::self_value(),
        Receive::ByValue,
    )?;
    Ok(match representation {
        Crossing::Direct(DirectValueType::Primitive(_)) | Crossing::Custom { .. } => {
            Some(Crossing::Custom {
                id: ids.custom(id)?,
                representation: Box::new(representation),
            })
        }
        _ => None,
    })
}

fn lower_encoded<S: SurfaceLower>(
    index: &Index,
    ids: &DeclarationIds,
    root_encoding: codecs::RootEncoding,
    type_expr: &TypeExpr,
    value: ValueRef,
    receive: Receive,
) -> Result<Crossing<S>, LowerError> {
    Ok(Crossing::Encoded(Encoded::new(
        types::lower(ids, type_expr)?,
        codecs::rooted(root_encoding.node::<S>(index, ids, type_expr)?, value),
        encoded_shape::<S>(root_encoding, type_expr, receive),
    )))
}
