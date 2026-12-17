use boltffi_binding::{DirectRecordDecl, Primitive, RecordDecl, RecordId, Wasm32};

use crate::core::{Error, RenderContext, Result};

use super::super::{
    name_style::Name,
    primitive::Scalar,
    syntax::{ArgumentList, Expression, Identifier, PropertyKey, Statement, TypeName},
};

/// Memory a value occupies in wasm32 linear memory.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Layout {
    size: u64,
    alignment: u64,
}

/// Where the parts of an `FfiFallible<Success>` sit: the outcome byte, the
/// success value, then the error buffer.
pub struct FallibleLayout {
    size: u64,
    success: u64,
    error: u64,
}

/// Memory reserved for one call that returns a struct.
///
/// A wasm32 export returns a struct by writing it through a pointer it takes
/// as its first argument, and an import is handed that pointer the same way.
pub struct ReturnArea {
    pointer: Identifier,
    size: u64,
}

/// A direct record as a wasm32 call returns it.
///
/// The C ABI returns a struct holding one scalar as that scalar, and any
/// other struct through memory.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ReturnedRecord {
    ty: TypeName,
    codec: Identifier,
    layout: Layout,
    carrier: RecordCarrier,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
enum RecordCarrier {
    Field { key: PropertyKey, scalar: Scalar },
    Memory,
}

impl Layout {
    /// An `FfiBuf`: pointer, length, capacity and alignment.
    pub const BUFFER: Self = Self {
        size: 16,
        alignment: 4,
    };

    /// A `u32` handle.
    pub const HANDLE: Self = Self {
        size: 4,
        alignment: 4,
    };

    /// A unit success.
    pub const UNIT: Self = Self {
        size: 0,
        alignment: 1,
    };

    pub fn primitive(primitive: Primitive) -> Self {
        let size = primitive.byte_size::<Wasm32>().get();
        Self {
            size,
            alignment: size,
        }
    }

    pub fn size(self) -> u64 {
        self.size
    }

    fn record(record: &DirectRecordDecl<Wasm32>) -> Self {
        Self {
            size: record.layout().size().get(),
            alignment: record.layout().alignment().get(),
        }
    }

    fn aligned(offset: u64, alignment: u64) -> u64 {
        offset.div_ceil(alignment) * alignment
    }
}

impl FallibleLayout {
    pub fn new(success: Layout) -> Self {
        let success_offset = Layout::aligned(1, success.alignment);
        let error = Layout::aligned(success_offset + success.size, Layout::BUFFER.alignment);
        Self {
            size: Layout::aligned(
                error + Layout::BUFFER.size,
                success.alignment.max(Layout::BUFFER.alignment),
            ),
            success: success_offset,
            error,
        }
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn success(&self, at: Expression) -> Expression {
        at.add(Expression::integer(self.success))
    }

    pub fn error(&self, at: Expression) -> Expression {
        at.add(Expression::integer(self.error))
    }
}

impl ReturnArea {
    pub fn new(size: u64) -> Self {
        Self {
            pointer: Identifier::known("__boltffiReturn"),
            size,
        }
    }

    pub fn pointer(&self) -> Expression {
        Expression::identifier(self.pointer.clone())
    }

    /// Runs `body` with the area reserved, giving it back however `body` ends.
    pub fn around(&self, body: Vec<Statement>) -> Vec<Statement> {
        vec![
            Statement::constant(
                self.pointer.clone(),
                Expression::call(
                    Expression::identifier(Identifier::known("_module")),
                    Identifier::known("reserveReturn"),
                    [Expression::integer(self.size)]
                        .into_iter()
                        .collect::<ArgumentList>(),
                ),
            ),
            Statement::try_finally(
                body,
                vec![Statement::expression(Expression::call(
                    Expression::identifier(Identifier::known("_module")),
                    Identifier::known("releaseReturn"),
                    [self.pointer()].into_iter().collect::<ArgumentList>(),
                ))],
            ),
        ]
    }
}

impl ReturnedRecord {
    pub fn new(id: RecordId, context: &RenderContext<Wasm32>) -> Result<Self> {
        let record = context
            .record(id)
            .ok_or_else(|| Self::unsupported("record without declaration"))?;
        let RecordDecl::Direct(record) = record else {
            return Err(Self::unsupported("encoded record returned direct"));
        };
        let carrier = match record.fields() {
            [field] => RecordCarrier::Field {
                key: PropertyKey::from_field(field.key())?,
                scalar: Scalar::new(field.ty().primitive())?,
            },
            _ => RecordCarrier::Memory,
        };
        Ok(Self {
            ty: Name::new(record.name()).type_name(),
            codec: Name::new(record.name()).codec_identifier()?,
            layout: Layout::record(record),
            carrier,
        })
    }

    pub fn ty(&self) -> &TypeName {
        &self.ty
    }

    pub fn layout(&self) -> Layout {
        self.layout
    }

    /// The wasm value the record returns as, when it returns as a value.
    pub fn scalar(&self) -> Option<Scalar> {
        match &self.carrier {
            RecordCarrier::Field { scalar, .. } => Some(*scalar),
            RecordCarrier::Memory => None,
        }
    }

    /// The record a call returned as the value `value`.
    pub fn lift(&self, value: Expression) -> Result<Expression> {
        match &self.carrier {
            RecordCarrier::Field { key, scalar } => Ok(Expression::object([(
                key.clone(),
                scalar.lift(scalar.narrowed(value)),
            )])),
            RecordCarrier::Memory => Err(Self::unsupported("record returned through memory")),
        }
    }

    /// The value a call hands back for the record `record`.
    pub fn lower(&self, record: Expression) -> Result<Expression> {
        match &self.carrier {
            RecordCarrier::Field { key, scalar } => Ok(scalar.lower(key.access(record)?)),
            RecordCarrier::Memory => Err(Self::unsupported("record returned through memory")),
        }
    }

    /// The record stored at `at`.
    pub fn read(&self, at: Expression) -> Expression {
        Expression::call(
            Expression::identifier(self.codec.clone()),
            Identifier::known("decode"),
            [Expression::call(
                Expression::identifier(Identifier::known("_module")),
                Identifier::known("readerAt"),
                [at].into_iter().collect::<ArgumentList>(),
            )]
            .into_iter()
            .collect::<ArgumentList>(),
        )
    }

    /// Stores the record `record` at `at`.
    pub fn write(&self, at: Expression, record: Expression) -> Statement {
        Statement::expression(Expression::call(
            Expression::identifier(self.codec.clone()),
            Identifier::known("encode"),
            [
                Expression::call(
                    Expression::identifier(Identifier::known("_module")),
                    Identifier::known("writerFromMemory"),
                    [at, Expression::integer(self.layout.size)]
                        .into_iter()
                        .collect::<ArgumentList>(),
                ),
                record,
            ]
            .into_iter()
            .collect::<ArgumentList>(),
        ))
    }

    fn unsupported(shape: &'static str) -> Error {
        Error::UnsupportedTarget {
            target: "typescript",
            shape,
        }
    }
}
