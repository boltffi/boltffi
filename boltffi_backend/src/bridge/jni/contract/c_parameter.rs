use crate::{
    bridge::c::{self, Identifier, Statement, TypeFragment},
    core::Result,
};

#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct CParameter {
    name: Identifier,
    ty: TypeFragment,
    declaration: Statement,
    class_release: Option<Identifier>,
}

impl CParameter {
    pub fn new(name: Identifier, ty: TypeFragment) -> Self {
        Self {
            declaration: Statement::new(format!("{ty} {name}")),
            name,
            ty,
            class_release: None,
        }
    }

    pub fn name(&self) -> &Identifier {
        &self.name
    }

    pub fn ty(&self) -> &TypeFragment {
        &self.ty
    }

    pub fn declaration(&self) -> &Statement {
        &self.declaration
    }

    pub fn class_release(&self) -> Option<&Identifier> {
        self.class_release.as_ref()
    }

    pub fn from_slot(slot: &c::Slot, class_release: Option<&Identifier>) -> Result<Self> {
        Ok(Self {
            name: Identifier::parse(slot.name())?,
            ty: TypeFragment::anonymous(slot.ty())?,
            declaration: TypeFragment::declaration(slot.ty(), slot.name())?,
            class_release: class_release.cloned(),
        })
    }

    pub fn slots_of(parameter: &c::Parameter) -> Result<Vec<Self>> {
        parameter
            .slots()
            .iter()
            .map(|slot| Self::from_slot(slot, parameter.class_release()))
            .collect()
    }
}
