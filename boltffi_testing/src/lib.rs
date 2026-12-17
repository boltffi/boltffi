//! Test support for contracts read from source instead of from a compiled
//! artifact.
//!
//! A compiled `#[data]` record carries the crossing rustc decided for it.
//! A contract scanned from source has none, so this crate decides it with
//! the same rule rustc evaluates in `boltffi_core`.

use boltffi_ast::{
    CompiledRecord, Primitive, RecordDef, RecordMemory, ReprItem, SourceContract, TypeExpr,
};
use boltffi_core::capture::TypeDesc;
use boltffi_core::crossing::{FieldLayout, MemoryLayout, Repr};

/// Gives every record in `contract` that has no compiled crossing the one
/// rustc would compile for it.
pub fn compiled(mut contract: SourceContract) -> SourceContract {
    contract
        .records
        .iter_mut()
        .filter(|record| record.compiled.is_none())
        .for_each(|record| record.compiled = Some(compile(record)));
    contract
}

fn compile(record: &RecordDef) -> CompiledRecord {
    let repr = record
        .repr
        .items
        .iter()
        .map(|item| match item {
            ReprItem::C => Repr::C,
            ReprItem::Align(bytes) => Repr::Align(u64::from(*bytes)),
            ReprItem::Packed(bytes) => Repr::Packed(u64::from(bytes.unwrap_or(1))),
            ReprItem::Transparent | ReprItem::Primitive(_) | ReprItem::Other(_) => Repr::Other,
        })
        .collect::<Vec<_>>();
    let fields = record
        .fields
        .iter()
        .map(|field| match field.type_expr {
            TypeExpr::Primitive(primitive) => field_layout(primitive),
            _ => None,
        })
        .collect::<Vec<_>>();
    match MemoryLayout::of(&repr, &fields) {
        Some(memory) => CompiledRecord::Memory(RecordMemory {
            size: memory.size(),
            alignment: memory.alignment(),
            offsets: {
                let mut offsets = memory.offsets();
                std::iter::from_fn(|| offsets.next()).collect()
            },
        }),
        None => CompiledRecord::Encoded,
    }
}

fn field_layout(primitive: Primitive) -> Option<FieldLayout> {
    match primitive {
        Primitive::Bool => <bool as TypeDesc<()>>::FIELD,
        Primitive::I8 => <i8 as TypeDesc<()>>::FIELD,
        Primitive::U8 => <u8 as TypeDesc<()>>::FIELD,
        Primitive::I16 => <i16 as TypeDesc<()>>::FIELD,
        Primitive::U16 => <u16 as TypeDesc<()>>::FIELD,
        Primitive::I32 => <i32 as TypeDesc<()>>::FIELD,
        Primitive::U32 => <u32 as TypeDesc<()>>::FIELD,
        Primitive::I64 => <i64 as TypeDesc<()>>::FIELD,
        Primitive::U64 => <u64 as TypeDesc<()>>::FIELD,
        Primitive::ISize => <isize as TypeDesc<()>>::FIELD,
        Primitive::USize => <usize as TypeDesc<()>>::FIELD,
        Primitive::F32 => <f32 as TypeDesc<()>>::FIELD,
        Primitive::F64 => <f64 as TypeDesc<()>>::FIELD,
    }
}
