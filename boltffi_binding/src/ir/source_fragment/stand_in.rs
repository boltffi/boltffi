use std::collections::{BTreeMap, HashSet};

use boltffi_ast::{
    BaseTrait, CanonicalName, ClassDef, ClassId, ClassThreadSafety, FnSig, RecordDef, RecordId,
    ReturnDef, SourceName, TraitDef, TraitId, TypeExpr,
};

use super::{SLOT_ID_PREFIX, SourceFragment, TypeNode, crate_segment, fragment_id};

/// What a methods block's attribute declares its target to be.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MethodsTarget {
    /// `#[export] impl`: an exported class.
    Class,
    /// `#[data(impl)]`: a data record or data enum.
    Data,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum StandIn {
    Value,
    Class,
    Trait,
    Pool,
}

pub(super) struct StandIns {
    ids: BTreeMap<String, StandIn>,
}

impl StandIns {
    pub(super) fn of(
        fragments: &mut [(SourceFragment, Vec<TypeNode>, String)],
        methods_target: Option<MethodsTarget>,
    ) -> Self {
        let declared = fragments
            .iter()
            .map(|(fragment, _, module)| fragment_id(fragment, module))
            .collect::<HashSet<_>>();
        let mut ids = BTreeMap::new();
        let target = match methods_target {
            Some(MethodsTarget::Class) => StandIn::Class,
            Some(MethodsTarget::Data) | None => StandIn::Value,
        };
        fragments.iter_mut().for_each(|(fragment, slots, _)| {
            let mut used = |slot: &str, stand_in: StandIn| {
                let Some(TypeNode::Id { id }) = slot
                    .parse::<usize>()
                    .ok()
                    .and_then(|index| slots.get(index))
                else {
                    return;
                };
                if declared.contains(id) {
                    return;
                }
                ids.entry(id.clone())
                    .and_modify(|known: &mut StandIn| *known = (*known).max(stand_in))
                    .or_insert(stand_in);
            };
            if let SourceFragment::Methods {
                target: written, ..
            } = fragment
            {
                Self::uses(written, target, &mut used);
            }
            fragment
                .member_types()
                .into_iter()
                .for_each(|type_expr| Self::uses(type_expr, StandIn::Value, &mut used));
        });
        Self { ids }
    }

    pub(super) fn into_fragments(self) -> Vec<(SourceFragment, Vec<TypeNode>, String)> {
        self.ids
            .into_iter()
            .map(|(id, stand_in)| {
                let name = SourceName::from_canonical(CanonicalName::single(
                    id.rsplit("::").next().unwrap_or(&id),
                ));
                let module = crate_segment(&id).to_owned();
                let fragment = match stand_in {
                    StandIn::Value => {
                        SourceFragment::Record(RecordDef::new(RecordId::new(&id), name))
                    }
                    StandIn::Class => {
                        let mut class = ClassDef::new(ClassId::new(&id), name);
                        class.thread_safety = ClassThreadSafety::UnsafeSingleThreaded;
                        SourceFragment::Class(class)
                    }
                    StandIn::Trait => SourceFragment::Trait(TraitDef::new(TraitId::new(&id), name)),
                    StandIn::Pool => SourceFragment::InternedStringPool {
                        id: id.clone(),
                        values: Vec::new(),
                    },
                };
                (fragment, Vec::new(), module)
            })
            .collect()
    }
}

impl StandIns {
    fn signature(signature: &FnSig, used: &mut impl FnMut(&str, StandIn)) {
        signature
            .parameters
            .iter()
            .for_each(|parameter| Self::uses(parameter, StandIn::Value, used));
        if let ReturnDef::Value(expr) = &signature.returns {
            Self::uses(expr, StandIn::Value, used);
        }
    }

    fn uses(expr: &TypeExpr, position: StandIn, used: &mut impl FnMut(&str, StandIn)) {
        match expr {
            TypeExpr::Record { id, .. } => {
                if let Some(slot) = id.as_str().strip_prefix(SLOT_ID_PREFIX) {
                    used(slot, position);
                }
            }
            TypeExpr::InternedString { pool_id, .. } => {
                if let Some(slot) = pool_id.strip_prefix(SLOT_ID_PREFIX) {
                    used(slot, StandIn::Pool);
                }
            }
            TypeExpr::Arc(inner) => Self::uses(inner, StandIn::Class, used),
            TypeExpr::Boxed(inner)
            | TypeExpr::Vec(inner)
            | TypeExpr::Slice(inner)
            | TypeExpr::Option(inner) => Self::uses(inner, StandIn::Value, used),
            TypeExpr::Result { ok, err } => {
                Self::uses(ok, StandIn::Value, used);
                Self::uses(err, StandIn::Value, used);
            }
            TypeExpr::Map { key, value, .. } => {
                Self::uses(key, StandIn::Value, used);
                Self::uses(value, StandIn::Value, used);
            }
            TypeExpr::Tuple(elements) => elements
                .iter()
                .for_each(|element| Self::uses(element, StandIn::Value, used)),
            TypeExpr::FnPtr(signature) => Self::signature(signature, used),
            TypeExpr::Dyn(bounds) | TypeExpr::ImplTrait(bounds) => match &bounds.base {
                BaseTrait::Named { id, .. } => {
                    if let Some(slot) = id.as_str().strip_prefix(SLOT_ID_PREFIX) {
                        used(slot, StandIn::Trait);
                    }
                }
                BaseTrait::Function(function_trait) => {
                    Self::signature(&function_trait.signature, used)
                }
            },
            _ => {}
        }
    }
}
