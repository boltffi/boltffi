use boltffi_binding::{ReadPlan, WritePlan};

use crate::{
    bridge::c::{ArgumentList, Expression, Identifier},
    core::Result,
    target::python::codec::{AdapterKey, Marshaling},
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BorrowedPayload {
    expression: Expression,
}

impl BorrowedPayload {
    /// Decodes the bytes `span`, an `FfiSpan`, lends.
    pub fn read(plan: &ReadPlan, span: Identifier) -> Result<Self> {
        let span = Expression::identifier(span);
        Ok(Self {
            expression: Expression::call(
                AdapterKey::read(plan).c_decoder()?,
                ArgumentList::from_iter([
                    Expression::member(span.clone(), "ptr"),
                    Expression::member(span, "len"),
                ]),
            ),
        })
    }

    pub fn expression(self) -> Expression {
        self.expression
    }

    pub fn marshaling(&self) -> Marshaling {
        Marshaling::none()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OwnedPayload {
    parser: Identifier,
}

impl OwnedPayload {
    pub fn write(plan: &WritePlan) -> Result<Self> {
        Ok(Self {
            parser: AdapterKey::write(plan).c_encoder()?,
        })
    }

    pub fn parser(&self) -> &Identifier {
        &self.parser
    }

    pub fn marshaling(&self) -> Marshaling {
        Marshaling::none()
    }
}
