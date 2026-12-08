use super::{FfiBuf, FfiSpan};

/// An encoded value a Rust function reads and replaces.
///
/// Foreign code lends the current bytes in `input` for the call and takes
/// ownership of the bytes Rust writes into `output`.
#[repr(C)]
#[derive(Default)]
pub struct FfiWriteback {
    pub input: FfiSpan,
    pub output: FfiBuf,
}
