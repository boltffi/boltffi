use std::any::TypeId;

use boltffi_ast::{BaseTrait, TypeExpr};

use crate::{
    CodecNode, CodecPlan, Direction, FieldKey, IntoRust, Op, OutOfRust, Primitive, ReadPlan,
    ValueRef, WritePlan,
};

use super::{LowerError, enums, ids::DeclarationIds, index::Index, surface::SurfaceLower, types};

#[derive(Clone, Copy)]
pub enum RootEncoding {
    /// Root of a value handed to the surface, where the surface picks the shape.
    Surface,
    /// Root of a value returned to the surface, which additionally knows the
    /// buffer length from the call itself.
    SurfaceReturn,
    /// Root of a value the wire frames itself, because nothing carries its length.
    Framed,
}

impl RootEncoding {
    /// Root of a parameter moving in direction `D`: one foreign code hands
    /// Rust arrives in a slot the surface shapes, and one Rust lends a
    /// foreign function is framed.
    pub fn param<D: Direction>() -> Self {
        match TypeId::of::<D>() == TypeId::of::<IntoRust>() {
            true => Self::Surface,
            false => Self::Framed,
        }
    }

    /// Root of a result moving in direction `D`: one Rust hands foreign
    /// code leaves in a slot that carries its length, and one a foreign
    /// function hands Rust is framed.
    pub fn returned<D: Direction>() -> Self {
        match TypeId::of::<D>() == TypeId::of::<OutOfRust>() {
            true => Self::SurfaceReturn,
            false => Self::Framed,
        }
    }

    pub fn node<S: SurfaceLower>(
        self,
        index: &Index,
        ids: &DeclarationIds,
        type_expr: &TypeExpr,
        value: ValueRef,
    ) -> Result<CodecNode, LowerError> {
        match (self, type_expr) {
            (Self::Surface | Self::SurfaceReturn, TypeExpr::String) => Ok(S::root_string_codec()),
            // Owned only, the same reason `String` is here and `Str` is not: a
            // borrowed value is written by `borrowed_buffer`, which always
            // frames. Handing `Slice` an unframed reader would surface the
            // length prefix as the first four bytes of the payload.
            (Self::SurfaceReturn, TypeExpr::Vec(inner)) if types::is_byte_primitive(inner) => {
                Ok(S::root_bytes_return_codec())
            }
            _ => node(index, ids, type_expr, value),
        }
    }
}

/// Lowers a source type expression into one [`CodecNode`] in the
/// codec tree.
///
/// `value` names the already-bound value the resulting plan will read
/// or write. The pass threads it through container nodes so a
/// `Vec<T>` measures its element count from the outer value while the
/// element codec recurses with [`ValueRef::self_value`] for the
/// per-element binding.
pub fn node(
    index: &Index,
    ids: &DeclarationIds,
    type_expr: &TypeExpr,
    value: ValueRef,
) -> Result<CodecNode, LowerError> {
    Ok(match type_expr {
        TypeExpr::Primitive(primitive) => CodecNode::Primitive(Primitive::from(*primitive)),
        TypeExpr::String | TypeExpr::Str => CodecNode::String,
        TypeExpr::InternedString { static_values, .. } => CodecNode::InternedString {
            static_values: static_values.clone(),
        },
        TypeExpr::Builtin(kind) => CodecNode::Builtin(*kind),
        TypeExpr::Vec(inner) | TypeExpr::Slice(inner) if types::is_byte_primitive(inner) => {
            CodecNode::Bytes
        }
        TypeExpr::Record { id, .. } => {
            let record = index
                .record(id)
                .ok_or_else(|| LowerError::unknown_record(id))?;
            let id = ids.record(id)?;
            if index.crosses_as_memory(record)? {
                CodecNode::DirectRecord(id)
            } else {
                CodecNode::EncodedRecord(id)
            }
        }
        TypeExpr::Enum { id, .. } => {
            let enumeration = index
                .enumeration(id)
                .ok_or_else(|| LowerError::unknown_enum(id))?;
            let id = ids.enumeration(id)?;
            if enums::is_c_style(enumeration) {
                CodecNode::CStyleEnum(id)
            } else {
                CodecNode::DataEnum(id)
            }
        }
        TypeExpr::Class { id, .. } => CodecNode::ClassHandle(ids.class(id)?),
        TypeExpr::ImplTrait(bounds) => match &bounds.base {
            BaseTrait::Named { id, .. } => CodecNode::CallbackHandle(ids.callback(id)?),
            BaseTrait::Function(_) => {
                return Err(LowerError::unsupported_type(
                    super::error::UnsupportedType::ClosureInValuePosition,
                ));
            }
        },
        TypeExpr::Boxed(inner) | TypeExpr::Arc(inner) => match inner.as_ref() {
            TypeExpr::Dyn(bounds) => match &bounds.base {
                BaseTrait::Named { id, .. } => CodecNode::CallbackHandle(ids.callback(id)?),
                BaseTrait::Function(_) => {
                    return Err(LowerError::unsupported_type(
                        super::error::UnsupportedType::ClosureInValuePosition,
                    ));
                }
            },
            _ => {
                return Err(LowerError::unsupported_type(
                    super::error::UnsupportedType::OpaqueRustContainer,
                ));
            }
        },
        TypeExpr::FnPtr(_) => {
            return Err(LowerError::unsupported_type(
                super::error::UnsupportedType::ClosureInValuePosition,
            ));
        }
        TypeExpr::Dyn(bounds) => {
            return Err(LowerError::unsupported_type(match &bounds.base {
                BaseTrait::Named { .. } => super::error::UnsupportedType::OpaqueRustContainer,
                BaseTrait::Function(_) => super::error::UnsupportedType::ClosureInValuePosition,
            }));
        }
        TypeExpr::Custom { id, .. } => {
            let custom = index
                .custom(id)
                .ok_or_else(|| LowerError::unknown_custom(id))?;
            CodecNode::Custom {
                id: ids.custom(id)?,
                representation: Box::new(node(index, ids, &custom.repr, value)?),
            }
        }
        TypeExpr::Vec(element) | TypeExpr::Slice(element) => {
            let element = node(index, ids, element, ValueRef::self_value())?;
            CodecNode::Sequence {
                len: Op::sequence_len(value),
                element: Box::new(element),
            }
        }
        TypeExpr::Option(inner) => CodecNode::Optional(Box::new(node(index, ids, inner, value)?)),
        TypeExpr::Tuple(elements) => CodecNode::Tuple(
            elements
                .iter()
                .enumerate()
                .map(|(field_index, element)| {
                    let field = FieldKey::position(field_index)
                        .ok_or_else(LowerError::field_position_overflow)?;
                    node(index, ids, element, value.clone().field(field))
                })
                .collect::<Result<Vec<_>, LowerError>>()?,
        ),
        TypeExpr::Result { ok, err } => CodecNode::Result {
            ok: Box::new(node(index, ids, ok, ValueRef::self_value())?),
            err: Box::new(node(index, ids, err, ValueRef::self_value())?),
        },
        TypeExpr::Map {
            kind,
            key,
            value: item,
        } => CodecNode::Map {
            kind: *kind,
            key: Box::new(node(index, ids, key, ValueRef::self_value())?),
            value: Box::new(node(index, ids, item, ValueRef::self_value())?),
        },
        TypeExpr::Unit => {
            return Err(LowerError::unsupported_type(
                super::error::UnsupportedType::UnitInValuePosition,
            ));
        }
        TypeExpr::SelfType => {
            return Err(LowerError::unsupported_type(
                super::error::UnsupportedType::SelfType,
            ));
        }
        TypeExpr::Parameter(_) => {
            return Err(LowerError::unsupported_type(
                super::error::UnsupportedType::TypeParameter,
            ));
        }
    })
}

/// Lowers a source type expression into a bidirectional [`CodecPlan`].
///
/// Wraps [`node`] with the read/write framing every encoded field and
/// whole-record codec carries. `value` is reused for the [`WritePlan`]
/// so generated code does not have to re-derive the path expression.
pub fn plan(
    index: &Index,
    ids: &DeclarationIds,
    type_expr: &TypeExpr,
    value: ValueRef,
) -> Result<CodecPlan, LowerError> {
    let root = node(index, ids, type_expr, value.clone())?;
    Ok(CodecPlan::new(
        ReadPlan::new(root.clone()),
        WritePlan::new(value, root),
    ))
}
