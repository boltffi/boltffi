use std::collections::HashSet;

use boltffi_ast::{
    ClassDef, ConstantDef, ConstantOwner, EnumId, Path, RecordId, SourceContract, TypeExpr,
};
use boltffi_binding::SurfaceLower;
use proc_macro2::TokenStream;
use quote::quote;
use syn::{Path as RustPath, Type, parse::Parse};

use crate::expansion::{
    contract::Expansion,
    crossing,
    error::Error,
    rust_api,
    wrapper::{self, target::Target},
};

pub struct Expander<'lowered> {
    source: &'lowered SourceContract,
    selected: HashSet<String>,
    extends_classes: bool,
}

fn named<T: Parse>(id: &str, mismatch: &'static str) -> Result<T, Error> {
    let name = id.rsplit_once("::").map_or(id, |(_, name)| name);
    syn::parse_str(name).map_err(|_| Error::message(mismatch))
}

impl<'lowered> Expander<'lowered> {
    pub fn invocation(
        contract: &'lowered SourceContract,
        selected: impl IntoIterator<Item = String>,
    ) -> Self {
        Self {
            source: contract,
            selected: selected.into_iter().collect(),
            extends_classes: false,
        }
    }

    pub fn extending_classes(mut self) -> Self {
        self.extends_classes = true;
        self
    }

    pub fn surface<S: Target>(
        &self,
        expansion: &Expansion<'lowered, S>,
    ) -> Result<TokenStream, Error> {
        let callbacks = self.callbacks(expansion)?;
        let records = self.records(expansion)?;
        let enumerations = self.enumerations(expansion)?;
        let classes = self.classes(expansion)?;
        let streams = self.streams(expansion)?;
        let constants = self.constants(expansion)?;
        let functions = self.functions(expansion)?;

        Ok(quote! {
            #(#callbacks)*
            #(#records)*
            #(#enumerations)*
            #(#classes)*
            #(#streams)*
            #(#constants)*
            #(#functions)*
        })
    }

    pub fn record_runtime<S: SurfaceLower>(
        &self,
        id: &RecordId,
        expansion: &Expansion<'lowered, S>,
    ) -> Result<TokenStream, Error> {
        let source = self
            .source
            .records
            .iter()
            .find(|record| &record.id == id)
            .ok_or(Error::WrongDeclaration)?;
        let runtime =
            wrapper::record::Record::new(expansion.pair(source)?, expansion).render_runtime()?;
        let crossings = crossing::declared_impls::<S>(
            self.source,
            &TypeExpr::record(source.id.clone(), Path::single(source.name.spelling())),
            &source.name,
        )?;
        Ok(quote! {
            #runtime
            #crossings
        })
    }

    pub fn enumeration_runtime<S: SurfaceLower>(
        &self,
        id: &EnumId,
        expansion: &Expansion<'lowered, S>,
    ) -> Result<TokenStream, Error> {
        let source = self
            .source
            .enums
            .iter()
            .find(|enumeration| &enumeration.id == id)
            .ok_or(Error::WrongDeclaration)?;
        let runtime = wrapper::enumeration::Enumeration::new(expansion.pair(source)?, expansion)
            .render_runtime()?;
        let crossings = crossing::declared_impls::<S>(
            self.source,
            &TypeExpr::Enum {
                id: source.id.clone(),
                path: Path::single(source.name.spelling()),
            },
            &source.name,
        )?;
        Ok(quote! {
            #runtime
            #crossings
        })
    }

    fn selected(&self, id: &str) -> bool {
        self.selected.contains(id)
    }

    fn declared_type(id: &str) -> Result<Type, Error> {
        named(id, "declaration name is not a Rust type")
    }

    fn owner_path(&self, id: &str) -> Result<RustPath, Error> {
        let package = self.source.package.name.replace('-', "_");
        match id.split("::").next() == Some(package.as_str()) {
            true => named(id, "callable owner name is not a Rust path"),
            false => Err(Error::UnsupportedExpansion(
                "dependency callable owner is not visible",
            )),
        }
    }

    fn constant_owner(
        &self,
        constant: &ConstantDef,
    ) -> Result<Option<(rust_api::CallableOwner<'lowered>, RustPath)>, Error> {
        let Some(owner) = constant.owner.as_ref() else {
            return Ok(None);
        };
        let rust_type = self.owner_path(owner.as_str())?;
        let owner = match owner {
            ConstantOwner::Record(id) => self
                .source
                .records
                .iter()
                .find(|record| &record.id == id)
                .map(rust_api::CallableOwner::Record),
            ConstantOwner::Enum(id) => self
                .source
                .enums
                .iter()
                .find(|enumeration| &enumeration.id == id)
                .map(rust_api::CallableOwner::Enum),
            ConstantOwner::Class(id) => self
                .source
                .classes
                .iter()
                .find(|class| &class.id == id)
                .map(rust_api::CallableOwner::Class),
        }
        .ok_or(Error::message(
            "associated constant owner declaration is missing",
        ))?;
        Ok(Some((owner, rust_type)))
    }

    fn callbacks<S: Target>(
        &self,
        expansion: &Expansion<'lowered, S>,
    ) -> Result<Vec<TokenStream>, Error> {
        self.source
            .traits
            .iter()
            .filter(|source| self.selected(source.id.as_str()))
            .map(|source| {
                S::callback_trait(wrapper::callback::Trait::new(
                    expansion.pair(source)?,
                    expansion,
                ))
                .map_err(|error| error.in_declaration(&source.id))
            })
            .collect()
    }

    fn records<S: Target>(
        &self,
        expansion: &Expansion<'lowered, S>,
    ) -> Result<Vec<TokenStream>, Error> {
        self.source
            .records
            .iter()
            .filter(|source| self.selected(source.id.as_str()))
            .map(|source| {
                wrapper::record::Record::new(expansion.pair(source)?, expansion)
                    .render_exports(Self::declared_type(source.id.as_str())?)
            })
            .collect()
    }

    fn enumerations<S: Target>(
        &self,
        expansion: &Expansion<'lowered, S>,
    ) -> Result<Vec<TokenStream>, Error> {
        self.source
            .enums
            .iter()
            .filter(|source| self.selected(source.id.as_str()))
            .map(|source| {
                wrapper::enumeration::Enumeration::new(expansion.pair(source)?, expansion)
                    .render_exports(Self::declared_type(source.id.as_str())?)
            })
            .collect()
    }

    fn classes<S: Target>(
        &self,
        expansion: &Expansion<'lowered, S>,
    ) -> Result<Vec<TokenStream>, Error> {
        self.source
            .classes
            .iter()
            .filter(|source| self.selected(source.id.as_str()))
            .map(|source| {
                self.class(source, expansion)
                    .map_err(|error| error.in_declaration(&source.id))
            })
            .collect()
    }

    fn class<S: Target>(
        &self,
        source: &'lowered ClassDef,
        expansion: &Expansion<'lowered, S>,
    ) -> Result<TokenStream, Error> {
        let class = wrapper::class::Class::new(expansion.pair(source)?, expansion)
            .extending(self.extends_classes)
            .render()?;
        let crossings = match self.extends_classes {
            true => TokenStream::new(),
            false => crossing::declared_impls::<S>(
                self.source,
                &TypeExpr::Class {
                    id: source.id.clone(),
                    path: Path::single(source.name.spelling()),
                },
                &source.name,
            )?,
        };
        Ok(quote! {
            #class
            #crossings
        })
    }

    fn streams<S: Target>(
        &self,
        expansion: &Expansion<'lowered, S>,
    ) -> Result<Vec<TokenStream>, Error> {
        self.source
            .streams
            .iter()
            .filter(|source| self.selected(source.id.as_str()))
            .map(|source| match source.owner.as_ref() {
                Some(owner) => wrapper::stream::Stream::new(
                    expansion.pair(source)?,
                    self.owner_path(owner.as_str())?,
                )
                .render(),
                None => wrapper::stream::Stream::function(expansion.pair(source)?).render(),
            })
            .collect()
    }

    fn constants<S: Target>(
        &self,
        expansion: &Expansion<'lowered, S>,
    ) -> Result<Vec<TokenStream>, Error> {
        self.source
            .constants
            .iter()
            .filter(|source| {
                self.selected(source.id.as_str())
                    || source
                        .owner
                        .as_ref()
                        .is_some_and(|owner| self.selected(owner.as_str()))
            })
            .map(|source| {
                let constant = wrapper::constant::Constant::new(expansion.pair(source)?, expansion);
                match self.constant_owner(source)? {
                    Some((owner, rust_type)) => constant.with_owner(owner, rust_type).render(),
                    None => constant.render(),
                }
            })
            .collect()
    }

    fn functions<S: Target>(
        &self,
        expansion: &Expansion<'lowered, S>,
    ) -> Result<Vec<TokenStream>, Error> {
        self.source
            .functions
            .iter()
            .filter(|source| self.selected(source.id.as_str()))
            .map(|source| {
                wrapper::export::Export::function(expansion.pair(source)?, expansion)
                    .map_err(|error| error.in_declaration(&source.id))
            })
            .collect()
    }
}
