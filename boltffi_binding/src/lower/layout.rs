use boltffi_ast::{RecordDef as SourceRecord, RecordMemory};

use crate::{ByteAlignment, ByteOffset, ByteSize, FieldKey, FieldLayout, RecordLayout};

use super::LowerError;

/// The byte-level layout rustc compiled for a record that crosses as its own
/// memory, with one offset per field in declaration order.
pub fn compiled(record: &SourceRecord, memory: &RecordMemory) -> Result<RecordLayout, LowerError> {
    if memory.offsets.len() != record.fields.len() {
        return Err(LowerError::compiled_layout_mismatch(&record.id));
    }
    let alignment = ByteAlignment::new(memory.alignment)
        .map_err(|error| LowerError::invalid_alignment(error.bytes()))?;
    let fields = record
        .fields
        .iter()
        .zip(&memory.offsets)
        .map(|(field, offset)| FieldLayout::new(FieldKey::from(field), ByteOffset::new(*offset)))
        .collect();
    Ok(RecordLayout::new(
        ByteSize::new(memory.size),
        alignment,
        fields,
    ))
}
