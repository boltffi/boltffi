/// The bytes one field takes in a record that crosses as its memory.
///
/// Eight-byte numbers align to eight bytes on most native targets and to
/// four on 32-bit x86. Every narrower field aligns to its width everywhere.
///
/// # Example
///
/// An `f64` field is `FieldLayout::scalar(8)`: eight bytes, aligned to eight
/// or to four.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FieldLayout {
    size: u64,
    widest_alignment: u64,
    narrowest_alignment: u64,
}

/// One item a record's `repr` attribute writes, as far as it can change the
/// layout.
///
/// # Example
///
/// `#[repr(C, align(8))]` writes `[Repr::C, Repr::Align(8)]`, and a bare
/// `packed` writes `Repr::Packed(1)`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Repr {
    C,
    Align(u64),
    Packed(u64),
    /// `transparent`, a primitive `repr`, or any `repr` this list does not name.
    Other,
}

/// The memory of a record that crosses as its own `repr(C)` memory.
///
/// It exists only for a record whose fields are all fixed-width numbers or
/// `bool`, land at the same offsets under every supported native ABI, and
/// keep the layout the record's `repr` asks for.
///
/// # Example
///
/// `struct Point { x: f64, y: f64 }` has the memory layout of size 16,
/// alignment 8, with `x` at offset 0 and `y` at offset 8.
#[derive(Clone, Copy, Debug)]
pub struct MemoryLayout<'fields> {
    fields: &'fields [Option<FieldLayout>],
    placed: Placement,
}

/// The byte offsets of a record's fields, read in declaration order.
///
/// # Example
///
/// For `struct Point { x: f64, y: f64 }`, `next` returns `Some(0)`, then
/// `Some(8)`, then `None`.
#[derive(Clone, Copy, Debug)]
pub struct Offsets<'fields> {
    fields: &'fields [Option<FieldLayout>],
    placed: Placement,
}

#[derive(Clone, Copy, Debug)]
struct Placement {
    end: u64,
    widest_alignment: u64,
    narrowest_alignment: u64,
    last_offset: u64,
}

impl FieldLayout {
    /// The layout of a fixed-width number or `bool` that is `width` bytes wide.
    pub const fn scalar(width: u64) -> Self {
        let narrowest_alignment = if width == 8 { 4 } else { width };
        Self {
            size: width,
            widest_alignment: width,
            narrowest_alignment,
        }
    }
}

impl<'fields> MemoryLayout<'fields> {
    /// The memory of a record with this `repr` and these fields, or `None`
    /// when the record crosses encoded.
    ///
    /// `None` in `fields` marks a field that is not a fixed-width number or
    /// `bool`.
    pub const fn of(repr: &[Repr], fields: &'fields [Option<FieldLayout>]) -> Option<Self> {
        let Some(placed) = Placement::place_all(fields) else {
            return None;
        };
        let crosses_as_memory =
            !fields.is_empty() && placed.is_portable() && Repr::keep(repr, &placed);
        match crosses_as_memory {
            true => Some(Self { fields, placed }),
            false => None,
        }
    }
}

impl MemoryLayout<'_> {
    /// Returns the size in bytes, trailing padding included, so an array of
    /// such records has no gaps between elements.
    pub const fn size(&self) -> u64 {
        self.placed
            .end
            .next_multiple_of(self.placed.widest_alignment)
    }

    /// Returns the alignment: the widest alignment any field takes.
    pub const fn alignment(&self) -> u64 {
        self.placed.widest_alignment
    }

    /// Returns the field offsets, read once from the first field to the last.
    pub const fn offsets(&self) -> Offsets<'_> {
        Offsets {
            fields: self.fields,
            placed: Placement::START,
        }
    }

    /// Returns whether the fields sit at `offsets`, given in declaration
    /// order, which is how a record proves its compiled layout matches the
    /// one foreign code reads.
    pub const fn places_fields_at(&self, offsets: &[u64]) -> bool {
        let mut placed = self.offsets();
        let mut index = 0;
        while index < offsets.len() {
            match placed.next() {
                Some(offset) if offset == offsets[index] => index += 1,
                _ => return false,
            }
        }
        placed.next().is_none()
    }
}

impl Offsets<'_> {
    /// Returns the offset of the next field, or `None` after the last one.
    pub const fn next(&mut self) -> Option<u64> {
        let [Some(field), rest @ ..] = self.fields else {
            return None;
        };
        let Some(placed) = self.placed.place(*field) else {
            return None;
        };
        self.fields = rest;
        self.placed = placed;
        Some(placed.last_offset)
    }
}

impl Repr {
    const fn keep(written: &[Self], placed: &Placement) -> bool {
        match written {
            [] => true,
            written => Self::writes_c(written) && Self::all_keep(written, placed),
        }
    }

    const fn writes_c(written: &[Self]) -> bool {
        match written {
            [] => false,
            [Self::C, ..] => true,
            [_, rest @ ..] => Self::writes_c(rest),
        }
    }

    const fn all_keep(written: &[Self], placed: &Placement) -> bool {
        match written {
            [] => true,
            [item, rest @ ..] => item.keeps(placed) && Self::all_keep(rest, placed),
        }
    }

    const fn keeps(self, placed: &Placement) -> bool {
        match self {
            Self::C => true,
            Self::Align(bytes) => bytes <= placed.narrowest_alignment,
            Self::Packed(bytes) => bytes >= placed.widest_alignment,
            Self::Other => false,
        }
    }
}

impl Placement {
    const START: Self = Self {
        end: 0,
        widest_alignment: 1,
        narrowest_alignment: 1,
        last_offset: 0,
    };

    const fn place_all(fields: &[Option<FieldLayout>]) -> Option<Self> {
        let mut placed = Self::START;
        let mut index = 0;
        while index < fields.len() {
            let Some(field) = fields[index] else {
                return None;
            };
            let Some(next) = placed.place(field) else {
                return None;
            };
            placed = next;
            index += 1;
        }
        Some(placed)
    }

    const fn place(self, field: FieldLayout) -> Option<Self> {
        let offset = self.end.next_multiple_of(field.widest_alignment);
        if offset != self.end.next_multiple_of(field.narrowest_alignment) {
            return None;
        }
        Some(Self {
            end: offset + field.size,
            widest_alignment: wider(self.widest_alignment, field.widest_alignment),
            narrowest_alignment: wider(self.narrowest_alignment, field.narrowest_alignment),
            last_offset: offset,
        })
    }

    const fn is_portable(&self) -> bool {
        self.end.next_multiple_of(self.widest_alignment)
            == self.end.next_multiple_of(self.narrowest_alignment)
    }
}

const fn wider(left: u64, right: u64) -> u64 {
    if left > right { left } else { right }
}

#[cfg(test)]
mod tests {
    use super::*;

    const F64: Option<FieldLayout> = Some(FieldLayout::scalar(8));
    const U8: Option<FieldLayout> = Some(FieldLayout::scalar(1));
    const U32: Option<FieldLayout> = Some(FieldLayout::scalar(4));

    #[test]
    fn a_record_of_numbers_crosses_as_its_memory() {
        let memory = MemoryLayout::of(&[], &[F64, F64]).expect("crosses as memory");

        assert_eq!(memory.size(), 16);
        assert_eq!(memory.alignment(), 8);
        assert!(memory.places_fields_at(&[0, 8]));
        assert!(!memory.places_fields_at(&[0, 4]));
        assert!(!memory.places_fields_at(&[0]));
    }

    #[test]
    fn a_record_without_fields_crosses_encoded() {
        assert!(MemoryLayout::of(&[], &[]).is_none());
    }

    #[test]
    fn a_field_that_is_not_a_number_makes_the_record_cross_encoded() {
        assert!(MemoryLayout::of(&[], &[F64, None]).is_none());
    }

    #[test]
    fn a_layout_that_moves_on_32_bit_x86_crosses_encoded() {
        assert!(MemoryLayout::of(&[], &[U32, F64]).is_none());
    }

    #[test]
    fn a_tail_that_pads_differently_on_32_bit_x86_crosses_encoded() {
        assert!(MemoryLayout::of(&[], &[F64, U32]).is_none());
    }

    #[test]
    fn an_alignment_that_changes_nothing_keeps_the_record_in_memory() {
        assert!(MemoryLayout::of(&[Repr::C, Repr::Align(4)], &[U32, U32]).is_some());
    }

    #[test]
    fn an_alignment_that_raises_the_layout_crosses_encoded() {
        assert!(MemoryLayout::of(&[Repr::C, Repr::Align(16)], &[U32, U32]).is_none());
    }

    #[test]
    fn packing_that_lowers_the_layout_crosses_encoded() {
        assert!(MemoryLayout::of(&[Repr::C, Repr::Packed(1)], &[U8, U32]).is_none());
    }

    #[test]
    fn packing_that_changes_nothing_keeps_the_record_in_memory() {
        assert!(MemoryLayout::of(&[Repr::C, Repr::Packed(4)], &[U32, U32]).is_some());
    }

    #[test]
    fn modifiers_without_c_cross_encoded() {
        assert!(MemoryLayout::of(&[Repr::Align(4)], &[U32]).is_none());
    }

    #[test]
    fn another_repr_keeps_its_intent_and_crosses_encoded() {
        assert!(MemoryLayout::of(&[Repr::C, Repr::Other], &[U32]).is_none());
    }

    #[test]
    fn fields_take_their_natural_offsets() {
        let memory = MemoryLayout::of(&[], &[U8, U8, U32, F64]).expect("crosses as memory");

        assert!(memory.places_fields_at(&[0, 1, 4, 8]));
        assert_eq!(memory.size(), 16);
    }

    struct CLayout {
        offsets: Vec<u64>,
        size: u64,
        alignment: u64,
    }

    fn c_layout(widths: &[u64], alignment_of: fn(u64) -> u64) -> CLayout {
        let (offsets, end, alignment) = widths.iter().fold(
            (Vec::new(), 0, 1),
            |(mut offsets, end, alignment): (Vec<u64>, u64, u64), &width| {
                let offset = end.next_multiple_of(alignment_of(width));
                offsets.push(offset);
                (offsets, offset + width, alignment.max(alignment_of(width)))
            },
        );
        CLayout {
            offsets,
            size: end.next_multiple_of(alignment),
            alignment,
        }
    }

    fn records_of_up_to(fields: usize) -> Vec<Vec<u64>> {
        (0..fields)
            .scan(vec![Vec::new()], |records, _| {
                *records = records
                    .iter()
                    .flat_map(|record: &Vec<u64>| {
                        [1, 2, 4, 8].map(|width| [record.as_slice(), &[width]].concat())
                    })
                    .collect();
                Some(records.clone())
            })
            .flatten()
            .collect()
    }

    #[test]
    fn every_record_of_up_to_four_numbers_crosses_as_memory_exactly_when_every_abi_agrees() {
        records_of_up_to(4).iter().for_each(|widths| {
            let fields = widths
                .iter()
                .map(|&width| Some(FieldLayout::scalar(width)))
                .collect::<Vec<_>>();
            let widest = c_layout(widths, |width| width);
            let narrowest = c_layout(widths, |width| if width == 8 { 4 } else { width });
            let portable = widest.offsets == narrowest.offsets && widest.size == narrowest.size;
            let memory = MemoryLayout::of(&[], &fields);

            assert_eq!(memory.is_some(), portable, "{widths:?}");
            if let Some(memory) = memory {
                assert!(memory.places_fields_at(&widest.offsets), "{widths:?}");
                assert_eq!(memory.size(), widest.size, "{widths:?}");
                assert_eq!(memory.alignment(), widest.alignment, "{widths:?}");
            }
            [1, 2, 4, 8, 16].iter().for_each(|&modifier| {
                let aligned = MemoryLayout::of(&[Repr::C, Repr::Align(modifier)], &fields);
                let packed = MemoryLayout::of(&[Repr::C, Repr::Packed(modifier)], &fields);
                let keeps_alignment = modifier <= narrowest.alignment;
                let keeps_packing = modifier >= widest.alignment;
                assert_eq!(
                    aligned.is_some(),
                    portable && keeps_alignment,
                    "{widths:?} align({modifier})"
                );
                assert_eq!(
                    packed.is_some(),
                    portable && keeps_packing,
                    "{widths:?} packed({modifier})"
                );
                assert!(MemoryLayout::of(&[Repr::Align(modifier)], &fields).is_none());
            });
        });
    }

    #[test]
    fn a_record_of_small_fields_takes_their_alignment() {
        let memory = MemoryLayout::of(&[], &[U8, U8, U8]).expect("crosses as memory");

        assert_eq!(memory.alignment(), 1);
        assert_eq!(memory.size(), 3);
    }

    #[test]
    fn a_record_of_a_thousand_numbers_lays_out_in_const_evaluation() {
        static WIDE: [Option<FieldLayout>; 1000] = [F64; 1000];
        const OFFSETS: [u64; 1000] = {
            let mut offsets = [0; 1000];
            let mut index = 0;
            while index < offsets.len() {
                offsets[index] = index as u64 * 8;
                index += 1;
            }
            offsets
        };
        const LAID_OUT: bool = match MemoryLayout::of(&[], &WIDE) {
            Some(memory) => memory.size() == 8000 && memory.places_fields_at(&OFFSETS),
            None => false,
        };

        const { assert!(LAID_OUT) };
    }
}
