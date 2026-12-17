use boltffi_ast::{BaseTrait, FnSig, TraitBounds, TypeExpr};
use syn::Type;

use crate::expansion::{error::Error, rust_api::TypeTokens};

#[derive(Clone, Copy)]
pub enum ClosureSourceForm {
    ImplTrait,
    BoxedDyn,
    NullableBoxedDyn,
    FunctionPointer,
}

#[derive(Clone)]
pub struct Closure {
    form: ClosureSourceForm,
    signature: FnSig,
    source: TypeExpr,
}

impl Closure {
    pub fn new(type_expr: &TypeExpr) -> Result<Self, Error> {
        let (nullable, inner) = match type_expr {
            TypeExpr::Option(inner) => (true, inner.as_ref()),
            _ => (false, type_expr),
        };
        let (form, signature) = match (nullable, inner) {
            (false, TypeExpr::FnPtr(signature)) => {
                (ClosureSourceForm::FunctionPointer, signature.as_ref())
            }
            (false, TypeExpr::ImplTrait(bounds)) => {
                (ClosureSourceForm::ImplTrait, Self::signature_of(bounds)?)
            }
            (_, TypeExpr::Boxed(boxed)) => match boxed.as_ref() {
                TypeExpr::Dyn(bounds) => (
                    match nullable {
                        true => ClosureSourceForm::NullableBoxedDyn,
                        false => ClosureSourceForm::BoxedDyn,
                    },
                    Self::signature_of(bounds)?,
                ),
                _ => return Err(Self::mismatch()),
            },
            _ => return Err(Self::mismatch()),
        };
        Ok(Self {
            form,
            signature: signature.clone(),
            source: type_expr.clone(),
        })
    }

    pub const fn form(&self) -> ClosureSourceForm {
        self.form
    }

    pub const fn signature(&self) -> &FnSig {
        &self.signature
    }

    pub fn ty(&self) -> Result<Type, Error> {
        TypeTokens::new(&self.source).map(TypeTokens::into_type)
    }

    fn signature_of(bounds: &TraitBounds) -> Result<&FnSig, Error> {
        match &bounds.base {
            BaseTrait::Function(function_trait) => Ok(&function_trait.signature),
            BaseTrait::Named { .. } => Err(Self::mismatch()),
        }
    }

    fn mismatch() -> Error {
        Error::message("source closure type is not an inline closure")
    }
}
