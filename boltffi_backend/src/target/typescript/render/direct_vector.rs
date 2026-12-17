use boltffi_binding::{DirectVectorElementType, Primitive, Receive, RecordDecl, Wasm32};

use crate::core::{Error, RenderContext, Result};

use super::super::{
    name_style::Name,
    syntax::{Expression, Identifier, StringLiteral, TypeName},
};
use super::Type;

pub struct DirectVector {
    kind: VectorKind,
    receive: Option<Receive>,
}

enum VectorKind {
    Primitive(PrimitiveVector),
    Record(RecordVector),
}

struct RecordVector {
    ty: TypeName,
    codec: Identifier,
    size: u64,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum PrimitiveVector {
    Bool,
    /// Only reachable from `&mut [u8]`. Every other shape of bytes crosses as
    /// a byte buffer, which cannot carry the callee's writes back.
    U8,
    I8,
    I16,
    U16,
    I32,
    U32,
    I64,
    U64,
    F32,
    F64,
}

impl DirectVector {
    pub fn new(
        element: &DirectVectorElementType,
        receive: Receive,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        match element {
            DirectVectorElementType::Primitive(primitive) => Ok(Self {
                kind: VectorKind::Primitive(PrimitiveVector::new(primitive.primitive())?),
                receive: Some(receive),
            }),
            DirectVectorElementType::Record(id) => Ok(Self {
                kind: VectorKind::Record(RecordVector::new(*id, context)?),
                receive: Some(receive),
            }),
        }
    }

    pub fn outgoing(
        element: &DirectVectorElementType,
        context: &RenderContext<Wasm32>,
    ) -> Result<Self> {
        match element {
            DirectVectorElementType::Primitive(primitive) => Ok(Self {
                kind: VectorKind::Primitive(PrimitiveVector::new(primitive.primitive())?),
                receive: None,
            }),
            DirectVectorElementType::Record(id) => Ok(Self {
                kind: VectorKind::Record(RecordVector::new(*id, context)?),
                receive: None,
            }),
        }
    }

    pub fn parameter_type(&self) -> Result<TypeName> {
        match (&self.kind, self.receive) {
            (VectorKind::Primitive(kind), Some(Receive::ByValue | Receive::ByRef))
                if matches!(kind, PrimitiveVector::Bool) =>
            {
                Ok(TypeName::readonly_array(Type::primitive(kind.primitive())?))
            }
            (VectorKind::Primitive(kind), Some(Receive::ByValue | Receive::ByRef)) => {
                Ok(TypeName::union(
                    TypeName::readonly_array(Type::primitive(kind.primitive())?),
                    kind.typed_array(),
                ))
            }
            (VectorKind::Primitive(kind), Some(Receive::ByMutRef))
                if !matches!(kind, PrimitiveVector::Bool) =>
            {
                Ok(kind.typed_array())
            }
            (VectorKind::Primitive(_), Some(Receive::ByMutRef)) => {
                Self::unsupported("mutable boolean slice")
            }
            (VectorKind::Record(record), Some(Receive::ByValue | Receive::ByRef)) => {
                Ok(TypeName::readonly_array(record.ty.clone()))
            }
            (VectorKind::Record(_), Some(Receive::ByMutRef)) => {
                Self::unsupported("mutable direct record vector")
            }
            (_, None) => Ok(self.return_type()),
        }
    }

    pub fn return_type(&self) -> TypeName {
        match &self.kind {
            VectorKind::Primitive(PrimitiveVector::Bool) => TypeName::array(TypeName::boolean()),
            VectorKind::Primitive(kind) => kind.typed_array(),
            VectorKind::Record(record) => TypeName::array(record.ty.clone()),
        }
    }

    pub fn allocation(&self, value: Expression) -> Expression {
        match &self.kind {
            VectorKind::Primitive(kind) => Expression::call(
                Expression::identifier(Identifier::known("_module")),
                Identifier::known(kind.allocation_method()),
                [value].into_iter().collect(),
            ),
            VectorKind::Record(record) => record.allocation(value),
        }
    }

    /// The vector a call returned in the buffer at `at`.
    pub fn take(&self, at: Expression) -> Expression {
        match &self.kind {
            VectorKind::Primitive(kind) => Expression::call(
                Expression::identifier(Identifier::known("_module")),
                Identifier::known(kind.take_method()),
                [at].into_iter().collect(),
            ),
            VectorKind::Record(record) => record.take(at),
        }
    }

    pub fn writeback(&self) -> bool {
        matches!(self.receive, Some(Receive::ByMutRef))
    }

    pub fn borrow_method(&self) -> Identifier {
        match &self.kind {
            VectorKind::Primitive(kind) => Identifier::known(kind.borrow_method()),
            VectorKind::Record(_) => Identifier::known("borrowRecordArray"),
        }
    }

    /// The vector Rust lends as `count` elements at `pointer`.
    pub fn borrow(&self, pointer: Expression, count: Expression) -> Expression {
        match &self.kind {
            VectorKind::Primitive(kind) => Expression::call(
                Expression::identifier(Identifier::known("_module")),
                Identifier::known(kind.borrow_method()),
                [pointer, count].into_iter().collect(),
            ),
            VectorKind::Record(record) => record.borrow(pointer, count),
        }
    }

    /// The runtime method that hands Rust the buffer `allocation` built, as
    /// the buffer a callback returns.
    pub fn return_method(&self) -> Identifier {
        match self.kind {
            VectorKind::Primitive(_) => Identifier::known("returnPrimitiveBuffer"),
            VectorKind::Record(_) => Identifier::known("returnBuffer"),
        }
    }

    pub fn free_method(&self) -> Identifier {
        match self.kind {
            VectorKind::Primitive(_) => Identifier::known("freePrimitiveBuffer"),
            VectorKind::Record(_) => Identifier::known("freeWriter"),
        }
    }

    pub fn element_literal(&self) -> StringLiteral {
        match self.kind {
            VectorKind::Primitive(kind) => StringLiteral::new(kind.element_name()),
            VectorKind::Record(_) => StringLiteral::new("record"),
        }
    }

    fn unsupported<T>(shape: &'static str) -> Result<T> {
        Err(Error::UnsupportedTarget {
            target: "typescript",
            shape,
        })
    }
}

impl RecordVector {
    fn new(id: boltffi_binding::RecordId, context: &RenderContext<Wasm32>) -> Result<Self> {
        let Some(record) = context.record(id) else {
            return DirectVector::unsupported("direct vector record without declaration");
        };
        let RecordDecl::Direct(record) = record else {
            return DirectVector::unsupported("encoded direct vector record");
        };
        Ok(Self {
            ty: Name::new(record.name()).type_name(),
            codec: Name::new(record.name()).codec_identifier()?,
            size: record.layout().size().get(),
        })
    }

    fn allocation(&self, value: Expression) -> Expression {
        let writer = Identifier::known("writer");
        let element = Identifier::known("element");
        Expression::call(
            Expression::identifier(Identifier::known("_module")),
            Identifier::known("allocCompositeBuffer"),
            [
                value,
                Expression::integer(self.size),
                Expression::parameters_lambda(
                    [writer.clone(), element.clone()],
                    Expression::call(
                        Expression::identifier(self.codec.clone()),
                        Identifier::known("encode"),
                        [
                            Expression::identifier(writer),
                            Expression::identifier(element),
                        ]
                        .into_iter()
                        .collect(),
                    ),
                ),
            ]
            .into_iter()
            .collect(),
        )
    }

    fn take(&self, at: Expression) -> Expression {
        let reader = Identifier::known("reader");
        Expression::call(
            Expression::identifier(Identifier::known("_module")),
            Identifier::known("takeRecordArray"),
            [
                at,
                Expression::integer(self.size),
                Expression::parameter_lambda(
                    reader.clone(),
                    Expression::call(
                        Expression::identifier(self.codec.clone()),
                        Identifier::known("decode"),
                        [Expression::identifier(reader)].into_iter().collect(),
                    ),
                ),
            ]
            .into_iter()
            .collect(),
        )
    }

    fn borrow(&self, pointer: Expression, count: Expression) -> Expression {
        let reader = Identifier::known("reader");
        Expression::call(
            Expression::identifier(Identifier::known("_module")),
            Identifier::known("borrowRecordArray"),
            [
                pointer,
                count.multiply(Expression::integer(self.size)),
                Expression::integer(self.size),
                Expression::parameter_lambda(
                    reader.clone(),
                    Expression::call(
                        Expression::identifier(self.codec.clone()),
                        Identifier::known("decode"),
                        [Expression::identifier(reader)].into_iter().collect(),
                    ),
                ),
            ]
            .into_iter()
            .collect(),
        )
    }
}

impl PrimitiveVector {
    fn new(primitive: Primitive) -> Result<Self> {
        Ok(match primitive {
            Primitive::Bool => Self::Bool,
            Primitive::I8 => Self::I8,
            Primitive::I16 => Self::I16,
            Primitive::U16 => Self::U16,
            Primitive::I32 | Primitive::ISize => Self::I32,
            Primitive::U32 | Primitive::USize => Self::U32,
            Primitive::I64 => Self::I64,
            Primitive::U64 => Self::U64,
            Primitive::F32 => Self::F32,
            Primitive::F64 => Self::F64,
            Primitive::U8 => Self::U8,
        })
    }

    fn primitive(self) -> Primitive {
        match self {
            Self::Bool => Primitive::Bool,
            Self::U8 => Primitive::U8,
            Self::I8 => Primitive::I8,
            Self::I16 => Primitive::I16,
            Self::U16 => Primitive::U16,
            Self::I32 => Primitive::I32,
            Self::U32 => Primitive::U32,
            Self::I64 => Primitive::I64,
            Self::U64 => Primitive::U64,
            Self::F32 => Primitive::F32,
            Self::F64 => Primitive::F64,
        }
    }

    fn typed_array(self) -> TypeName {
        TypeName::named(match self {
            Self::Bool => "Uint8Array",
            Self::U8 => "Uint8Array",
            Self::I8 => "Int8Array",
            Self::I16 => "Int16Array",
            Self::U16 => "Uint16Array",
            Self::I32 => "Int32Array",
            Self::U32 => "Uint32Array",
            Self::I64 => "BigInt64Array",
            Self::U64 => "BigUint64Array",
            Self::F32 => "Float32Array",
            Self::F64 => "Float64Array",
        })
    }

    fn allocation_method(self) -> &'static str {
        match self {
            Self::Bool => "allocBoolArray",
            Self::U8 => "allocU8Array",
            Self::I8 => "allocI8Array",
            Self::I16 => "allocI16Array",
            Self::U16 => "allocU16Array",
            Self::I32 => "allocI32Array",
            Self::U32 => "allocU32Array",
            Self::I64 => "allocI64Array",
            Self::U64 => "allocU64Array",
            Self::F32 => "allocF32Array",
            Self::F64 => "allocF64Array",
        }
    }

    fn take_method(self) -> &'static str {
        match self {
            Self::Bool => "takeBoolArray",
            Self::U8 => "takeU8Array",
            Self::I8 => "takeI8Array",
            Self::I16 => "takeI16Array",
            Self::U16 => "takeU16Array",
            Self::I32 => "takeI32Array",
            Self::U32 => "takeU32Array",
            Self::I64 => "takeI64Array",
            Self::U64 => "takeU64Array",
            Self::F32 => "takeF32Array",
            Self::F64 => "takeF64Array",
        }
    }

    fn borrow_method(self) -> &'static str {
        match self {
            Self::Bool => "borrowBoolArray",
            Self::U8 => "borrowU8Array",
            Self::I8 => "borrowI8Array",
            Self::I16 => "borrowI16Array",
            Self::U16 => "borrowU16Array",
            Self::I32 => "borrowI32Array",
            Self::U32 => "borrowU32Array",
            Self::I64 => "borrowI64Array",
            Self::U64 => "borrowU64Array",
            Self::F32 => "borrowF32Array",
            Self::F64 => "borrowF64Array",
        }
    }

    fn element_name(self) -> &'static str {
        match self {
            Self::Bool => "bool",
            Self::U8 => "u8",
            Self::I8 => "i8",
            Self::I16 => "i16",
            Self::U16 => "u16",
            Self::I32 => "i32",
            Self::U32 => "u32",
            Self::I64 => "i64",
            Self::U64 => "u64",
            Self::F32 => "f32",
            Self::F64 => "f64",
        }
    }
}
