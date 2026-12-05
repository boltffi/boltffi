pub const VOID: u8 = 0;
pub const BOOL: u8 = 1;
pub const I8: u8 = 2;
pub const U8: u8 = 3;
pub const I16: u8 = 4;
pub const U16: u8 = 5;
pub const I32: u8 = 6;
pub const U32: u8 = 7;
pub const I64: u8 = 8;
pub const U64: u8 = 9;
pub const ISIZE: u8 = 10;
pub const USIZE: u8 = 11;
pub const F32: u8 = 12;
pub const F64: u8 = 13;
/// A record of numbers, crossing as its own memory.
pub const RECORD: u8 = 20;
/// A C-style enum, crossing as its discriminant.
pub const ENUM: u8 = 21;
/// Bytes lent in a span and returned in a buffer.
pub const BUFFER: u8 = 22;
/// A handle to an exported class.
pub const HANDLE: u8 = 23;
/// Elements of numbers lent in place in a span that counts them, and
/// returned in a buffer.
pub const SPAN: u8 = 24;
/// A mutable borrow written back through a buffer.
pub const WRITEBACK: u8 = 25;
/// A mutable borrow of a slice of numbers, lent in a span that counts them.
pub const SPAN_MUT: u8 = 26;
/// An `Option` of a C-style enum, returned in the scalar slot of its
/// discriminant and passed encoded.
pub const OPTIONAL_ENUM: u8 = 27;
/// An `Option` of a number: add the number's kind.
pub const OPTION: u8 = 32;
/// A `Result` returned with its outcome: add the success value's kind.
pub const FALLIBLE: u8 = 64;

/// The kind of an `Option` of the number whose kind is `number`.
pub const fn option(number: u8) -> u8 {
    OPTION + number
}

/// The kind of a `Result` whose success value crosses as `success` does.
pub const fn fallible(success: u8) -> u8 {
    FALLIBLE + success
}
