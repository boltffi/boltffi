use std::collections::{HashMap, HashSet};

use boltffi_ast::{
    ClassDef, ConstantDef, DeclarationId as SourceDeclarationId, EnumDef, FunctionDef, RecordDef,
    SourceContract, StreamDef, TraitDef,
};
use boltffi_binding::{
    CallbackDecl, CallbackId, ClassDecl, ConstantDecl, Decl, DeclarationId, DeclarationMap,
    EnumDecl, FunctionDecl, LoweredInvocation, RecordDecl, StreamDecl, Surface,
};

use super::error::Error;

/// A source declaration and the lowered binding declaration it maps to.
pub struct DeclarationPair<'lowered, Source, Binding> {
    source: &'lowered Source,
    binding: &'lowered Binding,
}

impl<'lowered, Source, Binding> DeclarationPair<'lowered, Source, Binding> {
    pub fn source(&self) -> &'lowered Source {
        self.source
    }

    pub fn binding(&self) -> &'lowered Binding {
        self.binding
    }
}

/// A source declaration kind that lowers to exactly one binding declaration kind.
pub trait Declared<S: Surface>: Sized {
    type Binding;

    fn declaration_id(&self) -> SourceDeclarationId;

    fn binding(decl: &Decl<S>) -> Option<&Self::Binding>;
}

macro_rules! declared {
    ($($source:ident => $id:ident, $decl:ident => $binding:ident;)*) => {$(
        impl<S: Surface> Declared<S> for $source {
            type Binding = $binding<S>;

            fn declaration_id(&self) -> SourceDeclarationId {
                SourceDeclarationId::$id(self.id.clone())
            }

            fn binding(decl: &Decl<S>) -> Option<&$binding<S>> {
                match decl {
                    Decl::$decl(binding) => Some(binding.as_ref()),
                    _ => None,
                }
            }
        }
    )*};
}

declared! {
    RecordDef => Record, Record => RecordDecl;
    EnumDef => Enum, Enum => EnumDecl;
    FunctionDef => Function, Function => FunctionDecl;
    ClassDef => Class, Class => ClassDecl;
    TraitDef => Trait, Callback => CallbackDecl;
    StreamDef => Stream, Stream => StreamDecl;
    ConstantDef => Constant, Constant => ConstantDecl;
}

pub struct Expansion<'lowered, S: Surface> {
    declarations: &'lowered DeclarationMap,
    bindings: HashMap<DeclarationId, &'lowered Decl<S>>,
    local_callbacks: HashSet<CallbackId>,
}

impl<'lowered, S: Surface> Expansion<'lowered, S> {
    #[cfg(test)]
    pub fn new(lowered: &'lowered boltffi_binding::LoweredBindings<S>) -> Self {
        Self::from_decls(lowered.bindings().decls(), lowered.declarations())
    }

    pub fn invocation(lowered: &'lowered LoweredInvocation<S>) -> Self {
        Self::from_decls(lowered.decls(), lowered.declarations())
    }

    fn from_decls(decls: &'lowered [Decl<S>], declarations: &'lowered DeclarationMap) -> Self {
        Self {
            declarations,
            bindings: decls.iter().map(|decl| (decl.id(), decl)).collect(),
            local_callbacks: decls
                .iter()
                .filter_map(|decl| match decl {
                    Decl::Callback(callback) if callback.local_protocol().is_some() => {
                        Some(callback.id())
                    }
                    Decl::Record(_)
                    | Decl::Enum(_)
                    | Decl::Function(_)
                    | Decl::Class(_)
                    | Decl::Callback(_)
                    | Decl::Stream(_)
                    | Decl::Constant(_)
                    | Decl::CustomType(_) => None,
                })
                .collect(),
        }
    }

    pub fn with_lookup_traits(mut self, source: &SourceContract) -> Self {
        let declarations = self.declarations;
        self.local_callbacks.extend(
            source
                .traits
                .iter()
                .filter(|source| boltffi_binding::has_local_protocol(source))
                .filter_map(|source| {
                    match declarations.get(&SourceDeclarationId::Trait(source.id.clone())) {
                        Some(DeclarationId::Callback(id)) => Some(id),
                        _ => None,
                    }
                }),
        );
        self
    }

    pub fn has_local_callback(&self, id: CallbackId) -> bool {
        self.local_callbacks.contains(&id)
    }

    pub fn pair<D: Declared<S>>(
        &self,
        source: &'lowered D,
    ) -> Result<DeclarationPair<'lowered, D, D::Binding>, Error> {
        let source_id = source.declaration_id();
        let binding_id = self
            .declarations
            .get(&source_id)
            .ok_or_else(|| Error::MissingBinding(source_id.clone()))?;
        let decl = self
            .bindings
            .get(&binding_id)
            .copied()
            .ok_or(Error::MissingDeclaration(binding_id))?;
        D::binding(decl)
            .map(|binding| DeclarationPair { source, binding })
            .ok_or(Error::WrongDeclaration)
    }
}

#[cfg(test)]
mod cases;
