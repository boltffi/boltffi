use std::{borrow::Cow, error, fmt};

use boltffi_ast::DeclarationId as SourceDeclarationId;
use boltffi_binding::{DeclarationId, LowerError, SourceLocation, SourcePosition};

pub const FLOAT_MAP_KEY: &str = "a map key can't be `f32` or `f64`, since floats are not `Eq` or `Hash`; use an integer or \
     `String` key";

#[derive(Debug)]
pub enum Error {
    Lower(LowerError),

    MissingBinding(SourceDeclarationId),

    MissingDeclaration(DeclarationId),

    WrongDeclaration,

    UnsupportedExpansion(&'static str),

    Message(Cow<'static, str>),

    Located(Box<Error>, SourceLocation),
}

impl Error {
    pub fn message(message: impl Into<Cow<'static, str>>) -> Self {
        Self::Message(message.into())
    }

    /// Where in the source the error was raised, when the lowering pass or expansion knew it.
    pub fn location(&self) -> Option<&SourceLocation> {
        match self {
            Self::Lower(error) => Some(error.location()),
            Self::Located(_, location) => Some(location),
            _ => None,
        }
    }

    pub fn in_declaration(self, id: impl fmt::Display) -> Self {
        self.locate(|location| location.in_declaration(id))
    }

    pub fn in_member(self, name: impl fmt::Display) -> Self {
        self.locate(|location| location.in_member(name))
    }

    pub fn at(self, position: SourcePosition) -> Self {
        self.locate(|location| location.at(position))
    }

    fn locate(self, update: impl FnOnce(SourceLocation) -> SourceLocation) -> Self {
        match self {
            Self::Lower(error) => Self::Lower(error),
            Self::Located(error, location) => Self::Located(error, update(location)),
            error => Self::Located(Box::new(error), update(SourceLocation::default())),
        }
    }
}

impl From<LowerError> for Error {
    fn from(error: LowerError) -> Self {
        Self::Lower(error)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Lower(error) => error.fmt(formatter),
            Self::MissingBinding(id) => write!(formatter, "missing binding declaration for {id:?}"),
            Self::MissingDeclaration(id) => {
                write!(formatter, "missing lowered declaration for {id:?}")
            }
            Self::WrongDeclaration => {
                formatter.write_str("lowered declaration has the wrong source kind")
            }
            Self::UnsupportedExpansion(kind) => write!(formatter, "unsupported expansion: {kind}"),
            Self::Message(message) => formatter.write_str(message),
            Self::Located(error, _) => error.fmt(formatter),
        }
    }
}

impl error::Error for Error {}
