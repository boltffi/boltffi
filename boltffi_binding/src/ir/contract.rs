use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};

use super::error_payloads::ErrorPayloadTypes;
use super::reference::DeclarationReferences;

use crate::{
    BindingError, BindingErrorKind, CanonicalName, ClassId, Decl, DeclarationId, DeclarationRef,
    NativeSymbol, NativeSymbolTable, Surface,
};

/// The Rust package whose API a [`Bindings`] describes.
///
/// The name is the source-of-truth identifier that generated module
/// names, diagnostics, and on-disk artifacts refer back to. The version
/// is the `Cargo.toml` value when present and exists for human-readable
/// messages; it is not part of contract identity.
///
/// # Example
///
/// A `Cargo.toml` with `name = "demo"` and `version = "0.2.1"` produces
/// a `PackageInfo` whose name canonicalizes to `["demo"]` and whose
/// version is `Some("0.2.1")`.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct PackageInfo {
    name: CanonicalName,
    version: Option<String>,
}

impl PackageInfo {
    pub(crate) fn new(name: CanonicalName, version: Option<String>) -> Self {
        Self { name, version }
    }

    /// Returns the package name.
    pub fn name(&self) -> &CanonicalName {
        &self.name
    }

    /// Returns the package version.
    pub fn version(&self) -> Option<&str> {
        self.version.as_deref()
    }
}

/// A validated classified API contract for one Rust crate and target call surface.
///
/// The declarations form a dependency-closed set paired with the FFI decisions for
/// surface `S`. A contract may contain the crate's complete exported API or a valid
/// subset selected for target coverage. The native symbol table contains exactly the
/// linker names referenced by that set.
///
/// A `Bindings<S>` is always valid by construction. Pattern matching
/// cannot witness duplicate ids or a
/// symbol table with inconsistent entries; the crate exposes no
/// fallible accessor that would hand back a partially constructed
/// value. A backend typed against `Bindings<S>` cannot accidentally
/// receive a `Bindings<S2>` for a different surface.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Bindings<S: Surface> {
    package: PackageInfo,
    decls: Vec<Decl<S>>,
    symbols: NativeSymbolTable,
}

impl<S: Surface> Bindings<S> {
    /// Returns the producing package.
    pub fn package(&self) -> &PackageInfo {
        &self.package
    }

    /// Returns the declarations.
    pub fn decls(&self) -> &[Decl<S>] {
        &self.decls
    }

    /// Returns whether a callback method receives this class as an argument.
    pub fn passes_class_to_callbacks(&self, class: ClassId) -> bool {
        self.decls
            .iter()
            .flat_map(Decl::imported_callables)
            .flat_map(|callable| callable.params())
            .any(|parameter| parameter.crossing().class_handle() == Some(class))
    }

    /// Returns the native symbol table.
    pub fn symbols(&self) -> &NativeSymbolTable {
        &self.symbols
    }

    /// Returns `Ok` when:
    ///
    /// - every native symbol has a callable spelling and a unique id and
    ///   name;
    /// - every declaration id is unique within its family;
    /// - every declaration reference resolves to the required declaration shape;
    /// - every callable inside every declaration satisfies its own
    ///   invariants (return slot, buffer shape compatibility, and so
    ///   on);
    /// - the symbol table contains exactly the native symbols referenced
    ///   by the declarations.
    ///
    /// Returns the first failed invariant otherwise.
    pub fn validate(&self) -> Result<(), BindingError> {
        self.validate_with(References::Complete)
    }

    fn validate_with(&self, references: References) -> Result<(), BindingError> {
        self.symbols.validate()?;
        self.validate_unique_decl_ids()?;
        self.validate_references(references)?;
        self.validate_streams()?;
        self.validate_classes()?;
        self.validate_callables()?;
        self.validate_symbol_membership()
    }

    /// Builds a contract from declarations, deriving the symbol table
    /// from every native symbol referenced by the declarations.
    ///
    /// The resulting table is the deduplicated union of every symbol
    /// the decls reference. Membership validation in
    /// [`Self::validate`] is therefore guaranteed to pass for the
    /// returned value; constructing through this entry point is the
    /// canonical way for the classifier to assemble a `Bindings<S>`
    /// without keeping a parallel symbol list in sync by hand.
    pub(crate) fn from_decls(
        package: PackageInfo,
        decls: Vec<Decl<S>>,
    ) -> Result<Self, BindingError> {
        Self::assemble(package, decls, References::Complete)
    }

    /// Returns the greatest dependency-closed subset of the requested declarations.
    ///
    /// Every retained declaration keeps its original identity and order. A requested
    /// declaration is removed when any declaration it references is not requested.
    /// Native symbols and derived declaration roles are rebuilt from the retained set.
    pub fn dependency_closed(
        &self,
        requested: &BTreeSet<DeclarationId>,
    ) -> Result<Self, BindingError> {
        let known = self.decls.iter().map(Decl::id).collect::<BTreeSet<_>>();
        if let Some(unknown) = requested.difference(&known).next() {
            return Err(BindingError::new(BindingErrorKind::UnknownDeclarationId(
                *unknown,
            )));
        }

        let reverse_references = self.decls.iter().fold(
            BTreeMap::<DeclarationId, BTreeSet<DeclarationId>>::new(),
            |mut reverse_references, declaration| {
                DeclarationReferences::from_decl(declaration)
                    .iter()
                    .for_each(|reference| {
                        reverse_references
                            .entry(reference.id())
                            .or_default()
                            .insert(declaration.id());
                    });
                reverse_references
            },
        );
        let mut retained = requested.clone();
        let mut removed = known
            .difference(requested)
            .copied()
            .collect::<VecDeque<_>>();
        while let Some(removed_id) = removed.pop_front() {
            reverse_references
                .get(&removed_id)
                .into_iter()
                .flat_map(|dependents| dependents.iter().copied())
                .for_each(|dependent| {
                    if retained.remove(&dependent) {
                        removed.push_back(dependent);
                    }
                });
        }

        let decls = self
            .decls
            .iter()
            .filter(|declaration| retained.contains(&declaration.id()))
            .cloned()
            .collect();
        Self::from_decls(self.package.clone(), decls)
    }

    /// Checks the declarations one macro invocation owns and hands them back. They may
    /// reference declarations of other invocations, so they never form a `Bindings`.
    pub(crate) fn check_invocation_decls(
        package: PackageInfo,
        decls: Vec<Decl<S>>,
    ) -> Result<Vec<Decl<S>>, BindingError> {
        Self::assemble(package, decls, References::Present).map(|bindings| bindings.decls)
    }

    fn assemble(
        package: PackageInfo,
        mut decls: Vec<Decl<S>>,
        references: References,
    ) -> Result<Self, BindingError> {
        ErrorPayloadTypes::from_decls(&decls).apply_decls(&mut decls);
        let symbols = NativeSymbolTable::from_decls(&decls)?;
        let bindings = Self {
            package,
            decls,
            symbols,
        };
        bindings.validate_with(references)?;
        Ok(bindings)
    }

    fn validate_unique_decl_ids(&self) -> Result<(), BindingError> {
        self.decls
            .iter()
            .map(Decl::id)
            .try_fold(HashSet::new(), |mut seen, decl_id| {
                if seen.insert(decl_id) {
                    Ok(seen)
                } else {
                    Err(BindingError::new(BindingErrorKind::DuplicateDeclarationId(
                        decl_id,
                    )))
                }
            })
            .map(|_| ())
    }

    fn validate_callables(&self) -> Result<(), BindingError> {
        for decl in &self.decls {
            for callable in decl.exported_callables() {
                callable.validate()?;
            }
            for callable in decl.imported_callables() {
                callable.validate()?;
            }
        }
        Ok(())
    }

    fn validate_references(&self, references: References) -> Result<(), BindingError> {
        let declarations = self
            .decls
            .iter()
            .map(|declaration| (declaration.id(), DeclarationRef::from(declaration)))
            .collect::<BTreeMap<_, _>>();
        self.decls.iter().try_for_each(|declaration| {
            let owner = declaration.id();
            DeclarationReferences::from_decl(declaration)
                .iter()
                .try_for_each(|reference| {
                    let referenced = reference.id();
                    match declarations.get(&referenced).copied() {
                        None if references == References::Present => Ok(()),
                        None => Err(BindingError::new(
                            BindingErrorKind::MissingDeclarationReference { owner, referenced },
                        )),
                        Some(actual) if !reference.accepts(actual) => Err(BindingError::new(
                            BindingErrorKind::InvalidDeclarationReference {
                                owner,
                                referenced,
                                expected: reference.shape(),
                            },
                        )),
                        Some(_) => Ok(()),
                    }
                })
        })
    }

    fn validate_streams(&self) -> Result<(), BindingError> {
        for decl in &self.decls {
            if let Decl::Stream(stream) = decl {
                stream.item().validate()?;
            }
        }
        Ok(())
    }

    fn validate_classes(&self) -> Result<(), BindingError> {
        self.decls.iter().try_for_each(|decl| match decl {
            Decl::Class(class) => class.validate(),
            _ => Ok(()),
        })
    }

    fn validate_symbol_membership(&self) -> Result<(), BindingError> {
        let registered: HashSet<&NativeSymbol> = self.symbols.symbols().iter().collect();
        let referenced = self.decls.iter().flat_map(Decl::native_symbols).try_fold(
            HashSet::new(),
            |mut referenced, symbol| {
                if !registered.contains(symbol) {
                    return Err(BindingError::new(BindingErrorKind::UnregisteredSymbol(
                        symbol.name().as_str().to_owned(),
                    )));
                }
                referenced.insert(symbol);
                Ok(referenced)
            },
        )?;
        self.symbols
            .symbols()
            .iter()
            .find(|symbol| !referenced.contains(symbol))
            .map_or(Ok(()), |symbol| {
                Err(BindingError::new(BindingErrorKind::UnreferencedSymbol(
                    symbol.name().as_str().to_owned(),
                )))
            })
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum References {
    Complete,
    Present,
}

/// Target surface a lowering or a build is for.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum BindingMetadataSurface {
    /// Native dynamic-library surface.
    Native,
    /// WebAssembly `wasm32-unknown-unknown` surface.
    Wasm32,
}

impl BindingMetadataSurface {
    /// Selects the surface a Cargo target triple compiles for.
    ///
    /// Any `wasm32*` triple resolves to [`Self::Wasm32`]; everything else,
    /// including the absence of an explicit triple, resolves to
    /// [`Self::Native`].
    pub fn from_target_triple(triple: Option<&str>) -> Self {
        match triple {
            Some(triple) if triple.starts_with("wasm32") => Self::Wasm32,
            _ => Self::Native,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use boltffi_ast::PackageInfo as SourcePackageInfo;

    use crate::{
        BindingErrorKind, Bindings, Decl, DeclarationId, DeclarationRef, FunctionId, Native,
        NativeSymbolTable, RecordDecl, lower,
    };

    #[test]
    fn dependency_closed_prunes_dependency_chains() {
        let bindings = lower_bindings(
            r#"
            #[repr(C)]
            #[data]
            pub struct Point {
                pub x: i32,
            }

            #[data]
            pub struct Envelope {
                pub point: Point,
            }

            #[export]
            pub fn echo(value: Envelope) -> Envelope { value }
            "#,
        );
        let envelope = declaration_id(&bindings, "Envelope");
        let echo = declaration_id(&bindings, "echo");

        let bindings = bindings
            .dependency_closed(&BTreeSet::from([envelope, echo]))
            .expect("closed retention");

        assert!(bindings.decls().is_empty());
        assert!(bindings.symbols().symbols().is_empty());
    }

    #[test]
    fn dependency_closed_preserves_admitted_cycles() {
        let bindings = lower_bindings(
            r#"
            #[data]
            pub struct Left {
                pub right: Option<Right>,
            }

            #[data]
            pub struct Right {
                pub left: Option<Left>,
            }
            "#,
        );
        let left = declaration_id(&bindings, "Left");
        let right = declaration_id(&bindings, "Right");
        let retained_cycle = bindings
            .dependency_closed(&BTreeSet::from([left, right]))
            .expect("cycle retention");
        let broken_cycle = bindings
            .dependency_closed(&BTreeSet::from([left]))
            .expect("broken cycle retention");

        assert_eq!(
            retained_cycle
                .decls()
                .iter()
                .map(Decl::id)
                .collect::<BTreeSet<_>>(),
            BTreeSet::from([left, right])
        );
        assert!(broken_cycle.decls().is_empty());
    }

    #[test]
    fn dependency_closed_recomputes_derived_roles() {
        let bindings = lower_bindings(
            r#"
            #[repr(C)]
            #[data]
            pub struct Problem {
                pub code: i32,
            }

            #[repr(C)]
            #[data]
            pub struct Point {
                pub x: i32,
            }

            #[repr(i32)]
            #[data]
            pub enum Failure {
                Invalid = 1,
            }

            #[export]
            pub fn fail_record() -> Result<(), Problem> { Ok(()) }

            #[export]
            pub fn fail_enum() -> Result<(), Failure> { Ok(()) }

            #[export]
            pub fn maybe(value: Option<Point>) -> Option<Point> { value }
            "#,
        );
        let problem = declaration_id(&bindings, "Problem");
        let point = declaration_id(&bindings, "Point");
        let failure = declaration_id(&bindings, "Failure");
        assert!(record(&bindings, problem).is_error_payload());
        assert!(record(&bindings, problem).is_codec_payload());
        assert!(record(&bindings, point).is_codec_payload());
        assert!(enumeration(&bindings, failure).is_error_payload());

        let bindings = bindings
            .dependency_closed(&BTreeSet::from([problem, point, failure]))
            .expect("role retention");

        assert!(!record(&bindings, problem).is_error_payload());
        assert!(!record(&bindings, problem).is_codec_payload());
        assert!(!record(&bindings, point).is_codec_payload());
        assert!(!enumeration(&bindings, failure).is_error_payload());
    }

    #[test]
    fn derived_roles_follow_nested_type_and_codec_plans() {
        let bindings = lower_bindings(
            r#"
            #[repr(C)]
            #[data]
            pub struct Problem {
                pub code: i32,
            }

            #[repr(C)]
            #[data]
            pub struct Point {
                pub x: i32,
            }

            #[repr(i32)]
            #[data]
            pub enum Failure {
                Invalid = 1,
            }

            #[data]
            pub struct Envelope {
                pub record_results: Vec<Result<i32, Problem>>,
                pub enum_results: Option<Result<i32, Failure>>,
                pub points: Vec<Point>,
            }
            "#,
        );
        let problem = declaration_id(&bindings, "Problem");
        let point = declaration_id(&bindings, "Point");
        let failure = declaration_id(&bindings, "Failure");

        assert!(record(&bindings, problem).is_error_payload());
        assert!(record(&bindings, problem).is_codec_payload());
        assert!(record(&bindings, point).is_codec_payload());
        assert!(enumeration(&bindings, failure).is_error_payload());
    }

    #[test]
    fn dependency_closed_preserves_identity_order_and_first_seen_symbols() {
        let bindings = lower_bindings(
            r#"
            #[export]
            pub fn first(value: i32) -> i32 { value }

            #[export]
            pub fn second(value: i32) -> i32 { value }

            #[export]
            pub fn third(value: i32) -> i32 { value }
            "#,
        );
        let package = bindings.package().clone();
        let first = declaration_id(&bindings, "first");
        let third = declaration_id(&bindings, "third");

        let bindings = bindings
            .dependency_closed(&BTreeSet::from([first, third]))
            .expect("ordered retention");

        assert_eq!(bindings.package(), &package);
        assert_eq!(
            bindings.decls().iter().map(Decl::id).collect::<Vec<_>>(),
            vec![first, third]
        );
        assert_eq!(
            bindings
                .symbols()
                .symbols()
                .iter()
                .map(|symbol| symbol.name().as_str())
                .collect::<Vec<_>>(),
            vec![
                "boltffi_function_4demo5first",
                "boltffi_function_4demo5third"
            ]
        );
    }

    #[test]
    fn dependency_closed_rejects_unknown_ids_without_mutation() {
        let bindings = lower_bindings(
            r#"
            #[export]
            pub fn value() -> i32 { 1 }
            "#,
        );
        let original = bindings.clone();
        let unknown = DeclarationId::Function(FunctionId::from_raw(u32::MAX));

        let error = bindings
            .dependency_closed(&BTreeSet::from([unknown]))
            .expect_err("unknown declaration");

        assert_eq!(
            error.kind(),
            &BindingErrorKind::UnknownDeclarationId(unknown)
        );
        assert_eq!(bindings, original);
    }

    #[test]
    fn validation_rejects_missing_declaration_references() {
        let mut bindings = lower_bindings(
            r#"
            #[repr(C)]
            #[data]
            pub struct Point {
                pub x: i32,
            }

            #[export]
            pub fn echo(value: Point) -> Point { value }
            "#,
        );
        let point = declaration_id(&bindings, "Point");
        let echo = declaration_id(&bindings, "echo");
        bindings
            .decls
            .retain(|declaration| declaration.id() != point);

        let error = bindings.validate().expect_err("missing record reference");

        assert_eq!(
            error.kind(),
            &BindingErrorKind::MissingDeclarationReference {
                owner: echo,
                referenced: point,
            }
        );
    }

    #[test]
    fn validation_rejects_unreferenced_native_symbols() {
        let mut bindings = lower_bindings(
            r#"
            #[export]
            pub fn first() -> i32 { 1 }

            #[export]
            pub fn second() -> i32 { 2 }
            "#,
        );
        let second = declaration_id(&bindings, "second");
        bindings
            .decls
            .retain(|declaration| declaration.id() != second);

        let error = bindings.validate().expect_err("unreferenced native symbol");

        assert_eq!(
            error.kind(),
            &BindingErrorKind::UnreferencedSymbol("boltffi_function_4demo6second".to_owned())
        );
    }

    #[test]
    fn validation_rejects_referenced_symbols_missing_from_the_table() {
        let mut bindings = lower_bindings(
            r#"
            #[export]
            pub fn value() -> i32 { 1 }
            "#,
        );
        let missing = bindings.symbols().symbols()[0].clone();
        bindings.symbols = NativeSymbolTable::from_symbols(Vec::new()).expect("empty symbol table");

        let error = bindings.validate().expect_err("unregistered native symbol");

        assert_eq!(
            error.kind(),
            &BindingErrorKind::UnregisteredSymbol(missing.name().as_str().to_owned())
        );
    }

    fn lower_bindings(source: &str) -> Bindings<Native> {
        let file = syn::parse_str(source).expect("valid source fixture");
        let source = boltffi_test_source::scan_file(file, SourcePackageInfo::new("demo", None))
            .expect("source fixture scans");
        lower::<Native>(&boltffi_testing::compiled(source.clone())).expect("source fixture lowers")
    }

    fn declaration_id(bindings: &Bindings<Native>, name: &str) -> DeclarationId {
        bindings
            .decls()
            .iter()
            .map(DeclarationRef::from)
            .find(|declaration| declaration_name(*declaration) == name)
            .map(DeclarationRef::id)
            .unwrap_or_else(|| panic!("missing declaration {name}"))
    }

    fn declaration_name(declaration: DeclarationRef<'_, Native>) -> &str {
        match declaration {
            DeclarationRef::Record(record) => record.name(),
            DeclarationRef::Enum(enumeration) => enumeration.name(),
            DeclarationRef::Function(function) => function.name(),
            DeclarationRef::Class(class) => class.name(),
            DeclarationRef::Callback(callback) => callback.name(),
            DeclarationRef::Stream(stream) => stream.name(),
            DeclarationRef::Constant(constant) => constant.name(),
            DeclarationRef::CustomType(custom_type) => custom_type.name(),
        }
        .source_spelling()
        .expect("source spelling")
    }

    fn record(bindings: &Bindings<Native>, id: DeclarationId) -> &RecordDecl<Native> {
        bindings
            .decls()
            .iter()
            .map(DeclarationRef::from)
            .find(|declaration| declaration.id() == id)
            .and_then(DeclarationRef::record)
            .expect("record declaration")
    }

    fn enumeration(bindings: &Bindings<Native>, id: DeclarationId) -> &crate::EnumDecl<Native> {
        bindings
            .decls()
            .iter()
            .map(DeclarationRef::from)
            .find(|declaration| declaration.id() == id)
            .and_then(DeclarationRef::enumeration)
            .expect("enum declaration")
    }
}
