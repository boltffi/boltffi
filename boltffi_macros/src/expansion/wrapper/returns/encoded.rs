use boltffi_binding::{native, wasm32};

use crate::expansion::error::Error;

pub trait ReturnedBuffer: Copy {
    fn require_by_value(self) -> Result<(), Error>;
}

impl ReturnedBuffer for native::BufferShape {
    fn require_by_value(self) -> Result<(), Error> {
        match self {
            Self::Buffer => Ok(()),
            Self::Span | Self::SpanMut | Self::Writeback => {
                Err(Error::UnsupportedExpansion("native encoded return shape"))
            }
        }
    }
}

impl ReturnedBuffer for wasm32::BufferShape {
    fn require_by_value(self) -> Result<(), Error> {
        match self {
            Self::Buffer => Ok(()),
            Self::Span | Self::SpanMut | Self::Writeback => {
                Err(Error::UnsupportedExpansion("wasm encoded return shape"))
            }
        }
    }
}
