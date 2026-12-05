mod index;
mod pair;

use std::collections::HashSet;

use boltffi_ast::{
    ClassDef, ConstantDef, DeclarationId as SourceDeclarationId, EnumDef, FunctionDef, RecordDef,
    SourceContract, StreamDef, TraitDef,
};
use boltffi_binding::{
    CallbackDecl, CallbackId, ClassDecl, ConstantDecl, Decl, DeclarationId, DeclarationMap,
    EnumDecl, FunctionDecl, LoweredInvocation, RecordDecl, StreamDecl, Surface,
};

use self::index::ExpansionIndex;
use self::pair::{PairedDeclaration, SourceDeclaration};
use super::error::Error;

pub use self::pair::DeclarationPair;

pub struct Expansion<'lowered, S: Surface> {
    decls: &'lowered [Decl<S>],
    declarations: &'lowered DeclarationMap,
    index: ExpansionIndex,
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
        let local_callbacks = decls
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
            .collect();
        Self {
            decls,
            declarations,
            index: ExpansionIndex::new(decls),
            local_callbacks,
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

    pub fn callback_trait(
        &self,
        source: &'lowered TraitDef,
    ) -> Result<DeclarationPair<'lowered, TraitDef, CallbackDecl<S>>, Error> {
        match self.index.paired(
            self.decls,
            self.declarations,
            SourceDeclaration::Callback(source),
        )? {
            PairedDeclaration::Callback(pair) => Ok(pair),
            _ => Err(Error::WrongDeclaration),
        }
    }

    pub fn record(
        &self,
        source: &'lowered RecordDef,
    ) -> Result<DeclarationPair<'lowered, RecordDef, RecordDecl<S>>, Error> {
        match self.index.paired(
            self.decls,
            self.declarations,
            SourceDeclaration::Record(source),
        )? {
            PairedDeclaration::Record(pair) => Ok(pair),
            _ => Err(Error::WrongDeclaration),
        }
    }

    pub fn enumeration(
        &self,
        source: &'lowered EnumDef,
    ) -> Result<DeclarationPair<'lowered, EnumDef, EnumDecl<S>>, Error> {
        match self.index.paired(
            self.decls,
            self.declarations,
            SourceDeclaration::Enum(source),
        )? {
            PairedDeclaration::Enum(pair) => Ok(pair),
            _ => Err(Error::WrongDeclaration),
        }
    }

    pub fn class(
        &self,
        source: &'lowered ClassDef,
    ) -> Result<DeclarationPair<'lowered, ClassDef, ClassDecl<S>>, Error> {
        match self.index.paired(
            self.decls,
            self.declarations,
            SourceDeclaration::Class(source),
        )? {
            PairedDeclaration::Class(pair) => Ok(pair),
            _ => Err(Error::WrongDeclaration),
        }
    }

    pub fn stream(
        &self,
        source: &'lowered StreamDef,
    ) -> Result<DeclarationPair<'lowered, StreamDef, StreamDecl<S>>, Error> {
        match self.index.paired(
            self.decls,
            self.declarations,
            SourceDeclaration::Stream(source),
        )? {
            PairedDeclaration::Stream(pair) => Ok(pair),
            _ => Err(Error::WrongDeclaration),
        }
    }

    pub fn constant(
        &self,
        source: &'lowered ConstantDef,
    ) -> Result<DeclarationPair<'lowered, ConstantDef, ConstantDecl<S>>, Error> {
        match self.index.paired(
            self.decls,
            self.declarations,
            SourceDeclaration::Constant(source),
        )? {
            PairedDeclaration::Constant(pair) => Ok(pair),
            _ => Err(Error::WrongDeclaration),
        }
    }

    pub fn function(
        &self,
        source: &'lowered FunctionDef,
    ) -> Result<DeclarationPair<'lowered, FunctionDef, FunctionDecl<S>>, Error> {
        match self.index.paired(
            self.decls,
            self.declarations,
            SourceDeclaration::Function(source),
        )? {
            PairedDeclaration::Function(pair) => Ok(pair),
            _ => Err(Error::WrongDeclaration),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::fs;
    use std::path::{Path as FsPath, PathBuf};
    use std::process::Command;

    use boltffi_ast::{
        AdditionalBound, AttributeInput, BaseTrait, CanonicalName, ClassDef, ClassId,
        ClassThreadSafety, ConstExpr, ConstantDef, ConstantId, CustomRemoteType,
        CustomTypeConverter, CustomTypeConverters, CustomTypeDef, CustomTypeId, EnumDef, EnumId,
        ExecutionKind, FieldDef, FnSig, FnTrait, FnTraitKind, FunctionDef, FunctionId,
        IntegerLiteral, Literal, MethodDef, MethodId, PackageInfo, ParameterDef, ParameterPassing,
        Path, Primitive, Receiver, RecordDef, RecordId, ReprAttr, ReprItem, ReturnDef, Source,
        SourceContract, SourceName, StreamDef, StreamId, TraitBounds, TraitDef, TraitId, TypeExpr,
        UserAttr, VariantDef, VariantPayload, Visibility,
    };
    use boltffi_binding::{Native, Wasm32, lower_with_declarations};
    use proc_macro2::TokenStream;
    use quote::quote;
    use syn::ItemFn;

    use super::Expansion;
    use crate::expansion::{crossing, error::Error, wrapper};

    struct GeneratedCrate {
        root: PathBuf,
    }

    impl GeneratedCrate {
        fn create(name: &str) -> Self {
            if cfg!(miri) {
                return Self {
                    root: PathBuf::new(),
                };
            }
            let root = workspace_root()
                .join("target")
                .join("wrapper-checks")
                .join(format!("{}-{}", name, std::process::id()));
            if root.exists() {
                fs::remove_dir_all(&root).expect("remove old generated crate");
            }
            fs::create_dir_all(root.join("src")).expect("create generated crate");
            Self { root }
        }

        fn cargo_check(&self) -> Command {
            let shared = workspace_root()
                .join("target")
                .join("wrapper-checks-target");
            let mut command = Command::new(cargo());
            command
                .args(["check", "--quiet", "--manifest-path"])
                .arg(self.root.join("Cargo.toml"))
                .env("CARGO_TARGET_DIR", &shared)
                .env("CARGO_BUILD_BUILD_DIR", &shared);
            command
        }

        fn write(&self, code: TokenStream) {
            if cfg!(miri) {
                return;
            }
            fs::write(self.root.join("Cargo.toml"), self.manifest()).expect("write Cargo.toml");
            let source = quote! {
                #![deny(warnings)]
                #code
                ::boltffi::scaffolding!();
            };
            fs::write(self.root.join("src/lib.rs"), source.to_string()).expect("write lib.rs");
        }

        fn check(&self) {
            if cfg!(miri) {
                return;
            }
            let output = self
                .cargo_check()
                .output()
                .expect("run cargo check for generated crate");
            assert!(
                output.status.success(),
                "generated crate failed to check\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }

        fn check_target(&self, target_triple: &str) {
            if cfg!(miri) {
                return;
            }
            assert!(
                target_installed(target_triple),
                "rust target {target_triple} is not installed"
            );
            let output = self
                .cargo_check()
                .arg("--target")
                .arg(target_triple)
                .output()
                .expect("run cargo target check for generated crate");
            assert!(
                output.status.success(),
                "generated crate failed to check for {target_triple}\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }

        fn manifest(&self) -> String {
            format!(
                "[package]\nname = \"generated_wrapper_check\"\nversion = \"0.0.0\"\nedition = \"2024\"\npublish = false\n\n[workspace]\n\n[dependencies]\nboltffi = {{ path = \"{}\" }}\n",
                workspace_root()
                    .join("boltffi")
                    .display()
                    .to_string()
                    .replace('\\', "/")
            )
        }
    }

    fn expansion_string(tokens: &TokenStream) -> String {
        const GUARD: &str = "# [allow (unexpected_cfgs)] let _boltffi_dart_sync_ffi = (# [cfg (boltffi_dart)] :: boltffi :: __dart_runtime :: SyncFfiScope :: enter () ,) ; ";
        tokens.to_string().replace(GUARD, "")
    }

    fn assert_wasm_expansion_matches_native(source: &SourceContract, syntax: ItemFn) {
        let native_lowered = lower_with_declarations::<Native>(source).expect("native bindings");
        let wasm_lowered = lower_with_declarations::<Wasm32>(source).expect("wasm bindings");
        let native = expand_function(
            &Expansion::new(&native_lowered),
            &source.functions[0],
            syntax.clone(),
        )
        .expect("native expansion");
        let wasm = expand_function(&Expansion::new(&wasm_lowered), &source.functions[0], syntax)
            .expect("wasm expansion");
        let native_cfg =
            quote! { #[cfg(any(not(target_arch = "wasm32"), target_os = "wasi"))] }.to_string();
        let wasm_cfg = quote! { #[cfg(target_arch = "wasm32")] }.to_string();

        assert_eq!(
            expansion_string(&wasm),
            expansion_string(&native).replace(&native_cfg, &wasm_cfg)
        );
    }

    fn assert_generated_crate_checks(name: &str, code: TokenStream) {
        let generated_crate = GeneratedCrate::create(name);
        generated_crate.write(crate::capture::with_trait_identities(code));
        generated_crate.check();
    }

    fn assert_generated_crate_checks_target(name: &str, target_triple: &str, code: TokenStream) {
        let generated_crate = GeneratedCrate::create(name);
        generated_crate.write(crate::capture::with_trait_identities(code));
        generated_crate.check_target(target_triple);
    }

    fn workspace_root() -> PathBuf {
        FsPath::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("workspace root")
            .to_path_buf()
    }

    fn cargo() -> OsString {
        std::env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"))
    }

    fn target_installed(target_triple: &str) -> bool {
        Command::new("rustup")
            .arg("target")
            .arg("list")
            .arg("--installed")
            .output()
            .ok()
            .is_some_and(|output| {
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout)
                        .lines()
                        .any(|installed| installed == target_triple)
            })
    }

    trait ExpansionTarget: boltffi_binding::SurfaceLower {
        fn function<'lowered>(
            expansion: &Expansion<'lowered, Self>,
            source: &'lowered FunctionDef,
        ) -> Result<TokenStream, Error>;

        fn record<'lowered>(
            expansion: &Expansion<'lowered, Self>,
            source: &'lowered RecordDef,
        ) -> Result<TokenStream, Error>;

        fn enumeration<'lowered>(
            expansion: &Expansion<'lowered, Self>,
            source: &'lowered EnumDef,
        ) -> Result<TokenStream, Error>;

        fn class<'lowered>(
            expansion: &Expansion<'lowered, Self>,
            source: &'lowered ClassDef,
        ) -> Result<TokenStream, Error>;

        fn stream<'lowered>(
            expansion: &Expansion<'lowered, Self>,
            stream: &'lowered StreamDef,
            owner: &'lowered ClassDef,
        ) -> Result<TokenStream, Error>;

        fn constant<'lowered>(
            expansion: &Expansion<'lowered, Self>,
            source: &'lowered ConstantDef,
        ) -> Result<TokenStream, Error>;
    }

    impl ExpansionTarget for Native {
        fn function<'lowered>(
            expansion: &Expansion<'lowered, Self>,
            source: &'lowered FunctionDef,
        ) -> Result<TokenStream, Error> {
            wrapper::export::Export::function(expansion.function(source)?, expansion)
        }

        fn record<'lowered>(
            expansion: &Expansion<'lowered, Self>,
            source: &'lowered RecordDef,
        ) -> Result<TokenStream, Error> {
            let runtime = wrapper::record::Record::new(expansion.record(source)?, expansion)
                .render_runtime()?;
            let rust_type = syn::parse_str(source.name.spelling()).map_err(|_| {
                Error::SourceSyntaxMismatch("source record name is not a Rust type")
            })?;
            let exports = wrapper::record::Record::new(expansion.record(source)?, expansion)
                .render_exports(rust_type)?;
            Ok(quote! {
                #runtime
                #exports
            })
        }

        fn enumeration<'lowered>(
            expansion: &Expansion<'lowered, Self>,
            source: &'lowered EnumDef,
        ) -> Result<TokenStream, Error> {
            let runtime =
                wrapper::enumeration::Enumeration::new(expansion.enumeration(source)?, expansion)
                    .render_runtime()?;
            let rust_type = syn::parse_str(source.name.spelling())
                .map_err(|_| Error::SourceSyntaxMismatch("source enum name is not a Rust type"))?;
            let exports =
                wrapper::enumeration::Enumeration::new(expansion.enumeration(source)?, expansion)
                    .render_exports(rust_type)?;
            Ok(quote! {
                #runtime
                #exports
            })
        }

        fn class<'lowered>(
            expansion: &Expansion<'lowered, Self>,
            source: &'lowered ClassDef,
        ) -> Result<TokenStream, Error> {
            wrapper::class::Class::new(expansion.class(source)?, expansion).render()
        }

        fn stream<'lowered>(
            expansion: &Expansion<'lowered, Self>,
            stream: &'lowered StreamDef,
            owner: &'lowered ClassDef,
        ) -> Result<TokenStream, Error> {
            let owner_rust_type = syn::parse_str(owner.name.spelling()).map_err(|_| {
                Error::SourceSyntaxMismatch("source stream owner name is not a Rust path")
            })?;
            wrapper::stream::Stream::new(
                expansion.stream(stream)?,
                expansion.class(owner)?,
                owner_rust_type,
            )
            .render()
        }

        fn constant<'lowered>(
            expansion: &Expansion<'lowered, Self>,
            source: &'lowered ConstantDef,
        ) -> Result<TokenStream, Error> {
            wrapper::constant::Constant::new(expansion.constant(source)?, expansion).render()
        }
    }

    impl ExpansionTarget for Wasm32 {
        fn function<'lowered>(
            expansion: &Expansion<'lowered, Self>,
            source: &'lowered FunctionDef,
        ) -> Result<TokenStream, Error> {
            wrapper::export::Export::function(expansion.function(source)?, expansion)
        }

        fn record<'lowered>(
            expansion: &Expansion<'lowered, Self>,
            source: &'lowered RecordDef,
        ) -> Result<TokenStream, Error> {
            let runtime = wrapper::record::Record::new(expansion.record(source)?, expansion)
                .render_runtime()?;
            let rust_type = syn::parse_str(source.name.spelling()).map_err(|_| {
                Error::SourceSyntaxMismatch("source record name is not a Rust type")
            })?;
            let exports = wrapper::record::Record::new(expansion.record(source)?, expansion)
                .render_exports(rust_type)?;
            Ok(quote! {
                #runtime
                #exports
            })
        }

        fn enumeration<'lowered>(
            expansion: &Expansion<'lowered, Self>,
            source: &'lowered EnumDef,
        ) -> Result<TokenStream, Error> {
            let runtime =
                wrapper::enumeration::Enumeration::new(expansion.enumeration(source)?, expansion)
                    .render_runtime()?;
            let rust_type = syn::parse_str(source.name.spelling())
                .map_err(|_| Error::SourceSyntaxMismatch("source enum name is not a Rust type"))?;
            let exports =
                wrapper::enumeration::Enumeration::new(expansion.enumeration(source)?, expansion)
                    .render_exports(rust_type)?;
            Ok(quote! {
                #runtime
                #exports
            })
        }

        fn class<'lowered>(
            expansion: &Expansion<'lowered, Self>,
            source: &'lowered ClassDef,
        ) -> Result<TokenStream, Error> {
            wrapper::class::Class::new(expansion.class(source)?, expansion).render()
        }

        fn stream<'lowered>(
            expansion: &Expansion<'lowered, Self>,
            stream: &'lowered StreamDef,
            owner: &'lowered ClassDef,
        ) -> Result<TokenStream, Error> {
            let owner_rust_type = syn::parse_str(owner.name.spelling()).map_err(|_| {
                Error::SourceSyntaxMismatch("source stream owner name is not a Rust path")
            })?;
            wrapper::stream::Stream::new(
                expansion.stream(stream)?,
                expansion.class(owner)?,
                owner_rust_type,
            )
            .render()
        }

        fn constant<'lowered>(
            expansion: &Expansion<'lowered, Self>,
            source: &'lowered ConstantDef,
        ) -> Result<TokenStream, Error> {
            wrapper::constant::Constant::new(expansion.constant(source)?, expansion).render()
        }
    }

    fn expand_function<'lowered, S>(
        expansion: &Expansion<'lowered, S>,
        source: &'lowered FunctionDef,
        syntax: ItemFn,
    ) -> Result<TokenStream, Error>
    where
        S: ExpansionTarget,
    {
        let wrapper = S::function(expansion, source)?;

        Ok(quote! {
            #syntax
            #wrapper
        })
    }

    fn expand_native_callback<'lowered>(
        expansion: &Expansion<'lowered, Native>,
        source: &'lowered TraitDef,
    ) -> Result<TokenStream, Error> {
        let callback = wrapper::callback::Trait::new(expansion.callback_trait(source)?, expansion);
        callback.render()
    }

    fn expand_wasm_callback<'lowered>(
        expansion: &Expansion<'lowered, Wasm32>,
        source: &'lowered TraitDef,
    ) -> Result<TokenStream, Error> {
        let callback = wrapper::callback::Trait::new(expansion.callback_trait(source)?, expansion);
        callback.render()
    }

    fn expand_record<'lowered, S>(
        contract: &SourceContract,
        expansion: &Expansion<'lowered, S>,
        source: &'lowered RecordDef,
    ) -> Result<TokenStream, Error>
    where
        S: ExpansionTarget,
    {
        let record = S::record(expansion, source)?;
        let crossings = crossing::declared_impls::<S>(
            contract,
            &TypeExpr::record(source.id.clone(), Path::single(source.name.spelling())),
            &source.name,
        )?;
        Ok(quote! {
            #record
            #crossings
        })
    }

    fn expand_enumeration<'lowered, S>(
        contract: &SourceContract,
        expansion: &Expansion<'lowered, S>,
        source: &'lowered EnumDef,
    ) -> Result<TokenStream, Error>
    where
        S: ExpansionTarget,
    {
        let enumeration = S::enumeration(expansion, source)?;
        let crossings = crossing::declared_impls::<S>(
            contract,
            &TypeExpr::Enum {
                id: source.id.clone(),
                path: Path::single(source.name.spelling()),
            },
            &source.name,
        )?;
        Ok(quote! {
            #enumeration
            #crossings
        })
    }

    fn expand_class<'lowered, S>(
        contract: &SourceContract,
        expansion: &Expansion<'lowered, S>,
        source: &'lowered ClassDef,
    ) -> Result<TokenStream, Error>
    where
        S: ExpansionTarget,
    {
        let class = S::class(expansion, source)?;
        let crossings = crossing::declared_impls::<S>(
            contract,
            &TypeExpr::Class {
                id: source.id.clone(),
                path: Path::single(source.name.spelling()),
            },
            &source.name,
        )?;
        Ok(quote! {
            #class
            #crossings
        })
    }

    fn expand_stream<'lowered, S>(
        expansion: &Expansion<'lowered, S>,
        stream: &'lowered StreamDef,
        owner: &'lowered ClassDef,
    ) -> Result<TokenStream, Error>
    where
        S: ExpansionTarget,
    {
        S::stream(expansion, stream, owner)
    }

    fn expand_constant<'lowered, S>(
        expansion: &Expansion<'lowered, S>,
        source: &'lowered ConstantDef,
    ) -> Result<TokenStream, Error>
    where
        S: ExpansionTarget,
    {
        S::constant(expansion, source)
    }

    fn source_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::answer"),
            CanonicalName::single("answer"),
        );
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn source_name_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::http_request"),
            SourceName::new("HTTPRequest", CanonicalName::single("http_request")),
        );
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn source_parameter_name_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::syntax_payload"),
            CanonicalName::single("syntax_payload"),
        );
        function.parameters = vec![ParameterDef::value(
            SourceName::new("HTTPCode", CanonicalName::single("http_code")),
            TypeExpr::Primitive(Primitive::U32),
        )];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn source_visibility_contract(visibility: Visibility) -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::answer"),
            CanonicalName::single("answer"),
        );
        function.source = Source::new(visibility, None);
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn constant_contract(
        id: &str,
        name: &str,
        type_expr: TypeExpr,
        value: ConstExpr,
    ) -> SourceContract {
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.constants.push(ConstantDef::new(
            ConstantId::new(id),
            SourceName::new(name, CanonicalName::single(name)),
            type_expr,
            value,
        ));
        source
    }

    fn path(name: &str) -> Path {
        Path::single(name)
    }

    fn record(name: &str) -> TypeExpr {
        TypeExpr::record(RecordId::new(format!("demo::{name}")), path(name))
    }

    fn enumeration(name: &str) -> TypeExpr {
        TypeExpr::enumeration(EnumId::new(format!("demo::{name}")), path(name))
    }

    fn class(name: &str) -> TypeExpr {
        TypeExpr::class(ClassId::new(format!("demo::{name}")), path(name))
    }

    fn custom_timestamp() -> TypeExpr {
        TypeExpr::custom(CustomTypeId::new("demo::Timestamp"), path("Timestamp"))
    }

    fn browser_name() -> TypeExpr {
        TypeExpr::interned_string(
            path("InternedString"),
            "demo::BrowserName",
            path("BrowserName"),
            vec!["Chrome".to_owned(), "Safari".to_owned()],
        )
    }

    fn timestamp_custom_def() -> CustomTypeDef {
        CustomTypeDef::new(
            CustomTypeId::new("demo::Timestamp"),
            CanonicalName::single("Timestamp"),
            CustomRemoteType::single_path("Timestamp"),
            TypeExpr::Primitive(Primitive::I64),
            None,
            CustomTypeConverters::new(
                CustomTypeConverter::path(Path::single("timestamp_into_ffi")),
                CustomTypeConverter::path(Path::single("timestamp_try_from_ffi")),
            ),
        )
    }

    fn timestamp_registration() -> TokenStream {
        quote! {
            ::boltffi::custom_type!(
                Timestamp,
                remote = Timestamp,
                repr = i64,
                error = (),
                into_ffi = timestamp_into_ffi,
                try_from_ffi = timestamp_try_from_ffi,
            );
        }
    }

    fn crosses_as(written: &str) -> String {
        format!("< {written} as :: boltffi :: __private :: crossing :: Crosses < _ >>")
    }

    fn byte_slice() -> TypeExpr {
        TypeExpr::slice(TypeExpr::Primitive(Primitive::U8))
    }

    fn byte_vec() -> TypeExpr {
        TypeExpr::vec(TypeExpr::Primitive(Primitive::U8))
    }

    fn parameter(name: &str, expr: TypeExpr) -> ParameterDef {
        ParameterDef::value(CanonicalName::single(name), expr)
    }

    fn vector_parameter(name: &str, element: TypeExpr) -> ParameterDef {
        parameter(name, TypeExpr::vec(element))
    }

    fn result_return(ok: TypeExpr, error: TypeExpr) -> ReturnDef {
        ReturnDef::value(TypeExpr::result(ok, error))
    }

    fn fn_signature(parameters: Vec<TypeExpr>, returns: ReturnDef) -> FnSig {
        FnSig::new(parameters, returns)
    }

    fn fn_trait(parameters: Vec<TypeExpr>, returns: ReturnDef) -> FnTrait {
        FnTrait::new(FnTraitKind::Fn, fn_signature(parameters, returns))
    }

    fn impl_closure(parameters: Vec<TypeExpr>, returns: ReturnDef) -> TypeExpr {
        TypeExpr::impl_fn(fn_trait(parameters, returns))
    }

    fn boxed_closure(parameters: Vec<TypeExpr>, returns: ReturnDef) -> TypeExpr {
        TypeExpr::boxed(TypeExpr::dyn_fn(fn_trait(parameters, returns)))
    }

    fn function_pointer(parameters: Vec<TypeExpr>, returns: ReturnDef) -> TypeExpr {
        TypeExpr::fn_ptr(fn_signature(parameters, returns))
    }

    fn boxed_listener() -> TypeExpr {
        TypeExpr::boxed(TypeExpr::dyn_trait(
            TraitId::new("demo::Listener"),
            path("Listener"),
        ))
    }

    fn boxed_send_listener() -> TypeExpr {
        TypeExpr::boxed(TypeExpr::Dyn(TraitBounds::new(
            BaseTrait::Named {
                id: TraitId::new("demo::Listener"),
                path: path("Listener"),
            },
            vec![AdditionalBound::AutoTrait(Path::single("Send"))],
        )))
    }

    fn impl_listener() -> TypeExpr {
        TypeExpr::impl_trait(TraitId::new("demo::Listener"), path("Listener"))
    }

    fn arc_listener() -> TypeExpr {
        TypeExpr::arc(TypeExpr::dyn_trait(
            TraitId::new("demo::Listener"),
            path("Listener"),
        ))
    }

    fn nullable_boxed_listener() -> TypeExpr {
        TypeExpr::option(boxed_listener())
    }

    fn nullable_arc_listener() -> TypeExpr {
        TypeExpr::option(TypeExpr::arc(TypeExpr::dyn_trait(
            TraitId::new("demo::Listener"),
            path("Listener"),
        )))
    }

    fn void_source_contract() -> SourceContract {
        let function =
            FunctionDef::new(FunctionId::new("demo::ping"), CanonicalName::single("ping"));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn async_answer_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::answer"),
            CanonicalName::single("answer"),
        );
        function.execution = ExecutionKind::Async;
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn async_option_status_return_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::maybe_status"),
            CanonicalName::single("maybe_status"),
        );
        function.execution = ExecutionKind::Async;
        function.returns = ReturnDef::value(TypeExpr::option(TypeExpr::enumeration(
            EnumId::new("demo::Status"),
            Path::single("Status"),
        )));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.enums.push(status_enum());
        source.functions.push(function);
        source
    }

    fn async_ping_contract() -> SourceContract {
        let mut function =
            FunctionDef::new(FunctionId::new("demo::ping"), CanonicalName::single("ping"));
        function.execution = ExecutionKind::Async;

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn async_greet_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::greet"),
            CanonicalName::single("greet"),
        );
        function.execution = ExecutionKind::Async;
        function.returns = ReturnDef::value(TypeExpr::String);

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn async_string_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::name_len"),
            CanonicalName::single("name_len"),
        );
        function.execution = ExecutionKind::Async;
        function.parameters = vec![ParameterDef::value(
            CanonicalName::single("name"),
            TypeExpr::String,
        )];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn async_result_i32_string_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::try_count"),
            CanonicalName::single("try_count"),
        );
        function.execution = ExecutionKind::Async;
        function.returns = result_return(TypeExpr::Primitive(Primitive::I32), TypeExpr::String);

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn point_record() -> RecordDef {
        let mut record = RecordDef::new("demo::Point".into(), CanonicalName::single("Point"));
        record.repr = ReprAttr::new(vec![ReprItem::C]);
        record.fields = vec![FieldDef::new(
            CanonicalName::single("x"),
            TypeExpr::Primitive(Primitive::F64),
        )];
        record
    }

    fn direct_point_record() -> RecordDef {
        let mut record = point_record();
        record.repr = ReprAttr::new(vec![ReprItem::C]);
        record
    }

    fn record_method(
        name: &str,
        receiver: Receiver,
        parameters: Vec<ParameterDef>,
        returns: ReturnDef,
    ) -> MethodDef {
        let mut method = MethodDef::new(MethodId::new(name), CanonicalName::single(name), receiver);
        method.parameters = parameters;
        method.returns = returns;
        method
    }

    fn direct_point_record_with_method(method: MethodDef) -> RecordDef {
        let mut record = direct_point_record();
        record.methods.push(method);
        record
    }

    fn profile_record_with_method(method: MethodDef) -> RecordDef {
        let mut record = profile_record();
        record.methods.push(method);
        record
    }

    fn status_enum() -> EnumDef {
        let mut enumeration =
            EnumDef::new(EnumId::new("demo::Status"), CanonicalName::single("Status"));
        enumeration.variants = vec![
            VariantDef::unit(SourceName::new("Ready", CanonicalName::single("Ready"))),
            VariantDef::unit(SourceName::new("Failed", CanonicalName::single("Failed"))),
        ];
        enumeration
    }

    fn status_enum_with_method(method: MethodDef) -> EnumDef {
        let mut enumeration = status_enum();
        enumeration.methods.push(method);
        enumeration
    }

    fn event_enum() -> EnumDef {
        let mut enumeration =
            EnumDef::new(EnumId::new("demo::Event"), CanonicalName::single("Event"));
        enumeration.variants = vec![
            VariantDef::unit(SourceName::new("Empty", CanonicalName::single("Empty"))),
            VariantDef {
                name: SourceName::new("Count", CanonicalName::single("Count")),
                discriminant: None,
                payload: VariantPayload::Tuple(vec![TypeExpr::Primitive(Primitive::U32)]),
                doc: None,
                user_attrs: Vec::new(),
                source: Source::exported(),
                source_span: None,
            },
            VariantDef {
                name: SourceName::new("Named", CanonicalName::single("Named")),
                discriminant: None,
                payload: VariantPayload::Struct(vec![FieldDef::new(
                    CanonicalName::single("name"),
                    TypeExpr::String,
                )]),
                doc: None,
                user_attrs: Vec::new(),
                source: Source::exported(),
                source_span: None,
            },
        ];
        enumeration
    }

    fn event_enum_with_method(method: MethodDef) -> EnumDef {
        let mut enumeration = event_enum();
        enumeration.methods.push(method);
        enumeration
    }

    fn profile_record() -> RecordDef {
        let mut record = RecordDef::new("demo::Profile".into(), CanonicalName::single("Profile"));
        record.fields = vec![FieldDef::new(
            CanonicalName::single("name"),
            TypeExpr::String,
        )];
        record
    }

    fn custom_profile_record() -> RecordDef {
        let mut record = RecordDef::new("demo::Profile".into(), CanonicalName::single("Profile"));
        record.fields = vec![FieldDef::new(
            CanonicalName::single("when"),
            custom_timestamp(),
        )];
        record
    }

    fn engine_class() -> ClassDef {
        ClassDef::new("demo::Engine".into(), CanonicalName::single("Engine"))
    }

    fn engine_class_with_method(method: MethodDef) -> ClassDef {
        let mut class = engine_class();
        class.methods.push(method);
        class
    }

    fn stream(name: &str, item_type: TypeExpr) -> StreamDef {
        let mut stream = StreamDef::new(
            StreamId::new(format!("demo::Engine::{name}")),
            CanonicalName::single(name),
            item_type,
        );
        stream.owner = Some(ClassId::new("demo::Engine"));
        stream
    }

    fn engine_stream_contract(stream: StreamDef) -> SourceContract {
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.classes.push(engine_class());
        source.streams.push(stream);
        source
    }

    fn profile_stream_contract() -> SourceContract {
        let mut source = engine_stream_contract(stream("profiles", record("Profile")));
        source.records.push(profile_record());
        source
    }

    fn point_stream_contract() -> SourceContract {
        let mut source = engine_stream_contract(stream("points", record("Point")));
        source.records.push(point_record());
        source
    }

    fn status_stream_contract() -> SourceContract {
        let mut source = engine_stream_contract(stream("statuses", enumeration("Status")));
        source.enums.push(status_enum());
        source
    }

    fn timestamp_stream_contract() -> SourceContract {
        let mut source = engine_stream_contract(stream("timestamps", custom_timestamp()));
        source.customs.push(timestamp_custom_def());
        source
    }

    fn listener_trait() -> TraitDef {
        TraitDef::new(
            TraitId::new("demo::Listener"),
            CanonicalName::single("Listener"),
        )
    }

    fn listener_trait_with_method() -> TraitDef {
        let mut listener = listener_trait();
        let mut method = MethodDef::new(
            MethodId::new("on_value"),
            CanonicalName::single("on_value"),
            Receiver::Shared,
        );
        method.parameters = vec![parameter("value", TypeExpr::Primitive(Primitive::U32))];
        method.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));
        listener.methods.push(method);
        listener
    }

    fn listener_trait_contract() -> SourceContract {
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.traits.push(listener_trait_with_method());
        source
    }

    fn bytes_returning_listener_contract() -> SourceContract {
        let mut listener = listener_trait();
        let mut method = MethodDef::new(
            MethodId::new("payload"),
            CanonicalName::single("payload"),
            Receiver::Shared,
        );
        method.returns = ReturnDef::value(byte_vec());
        listener.methods.push(method);

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.traits.push(listener);
        source
    }

    fn direct_returning_listener_contract() -> SourceContract {
        let mut listener = listener_trait();
        let mut optional = MethodDef::new(
            MethodId::new("maybe_count"),
            CanonicalName::single("maybe_count"),
            Receiver::Shared,
        );
        optional.returns = ReturnDef::value(TypeExpr::option(TypeExpr::Primitive(Primitive::I32)));
        let mut vector = MethodDef::new(
            MethodId::new("numbers"),
            CanonicalName::single("numbers"),
            Receiver::Shared,
        );
        vector.returns = ReturnDef::value(TypeExpr::vec(TypeExpr::Primitive(Primitive::I32)));
        listener.methods.push(optional);
        listener.methods.push(vector);

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.traits.push(listener);
        source
    }

    fn borrowed_string_listener_contract() -> SourceContract {
        let mut listener = listener_trait();
        let mut method = MethodDef::new(
            MethodId::new("on_name"),
            CanonicalName::single("on_name"),
            Receiver::Shared,
        );
        let mut parameter = parameter("name", TypeExpr::Str);
        parameter.passing = ParameterPassing::Ref;
        method.parameters = vec![parameter];
        listener.methods.push(method);

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.traits.push(listener);
        source
    }

    fn borrowed_u32_listener_contract() -> SourceContract {
        let mut listener = listener_trait();
        let mut method = MethodDef::new(
            MethodId::new("on_value"),
            CanonicalName::single("on_value"),
            Receiver::Shared,
        );
        let mut parameter = parameter("value", TypeExpr::Primitive(Primitive::U32));
        parameter.passing = ParameterPassing::Ref;
        method.parameters = vec![parameter];
        method.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));
        listener.methods.push(method);

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.traits.push(listener);
        source
    }

    fn async_string_listener_contract() -> SourceContract {
        let mut listener = listener_trait();
        let mut method = MethodDef::new(
            MethodId::new("on_event"),
            CanonicalName::single("on_event"),
            Receiver::Shared,
        );
        method.execution = ExecutionKind::Async;
        method.parameters = vec![parameter("value", TypeExpr::Primitive(Primitive::I32))];
        method.returns = ReturnDef::value(TypeExpr::String);
        listener.methods.push(method);

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.traits.push(listener);
        source
    }

    fn async_direct_returning_listener_contract() -> SourceContract {
        let mut listener = listener_trait();
        let mut count = MethodDef::new(
            MethodId::new("count"),
            CanonicalName::single("count"),
            Receiver::Shared,
        );
        count.execution = ExecutionKind::Async;
        count.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));
        let mut optional = MethodDef::new(
            MethodId::new("maybe_count"),
            CanonicalName::single("maybe_count"),
            Receiver::Shared,
        );
        optional.execution = ExecutionKind::Async;
        optional.returns = ReturnDef::value(TypeExpr::option(TypeExpr::Primitive(Primitive::I32)));
        let mut vector = MethodDef::new(
            MethodId::new("numbers"),
            CanonicalName::single("numbers"),
            Receiver::Shared,
        );
        vector.execution = ExecutionKind::Async;
        vector.returns = ReturnDef::value(TypeExpr::vec(TypeExpr::Primitive(Primitive::I32)));
        listener.methods.push(count);
        listener.methods.push(optional);
        listener.methods.push(vector);

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.traits.push(listener);
        source
    }

    fn async_fallible_listener_contract() -> SourceContract {
        let mut listener = listener_trait();
        let mut count = MethodDef::new(
            MethodId::new("try_count"),
            CanonicalName::single("try_count"),
            Receiver::Shared,
        );
        count.execution = ExecutionKind::Async;
        count.returns = result_return(TypeExpr::Primitive(Primitive::U32), TypeExpr::String);
        let mut numbers = MethodDef::new(
            MethodId::new("try_numbers"),
            CanonicalName::single("try_numbers"),
            Receiver::Shared,
        );
        numbers.execution = ExecutionKind::Async;
        numbers.returns = result_return(byte_vec(), TypeExpr::String);
        listener.methods.push(count);
        listener.methods.push(numbers);

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.traits.push(listener);
        source
    }

    fn typed_fallible_listener_contract() -> SourceContract {
        let error = TypeExpr::enumeration(EnumId::new("demo::Status"), Path::single("Status"));
        let mut listener = listener_trait();
        let mut load = MethodDef::new(
            MethodId::new("load"),
            CanonicalName::single("load"),
            Receiver::Shared,
        );
        load.returns = result_return(TypeExpr::Primitive(Primitive::U32), error.clone());
        let mut load_async = MethodDef::new(
            MethodId::new("load_async"),
            CanonicalName::single("load_async"),
            Receiver::Shared,
        );
        load_async.execution = ExecutionKind::Async;
        load_async.returns = result_return(TypeExpr::Primitive(Primitive::U32), error);
        listener.methods.push(load);
        listener.methods.push(load_async);

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.enums.push(status_enum());
        source.traits.push(listener);
        source
    }

    fn unit_fallible_listener_contract() -> SourceContract {
        let mut listener = listener_trait();
        let mut run = MethodDef::new(
            MethodId::new("run"),
            CanonicalName::single("run"),
            Receiver::Shared,
        );
        run.returns = result_return(TypeExpr::Unit, TypeExpr::String);
        listener.methods.push(run);

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.traits.push(listener);
        source
    }

    fn async_callback_returning_listener_contract() -> SourceContract {
        let mut listener = listener_trait();
        let mut method = MethodDef::new(
            MethodId::new("listener"),
            CanonicalName::single("listener"),
            Receiver::Shared,
        );
        method.execution = ExecutionKind::Async;
        method.returns = ReturnDef::value(impl_listener());
        listener.methods.push(method);

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.traits.push(listener);
        source
    }

    fn closure_taking_listener_contract() -> SourceContract {
        let mut listener = listener_trait();
        let mut method = MethodDef::new(
            MethodId::new("on_render"),
            CanonicalName::single("on_render"),
            Receiver::Shared,
        );
        method.parameters = vec![parameter(
            "callback",
            impl_closure(
                vec![TypeExpr::Primitive(Primitive::U32)],
                ReturnDef::value(TypeExpr::Primitive(Primitive::U32)),
            ),
        )];
        listener.methods.push(method);

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.traits.push(listener);
        source
    }

    fn closure_returning_listener_contract() -> SourceContract {
        let mut listener = listener_trait();
        let mut method = MethodDef::new(
            MethodId::new("make_handler"),
            CanonicalName::single("make_handler"),
            Receiver::Shared,
        );
        method.returns = ReturnDef::value(impl_closure(
            vec![TypeExpr::Primitive(Primitive::U32)],
            ReturnDef::value(TypeExpr::Primitive(Primitive::U32)),
        ));
        listener.methods.push(method);

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.traits.push(listener);
        source
    }

    fn boxed_closure_returning_listener_contract() -> SourceContract {
        let mut listener = listener_trait();
        let mut method = MethodDef::new(
            MethodId::new("make_handler"),
            CanonicalName::single("make_handler"),
            Receiver::Shared,
        );
        method.returns = ReturnDef::value(boxed_closure(
            vec![TypeExpr::Primitive(Primitive::U32)],
            ReturnDef::value(TypeExpr::Primitive(Primitive::U32)),
        ));
        listener.methods.push(method);

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.traits.push(listener);
        source
    }

    fn string_closure_taking_listener_contract() -> SourceContract {
        let mut listener = listener_trait();
        let mut method = MethodDef::new(
            MethodId::new("on_render"),
            CanonicalName::single("on_render"),
            Receiver::Shared,
        );
        method.parameters = vec![parameter(
            "callback",
            impl_closure(vec![TypeExpr::String], ReturnDef::value(TypeExpr::String)),
        )];
        listener.methods.push(method);

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.traits.push(listener);
        source
    }

    fn fallible_callback_returning_listener_contract() -> SourceContract {
        let mut listener = listener_trait();
        let mut method = MethodDef::new(
            MethodId::new("listener"),
            CanonicalName::single("listener"),
            Receiver::Shared,
        );
        method.returns = result_return(boxed_listener(), TypeExpr::String);
        listener.methods.push(method);

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.traits.push(listener);
        source
    }

    fn custom_listener_contract() -> SourceContract {
        let mut listener = listener_trait();
        let mut method = MethodDef::new(
            MethodId::new("moved"),
            CanonicalName::single("moved"),
            Receiver::Shared,
        );
        method.parameters = vec![parameter("at", custom_timestamp())];
        method.returns = ReturnDef::value(custom_timestamp());
        listener.methods.push(method);

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.customs.push(timestamp_custom_def());
        source.traits.push(listener);
        source
    }

    fn closure_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::apply"),
            CanonicalName::single("apply"),
        );
        function.parameters = vec![ParameterDef::value(
            CanonicalName::single("callback"),
            impl_closure(
                vec![TypeExpr::Primitive(Primitive::U32)],
                ReturnDef::value(TypeExpr::Primitive(Primitive::U32)),
            ),
        )];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn string_closure_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::apply"),
            CanonicalName::single("apply"),
        );
        function.parameters = vec![ParameterDef::value(
            CanonicalName::single("callback"),
            impl_closure(vec![TypeExpr::String], ReturnDef::value(TypeExpr::String)),
        )];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn custom_closure_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::apply"),
            CanonicalName::single("apply"),
        );
        function.parameters = vec![ParameterDef::value(
            CanonicalName::single("callback"),
            impl_closure(Vec::<TypeExpr>::new(), ReturnDef::value(custom_timestamp())),
        )];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.customs.push(timestamp_custom_def());
        source.functions.push(function);
        source
    }

    fn fallible_closure_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::apply"),
            CanonicalName::single("apply"),
        );
        function.parameters = vec![ParameterDef::value(
            CanonicalName::single("callback"),
            impl_closure(
                Vec::<TypeExpr>::new(),
                result_return(TypeExpr::Unit, TypeExpr::String),
            ),
        )];

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn fallible_custom_sequence_closure_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::apply"),
            CanonicalName::single("apply"),
        );
        function.parameters = vec![ParameterDef::value(
            CanonicalName::single("callback"),
            impl_closure(
                Vec::<TypeExpr>::new(),
                result_return(TypeExpr::vec(custom_timestamp()), TypeExpr::String),
            ),
        )];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.customs.push(timestamp_custom_def());
        source.functions.push(function);
        source
    }

    fn fallible_custom_closure_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::apply"),
            CanonicalName::single("apply"),
        );
        function.parameters = vec![ParameterDef::value(
            CanonicalName::single("callback"),
            impl_closure(
                Vec::<TypeExpr>::new(),
                result_return(custom_timestamp(), TypeExpr::String),
            ),
        )];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.customs.push(timestamp_custom_def());
        source.functions.push(function);
        source
    }

    fn async_custom_return_contract() -> SourceContract {
        let mut source = custom_return_contract();
        source.functions[0].execution = ExecutionKind::Async;
        source
    }

    fn fallible_i32_closure_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::apply"),
            CanonicalName::single("apply"),
        );
        function.parameters = vec![ParameterDef::value(
            CanonicalName::single("callback"),
            impl_closure(
                Vec::<TypeExpr>::new(),
                result_return(TypeExpr::Primitive(Primitive::I32), TypeExpr::String),
            ),
        )];

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn fallible_string_closure_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::apply"),
            CanonicalName::single("apply"),
        );
        function.parameters = vec![ParameterDef::value(
            CanonicalName::single("callback"),
            impl_closure(
                Vec::<TypeExpr>::new(),
                result_return(TypeExpr::String, TypeExpr::String),
            ),
        )];

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn optional_scalar_closure_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::apply"),
            CanonicalName::single("apply"),
        );
        function.parameters = vec![ParameterDef::value(
            CanonicalName::single("callback"),
            impl_closure(
                Vec::<TypeExpr>::new(),
                ReturnDef::value(TypeExpr::option(TypeExpr::Primitive(Primitive::I32))),
            ),
        )];

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn direct_vector_closure_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::apply"),
            CanonicalName::single("apply"),
        );
        function.parameters = vec![ParameterDef::value(
            CanonicalName::single("callback"),
            impl_closure(
                Vec::<TypeExpr>::new(),
                ReturnDef::value(TypeExpr::Vec(Box::new(TypeExpr::Primitive(Primitive::U32)))),
            ),
        )];

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn direct_vector_argument_closure_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::apply"),
            CanonicalName::single("apply"),
        );
        function.parameters = vec![ParameterDef::value(
            CanonicalName::single("callback"),
            impl_closure(
                vec![TypeExpr::Vec(Box::new(TypeExpr::Primitive(Primitive::U32)))],
                ReturnDef::value(TypeExpr::Primitive(Primitive::U32)),
            ),
        )];

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn closure_return_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::make_callback"),
            CanonicalName::single("make_callback"),
        );
        function.returns = ReturnDef::value(impl_closure(
            vec![TypeExpr::Primitive(Primitive::U32)],
            ReturnDef::value(TypeExpr::Primitive(Primitive::U32)),
        ));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn async_boxed_closure_return_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::make_callback"),
            CanonicalName::single("make_callback"),
        );
        function.execution = ExecutionKind::Async;
        function.returns = ReturnDef::value(boxed_closure(
            vec![TypeExpr::Primitive(Primitive::U32)],
            ReturnDef::value(TypeExpr::Primitive(Primitive::U32)),
        ));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn closure_return_with_record_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::make_callback"),
            CanonicalName::single("make_callback"),
        );
        function.returns = ReturnDef::value(impl_closure(
            vec![record("Point")],
            ReturnDef::value(TypeExpr::Primitive(Primitive::U32)),
        ));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.records.push(point_record());
        source.functions.push(function);
        source
    }

    fn closure_return_with_closure_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::make_runner"),
            CanonicalName::single("make_runner"),
        );
        let callback = boxed_closure(
            vec![TypeExpr::Primitive(Primitive::U32)],
            ReturnDef::value(TypeExpr::Primitive(Primitive::U32)),
        );
        function.returns = ReturnDef::value(impl_closure(
            vec![callback],
            ReturnDef::value(TypeExpr::Primitive(Primitive::U32)),
        ));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn function_pointer_closure_return_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::make_callback"),
            CanonicalName::single("make_callback"),
        );
        function.returns = ReturnDef::value(function_pointer(
            vec![TypeExpr::Primitive(Primitive::U32)],
            ReturnDef::value(TypeExpr::Primitive(Primitive::U32)),
        ));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn string_closure_return_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::make_mapper"),
            CanonicalName::single("make_mapper"),
        );
        function.returns = ReturnDef::value(impl_closure(
            vec![TypeExpr::String],
            ReturnDef::value(TypeExpr::String),
        ));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn custom_argument_closure_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::apply"),
            CanonicalName::single("apply"),
        );
        function.parameters = vec![ParameterDef::value(
            CanonicalName::single("callback"),
            impl_closure(
                vec![custom_timestamp()],
                ReturnDef::value(TypeExpr::Primitive(Primitive::U32)),
            ),
        )];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.customs.push(timestamp_custom_def());
        source.functions.push(function);
        source
    }

    fn custom_argument_closure_return_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::make_reader"),
            CanonicalName::single("make_reader"),
        );
        function.returns = ReturnDef::value(impl_closure(
            vec![custom_timestamp()],
            ReturnDef::value(TypeExpr::Primitive(Primitive::U32)),
        ));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.customs.push(timestamp_custom_def());
        source.functions.push(function);
        source
    }

    fn custom_closure_return_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::make_clock"),
            CanonicalName::single("make_clock"),
        );
        function.returns = ReturnDef::value(impl_closure(
            Vec::<TypeExpr>::new(),
            ReturnDef::value(custom_timestamp()),
        ));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.customs.push(timestamp_custom_def());
        source.functions.push(function);
        source
    }

    fn fallible_i32_closure_return_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::make_callback"),
            CanonicalName::single("make_callback"),
        );
        function.returns = ReturnDef::value(impl_closure(
            Vec::<TypeExpr>::new(),
            result_return(TypeExpr::Primitive(Primitive::I32), TypeExpr::String),
        ));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn fallible_string_closure_return_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::make_mapper"),
            CanonicalName::single("make_mapper"),
        );
        function.returns = ReturnDef::value(impl_closure(
            Vec::<TypeExpr>::new(),
            result_return(TypeExpr::String, TypeExpr::String),
        ));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn result_closure_return_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::try_make_callback"),
            CanonicalName::single("try_make_callback"),
        );
        let closure = impl_closure(
            vec![TypeExpr::Primitive(Primitive::U32)],
            ReturnDef::value(TypeExpr::Primitive(Primitive::U32)),
        );
        function.returns = result_return(closure, TypeExpr::String);

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn direct_record_param_contract() -> SourceContract {
        let mut function =
            FunctionDef::new(FunctionId::new("demo::norm"), CanonicalName::single("norm"));
        function.parameters = vec![parameter("point", record("Point"))];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::F64));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.records.push(point_record());
        source.functions.push(function);
        source
    }

    fn mutable_direct_record_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::shift"),
            CanonicalName::single("shift"),
        );
        let mut parameter = parameter("point", record("Point"));
        parameter.passing = ParameterPassing::RefMut;
        function.parameters = vec![parameter];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::F64));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.records.push(point_record());
        source.functions.push(function);
        source
    }

    fn mutable_direct_primitive_param_contract() -> SourceContract {
        let mut function =
            FunctionDef::new(FunctionId::new("demo::bump"), CanonicalName::single("bump"));
        let mut parameter = parameter("count", TypeExpr::Primitive(Primitive::I32));
        parameter.passing = ParameterPassing::RefMut;
        function.parameters = vec![parameter];

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn direct_record_return_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::origin"),
            CanonicalName::single("origin"),
        );
        function.returns = ReturnDef::value(record("Point"));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.records.push(point_record());
        source.functions.push(function);
        source
    }

    fn string_return_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::greet"),
            CanonicalName::single("greet"),
        );
        function.returns = ReturnDef::value(TypeExpr::String);

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn bytes_return_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::payload"),
            CanonicalName::single("payload"),
        );
        function.returns = ReturnDef::value(byte_vec());

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn string_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::name_len"),
            CanonicalName::single("name_len"),
        );
        function.parameters = vec![ParameterDef::value(
            CanonicalName::single("name"),
            TypeExpr::String,
        )];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn borrowed_string_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::name_len"),
            CanonicalName::single("name_len"),
        );
        let mut parameter = parameter("name", TypeExpr::Str);
        parameter.passing = ParameterPassing::Ref;
        function.parameters = vec![parameter];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn mutable_string_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::rewrite"),
            CanonicalName::single("rewrite"),
        );
        let mut parameter = parameter("name", TypeExpr::Str);
        parameter.passing = ParameterPassing::RefMut;
        function.parameters = vec![parameter];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn bytes_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::bytes_len"),
            CanonicalName::single("bytes_len"),
        );
        function.parameters = vec![ParameterDef::value(
            CanonicalName::single("bytes"),
            byte_vec(),
        )];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn borrowed_bytes_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::bytes_sum"),
            CanonicalName::single("bytes_sum"),
        );
        let mut parameter = parameter("bytes", byte_slice());
        parameter.passing = ParameterPassing::Ref;
        function.parameters = vec![parameter];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn borrowed_byte_vec_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::vec_sum"),
            CanonicalName::single("vec_sum"),
        );
        let mut parameter = parameter("bytes", byte_vec());
        parameter.passing = ParameterPassing::Ref;
        function.parameters = vec![parameter];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn two_borrowed_bytes_params_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::both_sum"),
            CanonicalName::single("both_sum"),
        );
        let mut left = parameter("left", byte_slice());
        left.passing = ParameterPassing::Ref;
        let mut right = parameter("right", byte_slice());
        right.passing = ParameterPassing::Ref;
        function.parameters = vec![left, right];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn mutable_bytes_param_contract() -> SourceContract {
        let mut function =
            FunctionDef::new(FunctionId::new("demo::fill"), CanonicalName::single("fill"));
        let mut parameter = parameter("bytes", byte_slice());
        parameter.passing = ParameterPassing::RefMut;
        function.parameters = vec![parameter];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn mutable_byte_vec_param_contract() -> SourceContract {
        let mut function =
            FunctionDef::new(FunctionId::new("demo::grow"), CanonicalName::single("grow"));
        let mut parameter = parameter("bytes", byte_vec());
        parameter.passing = ParameterPassing::RefMut;
        function.parameters = vec![parameter];
        function.returns = ReturnDef::Void;

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn encoded_record_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::name_score"),
            CanonicalName::single("name_score"),
        );
        function.parameters = vec![parameter("profile", record("Profile"))];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.records.push(profile_record());
        source.functions.push(function);
        source
    }

    fn mutable_encoded_record_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::rename"),
            CanonicalName::single("rename"),
        );
        let mut parameter = parameter("profile", record("Profile"));
        parameter.passing = ParameterPassing::RefMut;
        function.parameters = vec![parameter];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.records.push(profile_record());
        source.functions.push(function);
        source
    }

    fn option_i32_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::set_count"),
            CanonicalName::single("set_count"),
        );
        function.parameters = vec![ParameterDef::value(
            CanonicalName::single("count"),
            TypeExpr::option(TypeExpr::Primitive(Primitive::I32)),
        )];

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn vec_u32_param_contract() -> SourceContract {
        let mut function =
            FunctionDef::new(FunctionId::new("demo::sum"), CanonicalName::single("sum"));
        function.parameters = vec![vector_parameter(
            "values",
            TypeExpr::Primitive(Primitive::U32),
        )];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn vec_point_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::count_points"),
            CanonicalName::single("count_points"),
        );
        function.parameters = vec![vector_parameter("points", record("Point"))];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.records.push(point_record());
        source.functions.push(function);
        source
    }

    fn result_i32_string_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::try_count"),
            CanonicalName::single("try_count"),
        );
        function.returns = result_return(TypeExpr::Primitive(Primitive::I32), TypeExpr::String);

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn result_unit_string_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::try_ping"),
            CanonicalName::single("try_ping"),
        );
        function.returns = result_return(TypeExpr::Unit, TypeExpr::String);

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn result_string_string_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::try_greet"),
            CanonicalName::single("try_greet"),
        );
        function.returns = result_return(TypeExpr::String, TypeExpr::String);

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn class_param_nullable_return_contract() -> SourceContract {
        let mut function =
            FunctionDef::new(FunctionId::new("demo::open"), CanonicalName::single("open"));
        function.parameters = vec![parameter("engine", class("Engine"))];
        function.returns = ReturnDef::value(TypeExpr::option(class("Engine")));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.classes.push(engine_class());
        source.functions.push(function);
        source
    }

    fn boxed_callback_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::listen"),
            CanonicalName::single("listen"),
        );
        function.parameters = vec![parameter("listener", boxed_listener())];

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.traits.push(listener_trait());
        source.functions.push(function);
        source
    }

    fn boxed_send_callback_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::listen"),
            CanonicalName::single("listen"),
        );
        function.parameters = vec![parameter("listener", boxed_send_listener())];

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.traits.push(listener_trait());
        source.functions.push(function);
        source
    }

    fn impl_callback_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::listen"),
            CanonicalName::single("listen"),
        );
        function.parameters = vec![parameter("listener", impl_listener())];

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.traits.push(listener_trait_with_method());
        source.functions.push(function);
        source
    }

    fn async_impl_callback_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::listen"),
            CanonicalName::single("listen"),
        );
        function.execution = ExecutionKind::Async;
        function.parameters = vec![parameter("listener", impl_listener())];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.traits.push(listener_trait_with_method());
        source.functions.push(function);
        source
    }

    fn nullable_arc_callback_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::maybe"),
            CanonicalName::single("maybe"),
        );
        function.parameters = vec![parameter("listener", nullable_arc_listener())];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.traits.push(listener_trait());
        source.functions.push(function);
        source
    }

    fn boxed_callback_return_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::make_listener"),
            CanonicalName::single("make_listener"),
        );
        function.returns = ReturnDef::value(boxed_listener());

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.traits.push(listener_trait());
        source.functions.push(function);
        source
    }

    fn nullable_arc_callback_return_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::maybe_listener"),
            CanonicalName::single("maybe_listener"),
        );
        function.returns = ReturnDef::value(nullable_arc_listener());

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.traits.push(listener_trait());
        source.functions.push(function);
        source
    }

    fn arc_callback_return_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::shared_listener"),
            CanonicalName::single("shared_listener"),
        );
        function.returns = ReturnDef::value(arc_listener());

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.traits.push(listener_trait());
        source.functions.push(function);
        source
    }

    fn nullable_boxed_callback_return_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::maybe_boxed_listener"),
            CanonicalName::single("maybe_boxed_listener"),
        );
        function.returns = ReturnDef::value(nullable_boxed_listener());

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.traits.push(listener_trait());
        source.functions.push(function);
        source
    }

    fn result_boxed_callback_return_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::try_make_listener"),
            CanonicalName::single("try_make_listener"),
        );
        function.returns = result_return(boxed_listener(), TypeExpr::String);

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.traits.push(listener_trait());
        source.functions.push(function);
        source
    }

    fn borrowed_class_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::engine_id"),
            CanonicalName::single("engine_id"),
        );
        let mut parameter = parameter("engine", class("Engine"));
        parameter.passing = ParameterPassing::Ref;
        function.parameters = vec![parameter];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.classes.push(engine_class());
        source.functions.push(function);
        source
    }

    fn async_borrowed_class_param_contract(passing: ParameterPassing) -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::engine_id"),
            CanonicalName::single("engine_id"),
        );
        function.execution = ExecutionKind::Async;
        let mut parameter = parameter("engine", class("Engine"));
        parameter.passing = passing;
        function.parameters = vec![parameter];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.classes.push(engine_class());
        source.functions.push(function);
        source
    }

    fn async_borrowed_optional_class_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::engine_id"),
            CanonicalName::single("engine_id"),
        );
        function.execution = ExecutionKind::Async;
        let mut parameter = parameter("engine", TypeExpr::option(class("Engine")));
        parameter.passing = ParameterPassing::Ref;
        function.parameters = vec![parameter];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.classes.push(engine_class());
        source.functions.push(function);
        source
    }

    fn result_class_string_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::try_open"),
            CanonicalName::single("try_open"),
        );
        function.returns = result_return(class("Engine"), TypeExpr::String);

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.classes.push(engine_class());
        source.functions.push(function);
        source
    }

    fn option_i32_return_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::maybe_count"),
            CanonicalName::single("maybe_count"),
        );
        function.returns = ReturnDef::value(TypeExpr::option(TypeExpr::Primitive(Primitive::I32)));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn option_f64_return_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::maybe_ratio"),
            CanonicalName::single("maybe_ratio"),
        );
        function.returns = ReturnDef::value(TypeExpr::option(TypeExpr::Primitive(Primitive::F64)));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn vec_i32_return_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::numbers"),
            CanonicalName::single("numbers"),
        );
        function.returns = ReturnDef::value(TypeExpr::vec(TypeExpr::Primitive(Primitive::I32)));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn custom_param_contract() -> SourceContract {
        let mut function =
            FunctionDef::new(FunctionId::new("demo::year"), CanonicalName::single("year"));
        function.parameters = vec![parameter("when", custom_timestamp())];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.customs.push(timestamp_custom_def());
        source.functions.push(function);
        source
    }

    fn custom_tuple_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::tuple_year"),
            CanonicalName::single("tuple_year"),
        );
        function.parameters = vec![parameter(
            "value",
            TypeExpr::tuple(vec![
                custom_timestamp(),
                TypeExpr::Primitive(Primitive::U32),
            ]),
        )];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.customs.push(timestamp_custom_def());
        source.functions.push(function);
        source
    }

    fn custom_map_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::map_years"),
            CanonicalName::single("map_years"),
        );
        function.parameters = vec![parameter(
            "values",
            TypeExpr::hash_map(TypeExpr::String, custom_timestamp()),
        )];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.customs.push(timestamp_custom_def());
        source.functions.push(function);
        source
    }

    fn custom_map_key_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::map_years"),
            CanonicalName::single("map_years"),
        );
        function.parameters = vec![parameter(
            "values",
            TypeExpr::hash_map(custom_timestamp(), TypeExpr::Primitive(Primitive::U32)),
        )];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.customs.push(timestamp_custom_def());
        source.functions.push(function);
        source
    }

    fn custom_map_key_return_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::map_years"),
            CanonicalName::single("map_years"),
        );
        function.returns = ReturnDef::value(TypeExpr::hash_map(
            custom_timestamp(),
            TypeExpr::Primitive(Primitive::U32),
        ));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.customs.push(timestamp_custom_def());
        source.functions.push(function);
        source
    }

    fn floating_point_map_key_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::sum_values"),
            CanonicalName::single("sum_values"),
        );
        function.parameters = vec![parameter(
            "values",
            TypeExpr::hash_map(
                TypeExpr::Primitive(Primitive::F32),
                TypeExpr::Primitive(Primitive::U32),
            ),
        )];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn oversized_tuple_param_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::sum_tuple"),
            CanonicalName::single("sum_tuple"),
        );
        function.parameters = vec![parameter(
            "values",
            TypeExpr::tuple(std::iter::repeat_n(TypeExpr::Primitive(Primitive::U32), 13).collect()),
        )];
        function.returns = ReturnDef::value(TypeExpr::Primitive(Primitive::U32));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        source
    }

    fn custom_return_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::stamp"),
            CanonicalName::single("stamp"),
        );
        function.returns = ReturnDef::value(custom_timestamp());

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.customs.push(timestamp_custom_def());
        source.functions.push(function);
        source
    }

    fn custom_result_error_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::try_stamp"),
            CanonicalName::single("try_stamp"),
        );
        function.returns = result_return(TypeExpr::Primitive(Primitive::U32), custom_timestamp());

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.customs.push(timestamp_custom_def());
        source.functions.push(function);
        source
    }

    fn nested_custom_return_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::timeline"),
            CanonicalName::single("timeline"),
        );
        function.returns = ReturnDef::value(TypeExpr::vec(TypeExpr::option(custom_timestamp())));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.customs.push(timestamp_custom_def());
        source.functions.push(function);
        source
    }

    fn interned_string_and_custom_contract() -> SourceContract {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::transform"),
            CanonicalName::single("transform"),
        );
        function.parameters = vec![
            parameter("browser", browser_name()),
            parameter("nested", TypeExpr::option(TypeExpr::vec(browser_name()))),
            parameter(
                "outcome",
                TypeExpr::result(browser_name(), custom_timestamp()),
            ),
            parameter(
                "values",
                TypeExpr::hash_map(browser_name(), custom_timestamp()),
            ),
        ];
        function.returns = ReturnDef::value(TypeExpr::result(
            TypeExpr::tuple(vec![
                browser_name(),
                TypeExpr::option(TypeExpr::vec(browser_name())),
                TypeExpr::hash_map(browser_name(), custom_timestamp()),
            ]),
            custom_timestamp(),
        ));

        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.customs.push(timestamp_custom_def());
        source.functions.push(function);
        source
    }

    #[test]
    fn native_inline_constant_expansion_emits_no_wrapper() {
        let source = constant_contract(
            "demo::ANSWER",
            "ANSWER",
            TypeExpr::Primitive(Primitive::U32),
            ConstExpr::Literal(Literal::Integer(IntegerLiteral::new(42, "42"))),
        );
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens = expand_constant(&expansion, &source.constants[0]).expect("expanded constant");

        assert!(tokens.is_empty());
    }

    #[test]
    fn native_bytes_constant_expansion_emits_accessor() {
        let source = constant_contract(
            "demo::MAGIC",
            "MAGIC",
            byte_slice(),
            ConstExpr::Literal(Literal::Bytes(b"ffi".to_vec())),
        );
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens = expand_constant(&expansion, &source.constants[0]).expect("expanded constant");
        let generated = quote! {
            pub const MAGIC: &[u8] = b"ffi";

            #tokens
        };

        syn::parse2::<syn::File>(generated.clone()).expect("bytes constant expansion parses");
        assert_generated_crate_checks("native_bytes_constant", generated);
        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_const_4demo5MAGIC"));
        assert!(rendered.contains("let __boltffi_result = MAGIC ;"));
        assert!(rendered.contains("FfiBuf :: wire_encode (& __boltffi_result)"));
    }

    #[test]
    fn wasm_bytes_constant_expansion_returns_the_buffer_by_value() {
        let source = constant_contract(
            "demo::MAGIC",
            "MAGIC",
            byte_slice(),
            ConstExpr::Literal(Literal::Bytes(b"ffi".to_vec())),
        );
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens = expand_constant(&expansion, &source.constants[0]).expect("expanded constant");
        let generated = quote! {
            pub const MAGIC: &[u8] = b"ffi";

            #tokens
        };

        syn::parse2::<syn::File>(generated.clone()).expect("wasm bytes constant expansion parses");
        assert_generated_crate_checks_target(
            "wasm_bytes_constant",
            "wasm32-unknown-unknown",
            generated,
        );
        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_const_4demo5MAGIC"));
        assert!(rendered.contains(") -> :: boltffi :: __private :: FfiBuf"));
        assert!(rendered.contains("let __boltffi_result = MAGIC ;"));
        assert!(!rendered.contains("into_packed"));
    }

    #[test]
    fn native_custom_slice_constant_encodes_through_the_custom_codec() {
        let mut source = constant_contract(
            "demo::TIMES",
            "TIMES",
            TypeExpr::slice(custom_timestamp()),
            ConstExpr::Raw("& []".to_owned()),
        );
        source.customs.push(timestamp_custom_def());
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens = expand_constant(&expansion, &source.constants[0]).expect("expanded constant");
        let rendered = tokens.to_string();

        assert!(rendered.contains("let __boltffi_result = TIMES ;"));
        assert!(!rendered.contains("timestamp_into_ffi"));
        let registration = timestamp_registration();
        assert_generated_crate_checks(
            "native_custom_slice_constant",
            quote! {
                pub struct Timestamp(i64);

                pub fn timestamp_into_ffi(value: &Timestamp) -> i64 {
                    value.0
                }

                pub fn timestamp_try_from_ffi(value: i64) -> Result<Timestamp, ()> {
                    Ok(Timestamp(value))
                }

                pub const TIMES: &[Timestamp] = &[];

                #registration
                #tokens
            },
        );
    }

    #[test]
    fn function_expansion_uses_exact_source_declaration() {
        let source = source_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax: ItemFn = syn::parse_quote! {
            pub fn answer() -> u32 {
                42
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn answer() -> u32 {
                    42
                }
                #[unsafe(no_mangle)]
                pub extern "C" fn boltffi_function_4demo6answer()
                -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let __boltffi_result = self::answer();
                    <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(
                        __boltffi_result
                    )
                }
            }
            .to_string()
        );
    }

    #[test]
    fn function_expansion_invokes_source_name_spelling() {
        let source = source_name_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn syntax_payload() -> u32 {
                42
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn syntax_payload() -> u32 {
                    42
                }
                #[unsafe(no_mangle)]
                pub extern "C" fn boltffi_function_4demo12http_request()
                -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let __boltffi_result = self::HTTPRequest();
                    <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(
                        __boltffi_result
                    )
                }
            }
            .to_string()
        );
    }

    #[test]
    fn function_expansion_uses_source_parameter_name_spelling() {
        let source = source_parameter_name_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn syntax_payload(value: u32) -> u32 {
                value
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn syntax_payload(value: u32) -> u32 {
                    value
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_function_4demo14syntax_payload(
                    HTTPCode: ::boltffi::__private::crossing::IntoRustParam<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }>
                ) -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let HTTPCode = unsafe {
                        <u32 as ::boltffi::__private::crossing::Crosses<_>>::receive_param(
                            HTTPCode
                        )
                    };
                    let HTTPCode = match HTTPCode {
                        Ok(value) => value,
                        Err(rejected) => {
                            rejected.record(stringify!(HTTPCode));
                            return < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: rejected_return () ;
                        }
                    };
                    let __boltffi_result = self::syntax_payload(HTTPCode);
                    <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(
                        __boltffi_result
                    )
                }
            }
            .to_string()
        );
    }

    #[test]
    fn function_expansion_uses_private_source_visibility() {
        let source = source_visibility_contract(Visibility::Private);
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax: ItemFn = syn::parse_quote! {
            pub fn answer() -> u32 {
                42
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn answer() -> u32 {
                    42
                }
                #[unsafe(no_mangle)]
                extern "C" fn boltffi_function_4demo6answer()
                -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let __boltffi_result = self::answer();
                    <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(
                        __boltffi_result
                    )
                }
            }
            .to_string()
        );
    }

    #[test]
    fn native_custom_param_crosses_as_its_representation() {
        let source = custom_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn year(when: Timestamp) -> u32 {
                when.year()
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn year(when: Timestamp) -> u32 {
                    when.year()
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_function_4demo4year(
                    when: ::boltffi::__private::crossing::IntoRustParam<Timestamp, { <Timestamp as ::boltffi::__private::crossing::Crosses<_>>::KIND }>
                ) -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let when = unsafe {
                        <Timestamp as ::boltffi::__private::crossing::Crosses<_>>::receive_param(when)
                    };
                    let when = match when {
                        Ok(value) => value,
                        Err(rejected) => {
                            rejected.record(stringify!(when));
                            return <u32 as ::boltffi::__private::crossing::Crosses<_>>::rejected_return();
                        }
                    };
                    let __boltffi_result = self::year(when);
                    <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(__boltffi_result)
                }
            }
            .to_string()
        );
        let registration = timestamp_registration();
        assert_generated_crate_checks(
            "native_custom_param",
            quote! {
                pub struct Timestamp(i64);

                pub fn timestamp_into_ffi(value: &Timestamp) -> i64 {
                    value.0
                }

                pub fn timestamp_try_from_ffi(value: i64) -> Result<Timestamp, ()> {
                    Ok(Timestamp(value))
                }

                impl Timestamp {
                    fn year(&self) -> u32 {
                        self.0 as u32
                    }
                }

                const _: () = assert!(
                    <Timestamp as ::boltffi::__private::crossing::Crosses<_>>::KIND
                        == <i64 as ::boltffi::__private::crossing::Crosses<_>>::KIND
                );

                #registration
                #tokens
            },
        );
    }

    #[test]
    fn native_custom_tuple_param_decodes_through_the_custom_codec() {
        let source = custom_tuple_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn tuple_year(value: (Timestamp, u32)) -> u32 {
                value.0.year() + value.1
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let rendered = tokens.to_string();

        assert!(rendered.contains(&format!(
            "{} :: receive_param",
            crosses_as("(Timestamp , u32)")
        )));
        assert!(!rendered.contains("timestamp_try_from_ffi"));
        let registration = timestamp_registration();
        assert_generated_crate_checks(
            "native_custom_tuple_param",
            quote! {
                pub struct Timestamp(i64);

                pub fn timestamp_into_ffi(value: &Timestamp) -> i64 {
                    value.0
                }

                pub fn timestamp_try_from_ffi(value: i64) -> Result<Timestamp, ()> {
                    Ok(Timestamp(value))
                }

                impl Timestamp {
                    fn year(&self) -> u32 {
                        self.0 as u32
                    }
                }

                #registration
                #tokens
            },
        );
    }

    #[test]
    fn native_custom_map_param_decodes_through_the_custom_codec() {
        let source = custom_map_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn map_years(values: HashMap<String, Timestamp>) -> u32 {
                values.into_values().map(|value| value.year()).sum()
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let rendered = tokens.to_string();

        assert!(rendered.contains(&format!(
            "{} :: receive_param",
            crosses_as(":: std :: collections :: HashMap < String , Timestamp >")
        )));
        assert!(!rendered.contains("timestamp_try_from_ffi"));
        assert!(!rendered.contains("HashMap < String , i64 >"));
        let registration = timestamp_registration();
        assert_generated_crate_checks(
            "native_custom_map_param",
            quote! {
                pub struct Timestamp(i64);

                pub fn timestamp_into_ffi(value: &Timestamp) -> i64 {
                    value.0
                }

                pub fn timestamp_try_from_ffi(value: i64) -> Result<Timestamp, ()> {
                    Ok(Timestamp(value))
                }

                impl Timestamp {
                    fn year(&self) -> u32 {
                        self.0 as u32
                    }
                }

                #registration
                use std::collections::HashMap; #tokens
            },
        );
    }

    #[test]
    fn native_custom_map_key_param_expansion_rejects_identity_losing_conversion() {
        let source = custom_map_key_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn map_years(values: HashMap<Timestamp, u32>) -> u32 {
                values.into_values().sum()
            }
        };

        let error = expand_function(&expansion, &source.functions[0], syntax)
            .expect_err("custom map keys must reject");

        assert!(matches!(
            &error,
            Error::Located(cause, location)
                if matches!(**cause, Error::UnsupportedExpansion("custom encoded map key"))
                    && location.position() == Some(boltffi_binding::SourcePosition::Parameter(0))
        ));
    }

    #[test]
    fn native_custom_map_key_return_expansion_rejects_identity_losing_conversion() {
        let source = custom_map_key_return_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn map_years() -> HashMap<Timestamp, u32> {
                HashMap::new()
            }
        };

        let error = expand_function(&expansion, &source.functions[0], syntax)
            .expect_err("custom map keys must reject");

        assert!(matches!(
            &error,
            Error::Located(cause, location)
                if matches!(**cause, Error::UnsupportedExpansion("custom encoded map key"))
                    && location.position() == Some(boltffi_binding::SourcePosition::Return)
        ));
    }

    #[test]
    fn native_floating_point_map_key_param_expansion_rejects_generated_trait_failure() {
        let source = floating_point_map_key_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn sum_values(values: HashMap<f32, u32>) -> u32 {
                values.into_values().sum()
            }
        };

        let error = expand_function(&expansion, &source.functions[0], syntax)
            .expect_err("floating-point map keys must reject");

        assert!(matches!(
            &error,
            Error::Located(cause, location)
                if matches!(**cause, Error::Unsupported(message) if message.contains("`f32` or `f64`"))
                    && location.position() == Some(boltffi_binding::SourcePosition::Parameter(0))
        ));
    }

    #[test]
    fn native_oversized_tuple_param_expansion_rejects_missing_runtime_wire_impl() {
        let source = oversized_tuple_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn sum_tuple(values: (u32, u32, u32, u32, u32, u32, u32, u32, u32, u32, u32, u32, u32)) -> u32 {
                values.0
            }
        };

        let error = expand_function(&expansion, &source.functions[0], syntax)
            .expect_err("oversized tuple must reject");

        assert!(matches!(
            &error,
            Error::Located(cause, location)
                if matches!(**cause, Error::UnsupportedExpansion("encoded tuple arity"))
                    && location.position() == Some(boltffi_binding::SourcePosition::Parameter(0))
        ));
    }

    #[test]
    fn native_mutable_byte_vec_param_expansion_reads_and_replaces_one_writeback() {
        let source = mutable_byte_vec_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn grow(bytes: &mut Vec<u8>) {}
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn grow(bytes: &mut Vec<u8>) {
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_function_4demo4grow(bytes: ::boltffi::__private::crossing::IntoRustMutParam<Vec<u8>, { <Vec<u8> as ::boltffi::__private::crossing::CrossesByMut<_>>::KIND }>) -> ::boltffi::__private::FfiStatus {
                    let __boltffi_bytes_storage = unsafe {
                        <Vec<u8> as ::boltffi::__private::crossing::CrossesByMut<_>>::hold(bytes)
                    };
                    let mut __boltffi_bytes_storage = match __boltffi_bytes_storage {
                        Ok(value) => value, Err(rejected) => {
                            rejected.record(stringify!(bytes));
                            return ::boltffi::__private::FfiStatus::INVALID_ARG;
                        }
                    };
                    self::grow(<Vec<u8> as ::boltffi::__private::crossing::CrossesByMut<_>>::borrow_mut(&mut __boltffi_bytes_storage));
                    unsafe {
                        <Vec<u8> as ::boltffi::__private::crossing::CrossesByMut<_>>::write_back(__boltffi_bytes_storage, bytes)
                    };
                    ::boltffi::__private::FfiStatus::OK
                }
            }
            .to_string()
        );
    }

    #[test]
    fn native_direct_record_expansion_declares_its_memory_to_rustc() {
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.records.push(direct_point_record());
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_record(&source, &expansion, &source.records[0]).expect("expanded record");

        syn::parse2::<syn::File>(quote! {
            #[repr(C)]
            #[derive(Clone, Copy)]
            pub struct Point {
                pub x: f64,
            }
            #tokens
        })
        .expect("direct record expansion parses");
        let rendered = tokens.to_string();
        assert!(rendered.contains(
            "impl :: boltffi :: __private :: crossing :: Crosses < Point > for Point { type As = < :: boltffi :: __private :: crossing :: Decided < { < Point as :: boltffi :: __private :: crossing :: DeclaredRecord > :: CROSSES_AS_MEMORY } > as :: boltffi :: __private :: crossing :: Choose < :: boltffi :: __private :: crossing :: DirectRecord < Point > , :: boltffi :: __private :: crossing :: Encoded < Point , () > >> :: Way ; }"
        ));
        assert!(rendered.contains(
            "unsafe impl :: boltffi :: __private :: crossing :: DeclaredRecord for Point"
        ));
        assert!(rendered.contains(
            "const REPR : & 'static [:: boltffi :: __private :: crossing :: Repr] = & [:: boltffi :: __private :: crossing :: Repr :: C] ;"
        ));
        assert!(rendered.contains(
            "& [< f64 as :: boltffi :: __private :: capture :: TypeDesc < _ >> :: FIELD]"
        ));
        assert!(!rendered.contains(":: wire :: Blittable for Point"));
        assert!(rendered.contains(
            "return < Point as :: boltffi :: __private :: crossing :: DeclaredRecord > :: encode_memory (self , buffer) ;"
        ));
        assert!(rendered.contains(
            "return < Point as :: boltffi :: __private :: crossing :: DeclaredRecord > :: decode_memory (buffer)"
        ));
        assert!(rendered.contains(
            "impl :: boltffi :: __private :: crossing :: CrossesInSequence < Point > for Point { type As = < :: boltffi :: __private :: crossing :: Decided < { < Point as :: boltffi :: __private :: crossing :: DeclaredRecord > :: CROSSES_AS_MEMORY } > as :: boltffi :: __private :: crossing :: Choose < :: boltffi :: __private :: crossing :: DirectVec < Point > , :: boltffi :: __private :: crossing :: Encoded < :: std :: vec :: Vec < Point > , () > >> :: Way ; }"
        ));
        assert!(rendered.contains(
            "const _ : () = if let :: core :: option :: Option :: Some (memory) = < Point as :: boltffi :: __private :: crossing :: DeclaredRecord > :: MEMORY {"
        ));
        assert!(
            rendered
                .contains(":: core :: mem :: size_of :: < Point > () as u64 == memory . size ()")
        );
        assert!(rendered.contains(
            "memory . offset (0usize) , :: core :: option :: Option :: Some (offset) if offset == :: core :: mem :: offset_of ! (Point , x) as u64"
        ));
    }

    #[test]
    fn native_encoded_record_expansion_emits_wire_traits() {
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.records.push(profile_record());
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_record(&source, &expansion, &source.records[0]).expect("expanded record");

        syn::parse2::<syn::File>(quote! {
            pub struct Profile {
                pub name: String,
            }
            #tokens
        })
        .expect("encoded record expansion parses");
        let rendered = tokens.to_string();
        assert!(rendered.contains(
            "impl :: boltffi :: __private :: crossing :: Crosses < Profile > for Profile { type As = < :: boltffi :: __private :: crossing :: Decided < { < Profile as :: boltffi :: __private :: crossing :: DeclaredRecord > :: CROSSES_AS_MEMORY } > as :: boltffi :: __private :: crossing :: Choose < :: boltffi :: __private :: crossing :: DirectRecord < Profile > , :: boltffi :: __private :: crossing :: Encoded < Profile , () > >> :: Way ; }"
        ));
        assert!(
            rendered.contains("impl :: boltffi :: __private :: wire :: WireEncode for Profile")
        );
        assert!(
            rendered.contains("impl :: boltffi :: __private :: wire :: WireDecode for Profile")
        );
        assert!(rendered.contains(
            ":: boltffi :: __private :: wire :: WireEncode :: < _ > :: wire_size (& self . name)"
        ));
        assert!(rendered.contains(
            "let (name , __boltffi_name_used) = < String as :: boltffi :: __private :: wire :: WireDecode < _ >> :: decode_from"
        ));
    }

    #[test]
    fn native_encoded_record_encodes_custom_fields_through_their_codec() {
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.customs.push(timestamp_custom_def());
        source.records.push(custom_profile_record());
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_record(&source, &expansion, &source.records[0]).expect("expanded record");

        let rendered = tokens.to_string();
        assert!(rendered.contains(
            ":: boltffi :: __private :: wire :: WireEncode :: < _ > :: wire_size (& self . when)"
        ));
        assert!(rendered.contains(
            "let (when , __boltffi_when_used) = < Timestamp as :: boltffi :: __private :: wire :: WireDecode < _ >> :: decode_from"
        ));
        assert!(!rendered.contains("timestamp_into_ffi"));
        assert!(!rendered.contains("timestamp_try_from_ffi"));
        let registration = timestamp_registration();
        assert_generated_crate_checks(
            "native_custom_record_field",
            quote! {
                pub struct Timestamp(i64);

                pub fn timestamp_into_ffi(value: &Timestamp) -> i64 {
                    value.0
                }

                pub fn timestamp_try_from_ffi(value: i64) -> Result<Timestamp, ()> {
                    Ok(Timestamp(value))
                }

                pub struct Profile {
                    pub when: Timestamp,
                }

                #registration
                #tokens
            },
        );
    }

    #[test]
    fn native_direct_record_expansion_emits_initializer_wrapper() {
        let initializer = record_method(
            "new",
            Receiver::None,
            vec![parameter("x", TypeExpr::Primitive(Primitive::F64))],
            ReturnDef::value(TypeExpr::SelfType),
        );
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source
            .records
            .push(direct_point_record_with_method(initializer));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_record(&source, &expansion, &source.records[0]).expect("expanded record");

        syn::parse2::<syn::File>(quote! {
            #[repr(C)]
            #[derive(Clone, Copy)]
            pub struct Point {
                pub x: f64,
            }

            impl Point {
                pub fn new(x: f64) -> Self {
                    Self { x }
                }
            }

            #tokens
        })
        .expect("direct record initializer expansion parses");
        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_init_data_4demo5Point3new"));
        assert!(rendered.contains("Point :: new (x)"));
    }

    #[test]
    fn native_direct_record_expansion_emits_static_method_wrapper() {
        let method = record_method(
            "origin_x",
            Receiver::None,
            Vec::new(),
            ReturnDef::value(TypeExpr::Primitive(Primitive::F64)),
        );
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.records.push(direct_point_record_with_method(method));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_record(&source, &expansion, &source.records[0]).expect("expanded record");

        syn::parse2::<syn::File>(quote! {
            #[repr(C)]
            #[derive(Clone, Copy)]
            pub struct Point {
                pub x: f64,
            }

            impl Point {
                pub fn origin_x() -> f64 {
                    0.0
                }
            }

            #tokens
        })
        .expect("direct record static method expansion parses");
        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_method_data_4demo5Point8origin_x"));
        assert!(!rendered.contains("fn boltffi_init_data_4demo5Point8origin_x"));
        assert!(!rendered.contains("__boltffi_receiver"));
        assert!(rendered.contains("Point :: origin_x ()"));
    }

    #[test]
    fn native_direct_record_expansion_emits_async_initializer_wrapper() {
        let mut initializer = record_method(
            "load",
            Receiver::None,
            Vec::new(),
            ReturnDef::value(TypeExpr::SelfType),
        );
        initializer.execution = ExecutionKind::Async;
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source
            .records
            .push(direct_point_record_with_method(initializer));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_record(&source, &expansion, &source.records[0]).expect("expanded record");

        let generated = quote! {
            #[repr(C)]
            #[derive(Clone, Copy)]
            pub struct Point {
                pub x: f64,
            }

            impl Point {
                pub async fn load() -> Self {
                    Self { x: 1.0 }
                }
            }

            #tokens
        };
        syn::parse2::<syn::File>(generated.clone())
            .expect("direct record async initializer parses");
        assert_generated_crate_checks("native_direct_record_async_initializer", generated);
        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_init_data_4demo5Point4load"));
        assert!(rendered.contains(
            ":: boltffi :: __private :: rustfuture :: rust_future_new (async move { Point :: load () . await })"
        ));
        assert!(rendered.contains("fn boltffi_async_init_data_4demo5Point4load_poll"));
        assert!(rendered.contains("fn boltffi_async_init_data_4demo5Point4load_complete"));
    }

    #[test]
    fn native_direct_record_expansion_emits_instance_method_wrapper() {
        let method = record_method(
            "norm",
            Receiver::Shared,
            Vec::new(),
            ReturnDef::value(TypeExpr::Primitive(Primitive::F64)),
        );
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.records.push(direct_point_record_with_method(method));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_record(&source, &expansion, &source.records[0]).expect("expanded record");

        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_method_data_4demo5Point4norm"));
        assert!(rendered.contains(
            "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustParam < Point , { < Point as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "let __boltffi_receiver = unsafe { < Point as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_param (__boltffi_receiver) } ;"
        ));
        assert!(rendered.contains("__boltffi_receiver . norm ()"));
    }

    #[test]
    fn native_direct_record_method_returning_self_renders_concrete_record_type() {
        let method = record_method(
            "copy",
            Receiver::Shared,
            Vec::new(),
            ReturnDef::value(TypeExpr::SelfType),
        );
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.records.push(direct_point_record_with_method(method));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_record(&source, &expansion, &source.records[0]).expect("expanded record");

        syn::parse2::<syn::File>(quote! {
            #[repr(C)]
            #[derive(Clone, Copy)]
            pub struct Point {
                pub x: f64,
            }

            impl Point {
                pub fn copy(&self) -> Self {
                    *self
                }
            }

            #tokens
        })
        .expect("direct record self-returning method expansion parses");
        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_method_data_4demo5Point4copy"));
        assert!(rendered.contains(
            "-> :: boltffi :: __private :: crossing :: OutOfRustReturn < Point , { < Point as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains("__boltffi_receiver . copy ()"));
    }

    #[test]
    fn native_direct_record_expansion_emits_async_instance_method_wrapper() {
        let mut method = record_method(
            "compute",
            Receiver::Shared,
            Vec::new(),
            ReturnDef::value(TypeExpr::Primitive(Primitive::F64)),
        );
        method.execution = ExecutionKind::Async;
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.records.push(direct_point_record_with_method(method));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_record(&source, &expansion, &source.records[0]).expect("expanded record");

        syn::parse2::<syn::File>(quote! {
            #[repr(C)]
            #[derive(Clone, Copy)]
            pub struct Point {
                pub x: f64,
            }

            impl Point {
                pub async fn compute(&self) -> f64 {
                    self.x
                }
            }

            #tokens
        })
        .expect("direct record async method expansion parses");
        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_method_data_4demo5Point7compute"));
        assert!(rendered.contains(
            ":: boltffi :: __private :: rustfuture :: rust_future_new (async move { __boltffi_receiver . compute () . await })"
        ));
        assert!(rendered.contains("fn boltffi_async_method_data_4demo5Point7compute_poll"));
    }

    #[test]
    fn wasm_direct_record_expansion_emits_async_instance_method_wrapper() {
        let mut method = record_method(
            "compute",
            Receiver::Shared,
            Vec::new(),
            ReturnDef::value(TypeExpr::Primitive(Primitive::F64)),
        );
        method.execution = ExecutionKind::Async;
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.records.push(direct_point_record_with_method(method));
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_record(&source, &expansion, &source.records[0]).expect("expanded record");

        syn::parse2::<syn::File>(quote! {
            #[repr(C)]
            #[derive(Clone, Copy)]
            pub struct Point {
                pub x: f64,
            }

            impl Point {
                pub async fn compute(&self) -> f64 {
                    self.x
                }
            }

            #tokens
        })
        .expect("wasm direct record async method expansion parses");
        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_method_data_4demo5Point7compute"));
        assert!(rendered.contains(
            "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustParam < Point , { < Point as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            ":: boltffi :: __private :: rustfuture :: rust_future_new (async move { __boltffi_receiver . compute () . await })"
        ));
        assert!(rendered.contains("fn boltffi_async_method_data_4demo5Point7compute_poll_sync"));
    }

    #[test]
    fn wasm_direct_record_expansion_completes_async_return_by_value() {
        let mut method = record_method(
            "duplicate",
            Receiver::Shared,
            Vec::new(),
            ReturnDef::value(TypeExpr::SelfType),
        );
        method.execution = ExecutionKind::Async;
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.records.push(direct_point_record_with_method(method));
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_record(&source, &expansion, &source.records[0]).expect("expanded record");

        syn::parse2::<syn::File>(quote! {
            #[repr(C)]
            #[derive(Clone, Copy)]
            pub struct Point {
                pub x: f64,
            }

            impl Point {
                pub async fn duplicate(&self) -> Self {
                    *self
                }
            }

            #tokens
        })
        .expect("wasm direct record async return expansion parses");
        let rendered = tokens.to_string();
        assert!(rendered.contains(
            "fn boltffi_async_method_data_4demo5Point9duplicate_complete (handle : :: boltffi :: __private :: RustFutureHandle , out_status : * mut :: boltffi :: __private :: FfiStatus ,) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < Point , { < Point as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "< Point as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_result)"
        ));
        assert!(rendered.contains(
            "< Point as :: boltffi :: __private :: crossing :: Crosses < _ >> :: rejected_return ()"
        ));
        assert!(!rendered.contains("__boltffi_return_out"));
    }

    #[test]
    fn native_direct_record_expansion_lends_a_mutable_receiver_through_its_crossing() {
        let method = record_method(
            "shift",
            Receiver::Mutable,
            Vec::new(),
            ReturnDef::value(TypeExpr::Primitive(Primitive::F64)),
        );
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.records.push(direct_point_record_with_method(method));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_record(&source, &expansion, &source.records[0]).expect("expanded record");

        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_method_data_4demo5Point5shift"));
        assert!(rendered.contains(
            "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustMutParam < Point , { < Point as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "< Point as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: hold (__boltffi_receiver)"
        ));
        assert!(rendered.contains("< Point as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: borrow_mut (& mut ____boltffi_boltffi_receiver_storage) . shift ()"));
        assert!(
            rendered.contains(
                ":: write_back (____boltffi_boltffi_receiver_storage , __boltffi_receiver)"
            )
        );
    }

    #[test]
    fn wasm_direct_record_expansion_writes_mutable_receiver_back() {
        let method = record_method(
            "shift",
            Receiver::Mutable,
            Vec::new(),
            ReturnDef::value(TypeExpr::Primitive(Primitive::F64)),
        );
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.records.push(direct_point_record_with_method(method));
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_record(&source, &expansion, &source.records[0]).expect("expanded record");

        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_method_data_4demo5Point5shift"));
        assert!(rendered.contains(
            "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustMutParam < Point , { < Point as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "< Point as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: hold (__boltffi_receiver)"
        ));
        assert!(rendered.contains("< Point as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: borrow_mut (& mut ____boltffi_boltffi_receiver_storage) . shift ()"));
        assert!(
            rendered.contains(
                ":: write_back (____boltffi_boltffi_receiver_storage , __boltffi_receiver)"
            )
        );
    }

    #[test]
    fn native_encoded_record_expansion_emits_static_initializer_wrapper() {
        let initializer = record_method(
            "from_name",
            Receiver::None,
            vec![parameter("name", TypeExpr::String)],
            ReturnDef::value(TypeExpr::SelfType),
        );
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.records.push(profile_record_with_method(initializer));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_record(&source, &expansion, &source.records[0]).expect("expanded record");

        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_init_data_4demo7Profile9from_name"));
        assert!(rendered.contains("Profile :: from_name (name)"));
        assert!(rendered.contains(
            "< String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_param (name)"
        ));
        assert!(rendered.contains(
            "< Profile as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_result)"
        ));
    }

    #[test]
    fn native_encoded_record_expansion_emits_fallible_initializer_slot() {
        let initializer = record_method(
            "try_from_name",
            Receiver::None,
            vec![parameter("name", TypeExpr::String)],
            result_return(TypeExpr::SelfType, TypeExpr::String),
        );
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.records.push(profile_record_with_method(initializer));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_record(&source, &expansion, &source.records[0]).expect("expanded record");

        let rendered = tokens.to_string();
        assert!(rendered.contains(
            "fn boltffi_init_data_4demo7Profile13try_from_name (name : :: boltffi :: __private :: crossing :: IntoRustParam < String , { < String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: OutOfRustReturn < Profile , { < Profile as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > >"
        ));
        assert!(
            rendered.contains("return :: boltffi :: __private :: FfiFallible :: rejected () ;")
        );
        assert!(rendered.contains("Profile :: try_from_name (name)"));
        assert!(rendered.contains(
            ":: core :: result :: Result :: Ok (__boltffi_success) => { :: boltffi :: __private :: FfiFallible :: succeeded (< Profile as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_success)) }"
        ));
    }

    #[test]
    fn native_encoded_record_expansion_emits_instance_method_wrapper() {
        let method = record_method(
            "display_name",
            Receiver::Shared,
            Vec::new(),
            ReturnDef::value(TypeExpr::String),
        );
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.records.push(profile_record_with_method(method));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_record(&source, &expansion, &source.records[0]).expect("expanded record");

        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_method_data_4demo7Profile12display_name"));
        assert!(rendered.contains(
            "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustParam < Profile , { < Profile as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "< Profile as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_param (__boltffi_receiver)"
        ));
        assert!(rendered.contains("__boltffi_receiver . display_name ()"));
    }

    #[test]
    fn native_encoded_record_expansion_emits_async_instance_method_wrapper() {
        let mut method = record_method(
            "display_name",
            Receiver::Shared,
            Vec::new(),
            ReturnDef::value(TypeExpr::String),
        );
        method.execution = ExecutionKind::Async;
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.records.push(profile_record_with_method(method));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_record(&source, &expansion, &source.records[0]).expect("expanded record");

        let generated = quote! {
            pub struct Profile {
                pub name: String,
            }

            impl Profile {
                pub async fn display_name(&self) -> String {
                    self.name.clone()
                }
            }

            #tokens
        };
        syn::parse2::<syn::File>(generated.clone())
            .expect("encoded record async method expansion parses");
        assert_generated_crate_checks("native_encoded_record_async_method", generated);
        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_method_data_4demo7Profile12display_name"));
        assert!(rendered.contains("fn boltffi_async_method_data_4demo7Profile12display_name_poll"));
        assert!(
            rendered
                .contains(":: boltffi :: __private :: rustfuture :: rust_future_new (async move")
        );
    }

    #[test]
    fn wasm_encoded_record_expansion_emits_instance_method_wrapper() {
        let method = record_method(
            "display_name",
            Receiver::Shared,
            Vec::new(),
            ReturnDef::value(TypeExpr::String),
        );
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.records.push(profile_record_with_method(method));
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_record(&source, &expansion, &source.records[0]).expect("expanded record");

        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_method_data_4demo7Profile12display_name"));
        assert!(rendered.contains(
            "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustParam < Profile , { < Profile as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "< Profile as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_param (__boltffi_receiver)"
        ));
        assert!(rendered.contains("__boltffi_receiver . display_name ()"));
        assert!(!rendered.contains("into_packed"));
    }

    #[test]
    fn native_c_style_enum_expansion_emits_scalar_transport_traits() {
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.enums.push(status_enum());
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_enumeration(&source, &expansion, &source.enums[0]).expect("expanded enum");

        syn::parse2::<syn::File>(quote! {
            pub enum Status {
                Ready,
                Failed,
            }

            #tokens
        })
        .expect("c-style enum expansion parses");
        let rendered = tokens.to_string();
        assert!(rendered.contains(
            "impl :: boltffi :: __private :: crossing :: Crosses < Status > for Status { type As = :: boltffi :: __private :: crossing :: DirectEnum < Status > ; }"
        ));
        assert!(rendered.contains(
            "unsafe impl :: boltffi :: __private :: crossing :: Discriminated for Status"
        ));
        assert!(rendered.contains("type Discriminant = i32"));
        assert!(rendered.contains("impl :: boltffi :: __private :: wire :: WireEncode for Status"));
        assert!(rendered.contains("impl :: boltffi :: __private :: wire :: WireDecode for Status"));
        assert!(rendered.contains("Status :: Ready as i32"));
        assert!(rendered.contains("Status :: Failed as i32"));
        assert!(rendered.contains("Some (Status :: Ready)"));
        assert!(rendered.contains("Some (Status :: Failed)"));
        assert!(rendered.contains(
            "< Self as :: boltffi :: __private :: crossing :: Discriminated > :: from_discriminant (value)"
        ));
        assert!(rendered.contains("InvalidWireValue :: EnumTag"));
    }

    #[test]
    fn native_c_style_enum_expansion_emits_instance_method_wrapper() {
        let method = record_method(
            "is_ready",
            Receiver::Shared,
            Vec::new(),
            ReturnDef::value(TypeExpr::Primitive(Primitive::Bool)),
        );
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.enums.push(status_enum_with_method(method));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_enumeration(&source, &expansion, &source.enums[0]).expect("expanded enum");

        syn::parse2::<syn::File>(quote! {
            pub enum Status {
                Ready,
                Failed,
            }

            impl Status {
                pub fn is_ready(&self) -> bool {
                    matches!(self, Self::Ready)
                }
            }

            #tokens
        })
        .expect("c-style enum method expansion parses");
        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_method_data_4demo6Status8is_ready"));
        assert!(rendered.contains(
            "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustParam < Status , { < Status as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "< Status as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_param (__boltffi_receiver)"
        ));
        assert!(rendered.contains("__boltffi_receiver . is_ready ()"));
    }

    #[test]
    fn native_scalar_enum_expansion_lends_a_mutable_receiver_through_its_crossing() {
        let method = record_method("replace", Receiver::Mutable, Vec::new(), ReturnDef::Void);
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.enums.push(status_enum_with_method(method));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let tokens =
            expand_enumeration(&source, &expansion, &source.enums[0]).expect("mutable enum");
        let rendered = tokens.to_string();
        assert!(rendered.contains(
            "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustMutParam < Status , { < Status as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "< Status as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: hold (__boltffi_receiver)"
        ));
        assert!(rendered.contains("< Status as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: borrow_mut (& mut ____boltffi_boltffi_receiver_storage) . replace ()"));
        assert!(
            rendered.contains(
                ":: write_back (____boltffi_boltffi_receiver_storage , __boltffi_receiver)"
            )
        );
    }

    #[test]
    fn wasm32_scalar_enum_expansion_lends_a_mutable_receiver_through_its_crossing() {
        let method = record_method("replace", Receiver::Mutable, Vec::new(), ReturnDef::Void);
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.enums.push(status_enum_with_method(method));
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let tokens =
            expand_enumeration(&source, &expansion, &source.enums[0]).expect("mutable enum");
        let rendered = tokens.to_string();
        assert!(rendered.contains(
            "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustMutParam < Status , { < Status as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "< Status as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: hold (__boltffi_receiver)"
        ));
        assert!(rendered.contains("< Status as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: borrow_mut (& mut ____boltffi_boltffi_receiver_storage) . replace ()"));
        assert!(
            rendered.contains(
                ":: write_back (____boltffi_boltffi_receiver_storage , __boltffi_receiver)"
            )
        );
        assert!(!rendered.contains("receiver_out"));
    }

    #[test]
    fn native_c_style_enum_expansion_emits_static_method_wrapper() {
        let method = record_method(
            "count",
            Receiver::None,
            Vec::new(),
            ReturnDef::value(TypeExpr::Primitive(Primitive::U32)),
        );
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.enums.push(status_enum_with_method(method));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_enumeration(&source, &expansion, &source.enums[0]).expect("expanded enum");

        syn::parse2::<syn::File>(quote! {
            pub enum Status {
                Ready,
                Failed,
            }

            impl Status {
                pub fn count() -> u32 {
                    2
                }
            }

            #tokens
        })
        .expect("c-style enum static method expansion parses");
        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_method_data_4demo6Status5count"));
        assert!(!rendered.contains("fn boltffi_init_data_demo_status_count"));
        assert!(!rendered.contains("__boltffi_receiver"));
        assert!(rendered.contains("Status :: count ()"));
    }

    #[test]
    fn native_c_style_enum_expansion_emits_initializer_wrapper() {
        let initializer = record_method(
            "default_status",
            Receiver::None,
            Vec::new(),
            ReturnDef::value(TypeExpr::SelfType),
        );
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.enums.push(status_enum_with_method(initializer));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_enumeration(&source, &expansion, &source.enums[0]).expect("expanded enum");

        syn::parse2::<syn::File>(quote! {
            pub enum Status {
                Ready,
                Failed,
            }

            impl Status {
                pub fn default_status() -> Self {
                    Self::Ready
                }
            }

            #tokens
        })
        .expect("c-style enum initializer expansion parses");
        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_init_data_4demo6Status14default_status"));
        assert!(!rendered.contains("fn boltffi_method_data_demo_status_default_status"));
        assert!(rendered.contains("Status :: default_status ()"));
        assert!(rendered.contains(
            "-> :: boltffi :: __private :: crossing :: OutOfRustReturn < Status , { < Status as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
    }

    #[test]
    fn native_c_style_enum_expansion_emits_async_initializer_wrapper() {
        let mut initializer = record_method(
            "load",
            Receiver::None,
            Vec::new(),
            ReturnDef::value(TypeExpr::SelfType),
        );
        initializer.execution = ExecutionKind::Async;
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.enums.push(status_enum_with_method(initializer));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_enumeration(&source, &expansion, &source.enums[0]).expect("expanded enum");

        syn::parse2::<syn::File>(quote! {
            pub enum Status {
                Ready,
                Failed,
            }

            impl Status {
                pub async fn load() -> Self {
                    Self::Ready
                }
            }

            #tokens
        })
        .expect("c-style enum async initializer expansion parses");
        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_init_data_4demo6Status4load"));
        assert!(rendered.contains(
            ":: boltffi :: __private :: rustfuture :: rust_future_new (async move { Status :: load () . await })"
        ));
        assert!(rendered.contains("fn boltffi_async_init_data_4demo6Status4load_poll"));
        assert!(rendered.contains("fn boltffi_async_init_data_4demo6Status4load_complete"));
    }

    #[test]
    fn wasm_c_style_enum_expansion_emits_async_initializer_wrapper() {
        let mut initializer = record_method(
            "load",
            Receiver::None,
            Vec::new(),
            ReturnDef::value(TypeExpr::SelfType),
        );
        initializer.execution = ExecutionKind::Async;
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.enums.push(status_enum_with_method(initializer));
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_enumeration(&source, &expansion, &source.enums[0]).expect("expanded enum");

        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_init_data_4demo6Status4load"));
        assert!(rendered.contains(
            ":: boltffi :: __private :: rustfuture :: rust_future_new (async move { Status :: load () . await })"
        ));
        assert!(rendered.contains("fn boltffi_async_init_data_4demo6Status4load_poll_sync"));
        assert!(rendered.contains("fn boltffi_async_init_data_4demo6Status4load_complete"));
    }

    #[test]
    fn native_c_style_enum_method_returning_self_renders_concrete_enum_type() {
        let method = record_method(
            "clone_status",
            Receiver::Shared,
            Vec::new(),
            ReturnDef::value(TypeExpr::SelfType),
        );
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.enums.push(status_enum_with_method(method));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_enumeration(&source, &expansion, &source.enums[0]).expect("expanded enum");

        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_method_data_4demo6Status12clone_status"));
        assert!(rendered.contains(
            "-> :: boltffi :: __private :: crossing :: OutOfRustReturn < Status , { < Status as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains("__boltffi_receiver . clone_status ()"));
    }

    #[test]
    fn native_data_enum_expansion_emits_wire_traits_for_payload_variants() {
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.enums.push(event_enum());
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_enumeration(&source, &expansion, &source.enums[0]).expect("expanded enum");

        syn::parse2::<syn::File>(quote! {
            pub enum Event {
                Empty,
                Count(u32),
                Named { name: String },
            }

            #tokens
        })
        .expect("data enum expansion parses");
        let rendered = tokens.to_string();
        assert!(rendered.contains(
            "impl :: boltffi :: __private :: crossing :: Crosses < Event > for Event { type As = :: boltffi :: __private :: crossing :: Encoded < Event , () > ; }"
        ));
        assert!(rendered.contains("impl :: boltffi :: __private :: wire :: WireEncode for Event"));
        assert!(rendered.contains("impl :: boltffi :: __private :: wire :: WireDecode for Event"));
        assert!(rendered.contains("Event :: Empty => 4usize"));
        assert!(rendered.contains("Event :: Count (__boltffi_payload0)"));
        assert!(rendered.contains("Event :: Named { name }"));
        assert!(
            rendered
                .contains("buffer [0 .. 4] . copy_from_slice (& (1i32 as i32) . to_le_bytes ())")
        );
        assert!(rendered.contains("InvalidWireValue :: EnumTag"));
        assert!(rendered.contains(
            "let (__boltffi_payload0 , __boltffi_payload0_used) = < u32 as :: boltffi :: __private :: wire :: WireDecode < _ >> :: decode_from"
        ));
        assert!(rendered.contains(
            "let (name , __boltffi_name_used) = < String as :: boltffi :: __private :: wire :: WireDecode < _ >> :: decode_from"
        ));
    }

    #[test]
    fn native_data_enum_expansion_emits_encoded_instance_method_wrapper() {
        let method = record_method(
            "label",
            Receiver::Shared,
            Vec::new(),
            ReturnDef::value(TypeExpr::String),
        );
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.enums.push(event_enum_with_method(method));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_enumeration(&source, &expansion, &source.enums[0]).expect("expanded enum");

        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_method_data_4demo5Event5label"));
        assert!(rendered.contains(
            "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustParam < Event , { < Event as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "let __boltffi_receiver = unsafe { < Event as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_param (__boltffi_receiver) } ;"
        ));
        assert!(!rendered.contains("____boltffi_boltffi_receiver_storage"));
        assert!(rendered.contains("__boltffi_receiver . label ()"));
    }

    #[test]
    fn native_data_enum_expansion_lends_a_mutable_receiver_through_its_crossing() {
        let method = record_method("replace", Receiver::Mutable, Vec::new(), ReturnDef::Void);
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.enums.push(event_enum_with_method(method));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let tokens =
            expand_enumeration(&source, &expansion, &source.enums[0]).expect("mutable enum");
        let rendered = tokens.to_string();
        assert!(rendered.contains(
            "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustMutParam < Event , { < Event as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "< Event as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: hold (__boltffi_receiver)"
        ));
        assert!(rendered.contains("< Event as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: borrow_mut (& mut ____boltffi_boltffi_receiver_storage) . replace ()"));
        assert!(
            rendered.contains(
                ":: write_back (____boltffi_boltffi_receiver_storage , __boltffi_receiver)"
            )
        );
    }

    #[test]
    fn wasm32_data_enum_expansion_lends_a_mutable_receiver_through_its_crossing() {
        let method = record_method("replace", Receiver::Mutable, Vec::new(), ReturnDef::Void);
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.enums.push(event_enum_with_method(method));
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let tokens =
            expand_enumeration(&source, &expansion, &source.enums[0]).expect("mutable enum");
        let rendered = tokens.to_string();
        assert!(rendered.contains(
            "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustMutParam < Event , { < Event as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "< Event as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: hold (__boltffi_receiver)"
        ));
        assert!(rendered.contains("< Event as :: boltffi :: __private :: crossing :: CrossesByMut < _ >> :: borrow_mut (& mut ____boltffi_boltffi_receiver_storage) . replace ()"));
        assert!(
            rendered.contains(
                ":: write_back (____boltffi_boltffi_receiver_storage , __boltffi_receiver)"
            )
        );
    }

    #[test]
    fn native_data_enum_expansion_emits_async_instance_method_wrapper() {
        let mut method = record_method(
            "label",
            Receiver::Shared,
            Vec::new(),
            ReturnDef::value(TypeExpr::String),
        );
        method.execution = ExecutionKind::Async;
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.enums.push(event_enum_with_method(method));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_enumeration(&source, &expansion, &source.enums[0]).expect("expanded enum");

        let generated = quote! {
            pub enum Event {
                Empty,
                Count(u32),
                Named { name: String },
            }

            impl Event {
                pub async fn label(&self) -> String {
                    String::new()
                }
            }

            #tokens
        };
        syn::parse2::<syn::File>(generated.clone())
            .expect("data enum async method expansion parses");
        assert_generated_crate_checks("native_data_enum_async_method", generated);
        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_method_data_4demo5Event5label"));
        assert!(rendered.contains("fn boltffi_async_method_data_4demo5Event5label_poll"));
        assert!(
            rendered
                .contains(":: boltffi :: __private :: rustfuture :: rust_future_new (async move")
        );
    }

    #[test]
    fn wasm_data_enum_expansion_emits_async_instance_method_wrapper() {
        let mut method = record_method(
            "label",
            Receiver::Shared,
            Vec::new(),
            ReturnDef::value(TypeExpr::String),
        );
        method.execution = ExecutionKind::Async;
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.enums.push(event_enum_with_method(method));
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_enumeration(&source, &expansion, &source.enums[0]).expect("expanded enum");

        syn::parse2::<syn::File>(quote! {
            pub enum Event {
                Empty,
                Count(u32),
                Named { name: String },
            }

            impl Event {
                pub async fn label(&self) -> String {
                    String::new()
                }
            }

            #tokens
        })
        .expect("wasm data enum async method expansion parses");
        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_method_data_4demo5Event5label"));
        assert!(rendered.contains(
            "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustParam < Event , { < Event as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(
            rendered
                .contains(":: boltffi :: __private :: rustfuture :: rust_future_new (async move")
        );
        assert!(rendered.contains("fn boltffi_async_method_data_4demo5Event5label_poll_sync"));
    }

    #[test]
    fn native_data_enum_expansion_emits_static_method_wrapper() {
        let method = record_method(
            "kind_count",
            Receiver::None,
            Vec::new(),
            ReturnDef::value(TypeExpr::Primitive(Primitive::U32)),
        );
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.enums.push(event_enum_with_method(method));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_enumeration(&source, &expansion, &source.enums[0]).expect("expanded enum");

        syn::parse2::<syn::File>(quote! {
            pub enum Event {
                Empty,
                Count(u32),
                Named { name: String },
            }

            impl Event {
                pub fn kind_count() -> u32 {
                    3
                }
            }

            #tokens
        })
        .expect("data enum static method expansion parses");
        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_method_data_4demo5Event10kind_count"));
        assert!(!rendered.contains("fn boltffi_init_data_demo_event_kind_count"));
        assert!(!rendered.contains("__boltffi_receiver"));
        assert!(rendered.contains("Event :: kind_count ()"));
    }

    #[test]
    fn native_data_enum_expansion_emits_initializer_wrapper() {
        let initializer = record_method(
            "empty_event",
            Receiver::None,
            Vec::new(),
            ReturnDef::value(TypeExpr::SelfType),
        );
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.enums.push(event_enum_with_method(initializer));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_enumeration(&source, &expansion, &source.enums[0]).expect("expanded enum");

        syn::parse2::<syn::File>(quote! {
            pub enum Event {
                Empty,
                Count(u32),
                Named { name: String },
            }

            impl Event {
                pub fn empty_event() -> Self {
                    Self::Empty
                }
            }

            #tokens
        })
        .expect("data enum initializer expansion parses");
        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_init_data_4demo5Event11empty_event"));
        assert!(!rendered.contains("fn boltffi_method_data_demo_event_empty_event"));
        assert!(rendered.contains("Event :: empty_event ()"));
        assert!(rendered.contains(
            "fn boltffi_init_data_4demo5Event11empty_event () -> :: boltffi :: __private :: crossing :: OutOfRustReturn < Event , { < Event as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "< Event as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_result)"
        ));
    }

    #[test]
    fn wasm_data_enum_expansion_emits_initializer_wrapper() {
        let initializer = record_method(
            "empty_event",
            Receiver::None,
            Vec::new(),
            ReturnDef::value(TypeExpr::SelfType),
        );
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.enums.push(event_enum_with_method(initializer));
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_enumeration(&source, &expansion, &source.enums[0]).expect("expanded enum");

        let rendered = tokens.to_string();
        assert!(rendered.contains(
            "fn boltffi_init_data_4demo5Event11empty_event () -> :: boltffi :: __private :: crossing :: OutOfRustReturn < Event , { < Event as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains("Event :: empty_event ()"));
        assert!(rendered.contains(
            "< Event as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_result) }"
        ));
        assert!(!rendered.contains("into_packed"));
    }

    #[test]
    fn native_data_enum_expansion_emits_async_initializer_wrapper() {
        let mut initializer = record_method(
            "load",
            Receiver::None,
            Vec::new(),
            ReturnDef::value(TypeExpr::SelfType),
        );
        initializer.execution = ExecutionKind::Async;
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.enums.push(event_enum_with_method(initializer));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_enumeration(&source, &expansion, &source.enums[0]).expect("expanded enum");

        syn::parse2::<syn::File>(quote! {
            pub enum Event {
                Empty,
                Count(u32),
                Named { name: String },
            }

            impl Event {
                pub async fn load() -> Self {
                    Self::Empty
                }
            }

            #tokens
        })
        .expect("data enum async initializer expansion parses");
        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_init_data_4demo5Event4load"));
        assert!(rendered.contains(
            ":: boltffi :: __private :: rustfuture :: rust_future_new (async move { Event :: load () . await })"
        ));
        assert!(rendered.contains("fn boltffi_async_init_data_4demo5Event4load_poll"));
        assert!(rendered.contains("fn boltffi_async_init_data_4demo5Event4load_complete"));
    }

    #[test]
    fn native_custom_return_crosses_as_its_representation() {
        let source = custom_return_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn stamp() -> Timestamp {
                Timestamp::now()
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn stamp() -> Timestamp {
                    Timestamp::now()
                }
                #[unsafe(no_mangle)]
                pub extern "C" fn boltffi_function_4demo5stamp() -> ::boltffi::__private::crossing::OutOfRustReturn<Timestamp, { <Timestamp as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let __boltffi_result = self::stamp();
                    <Timestamp as ::boltffi::__private::crossing::Crosses<_>>::send_return(__boltffi_result)
                }
            }
            .to_string()
        );
        let registration = timestamp_registration();
        assert_generated_crate_checks(
            "native_custom_return",
            quote! {
                pub struct Timestamp(i64);

                pub fn timestamp_into_ffi(value: &Timestamp) -> i64 {
                    value.0
                }

                pub fn timestamp_try_from_ffi(value: i64) -> Result<Timestamp, ()> {
                    Ok(Timestamp(value))
                }

                impl Timestamp {
                    fn now() -> Self {
                        Timestamp(7)
                    }
                }

                const _: () = assert!(
                    <Timestamp as ::boltffi::__private::crossing::Crosses<_>>::KIND
                        == <i64 as ::boltffi::__private::crossing::Crosses<_>>::KIND
                );

                #registration
                #tokens
            },
        );
    }

    #[test]
    fn native_custom_error_encodes_through_the_custom_codec() {
        let source = custom_result_error_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn try_stamp() -> Result<u32, Timestamp> {
                Err(Timestamp::now())
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let rendered = tokens.to_string();

        assert!(rendered.contains(
            "pub extern \"C\" fn boltffi_function_4demo9try_stamp () -> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > >"
        ));
        assert!(rendered.contains(":: core :: result :: Result :: Err (__boltffi_error) => { :: boltffi :: __private :: FfiFallible :: failed (:: boltffi :: __private :: FfiBuf :: from_vec (:: boltffi :: __private :: wire :: WireEncode :: < _ > :: into_wire_bytes (__boltffi_error))) }"));
        assert!(!rendered.contains("timestamp_into_ffi"));
        let registration = timestamp_registration();
        assert_generated_crate_checks(
            "native_custom_error",
            quote! {
                pub struct Timestamp(i64);

                pub fn timestamp_into_ffi(value: &Timestamp) -> i64 {
                    value.0
                }

                pub fn timestamp_try_from_ffi(value: i64) -> Result<Timestamp, ()> {
                    Ok(Timestamp(value))
                }

                impl Timestamp {
                    fn now() -> Self {
                        Timestamp(7)
                    }
                }

                #registration
                #tokens
            },
        );
    }

    #[test]
    fn native_nested_custom_return_crosses_through_the_custom_codec() {
        let source = nested_custom_return_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn timeline() -> Vec<Option<Timestamp>> {
                Vec::new()
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let rendered = tokens.to_string();

        assert!(rendered.contains(&format!(
            "{} :: send_return",
            crosses_as("Vec < Option < Timestamp > >")
        )));
        assert!(!rendered.contains("timestamp_into_ffi"));
        let registration = timestamp_registration();
        assert_generated_crate_checks(
            "native_nested_custom_return",
            quote! {
                pub struct Timestamp(i64);

                pub fn timestamp_into_ffi(value: &Timestamp) -> i64 {
                    value.0
                }

                pub fn timestamp_try_from_ffi(value: i64) -> Result<Timestamp, ()> {
                    Ok(Timestamp(value))
                }

                #registration
                #tokens
            },
        );
    }

    #[test]
    fn native_interned_strings_and_customs_cross_together() {
        let source = interned_string_and_custom_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn transform(
                browser: boltffi::InternedString<BrowserName>,
                nested: Option<Vec<boltffi::InternedString<BrowserName>>>,
                outcome: Result<boltffi::InternedString<BrowserName>, Timestamp>,
                values: std::collections::HashMap<boltffi::InternedString<BrowserName>, Timestamp>,
            ) -> Result<
                (
                    boltffi::InternedString<BrowserName>,
                    Option<Vec<boltffi::InternedString<BrowserName>>>,
                    std::collections::HashMap<boltffi::InternedString<BrowserName>, Timestamp>,
                ),
                Timestamp,
            > {
                match outcome {
                    Ok(_) => Ok((browser, nested, values)),
                    Err(error) => Err(error),
                }
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let rendered = tokens.to_string();

        assert!(!rendered.contains("timestamp_into_ffi"));
        assert!(!rendered.contains("timestamp_try_from_ffi"));
        let registration = timestamp_registration();
        assert_generated_crate_checks(
            "native_interned_string_and_custom",
            quote! {
                boltffi::interned_string_pool! {
                    pub BrowserName {
                        Chrome = "Chrome",
                        Safari = "Safari",
                    }
                }

                pub struct Timestamp(i64);

                pub fn timestamp_into_ffi(value: &Timestamp) -> i64 {
                    value.0
                }

                pub fn timestamp_try_from_ffi(value: i64) -> Result<Timestamp, ()> {
                    Ok(Timestamp(value))
                }

                #registration
                #tokens
            },
        );
    }

    #[test]
    fn function_expansion_uses_restricted_source_visibility() {
        let source = source_visibility_contract(Visibility::Restricted("crate".to_owned()));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn answer() -> u32 {
                42
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn answer() -> u32 {
                    42
                }
                #[unsafe(no_mangle)]
                pub(in crate) extern "C" fn boltffi_function_4demo6answer()
                -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let __boltffi_result = self::answer();
                    <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(
                        __boltffi_result
                    )
                }
            }
            .to_string()
        );
    }

    #[test]
    fn wasm_function_expansion_uses_wasm_cfg() {
        let source = source_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn answer() -> u32 {
                42
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn answer() -> u32 {
                    42
                }
                #[unsafe(no_mangle)]
                pub extern "C" fn boltffi_function_4demo6answer()
                -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let __boltffi_result = self::answer();
                    <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(
                        __boltffi_result
                    )
                }
            }
            .to_string()
        );
    }

    #[test]
    fn function_wrappers_compose_native_and_wasm_without_reemitting_source_item() {
        let source = source_contract();
        let native_lowered =
            lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
                .expect("native lowered bindings");
        let wasm_lowered =
            lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
                .expect("wasm lowered bindings");
        let native_expansion = Expansion::new(&native_lowered);
        let wasm_expansion = Expansion::new(&wasm_lowered);
        let syntax: ItemFn = syn::parse_quote! {
            pub fn answer() -> u32 {
                42
            }
        };

        let native_wrapper = wrapper::export::Export::function(
            native_expansion.function(&source.functions[0]).unwrap(),
            &native_expansion,
        )
        .expect("native wrapper");
        let wasm_wrapper = wrapper::export::Export::function(
            wasm_expansion.function(&source.functions[0]).unwrap(),
            &wasm_expansion,
        )
        .expect("wasm wrapper");

        let tokens = quote! {
            #syntax
            #native_wrapper
            #wasm_wrapper
        };

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn answer() -> u32 {
                    42
                }
                #[unsafe(no_mangle)]
                pub extern "C" fn boltffi_function_4demo6answer()
                -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let __boltffi_result = self::answer();
                    <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(
                        __boltffi_result
                    )
                }
                #[unsafe(no_mangle)]
                pub extern "C" fn boltffi_function_4demo6answer()
                -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let __boltffi_result = self::answer();
                    <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(
                        __boltffi_result
                    )
                }
            }
            .to_string()
        );
    }

    #[test]
    fn native_borrowed_string_return_expansion_encodes_result() {
        let mut function = FunctionDef::new(
            FunctionId::new("demo::label"),
            CanonicalName::single("label"),
        );
        function.returns = ReturnDef::value(TypeExpr::Str);
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.functions.push(function);
        let native_lowered =
            lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
                .expect("native lowered bindings");
        let native_expansion = Expansion::new(&native_lowered);
        let syntax: ItemFn = syn::parse_quote! {
            pub fn label() -> &'static str {
                "up"
            }
        };
        let native_wrapper = wrapper::export::Export::function(
            native_expansion.function(&source.functions[0]).unwrap(),
            &native_expansion,
        )
        .expect("native wrapper");
        let tokens = quote! {
            #syntax
            #native_wrapper
        };

        assert_generated_crate_checks("native_borrowed_string_return", tokens);
    }

    #[test]
    fn native_async_function_expansion_exports_poll_handle_lifecycle() {
        let source = async_answer_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub async fn answer() -> u32 {
                42
            }
        };

        let tokens = expand_function(&expansion, &source.functions[0], syntax)
            .expect("expanded async function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub async fn answer() -> u32 {
                    42
                }
                #[unsafe(no_mangle)]
                pub extern "C" fn boltffi_function_4demo6answer() -> ::boltffi::__private::RustFutureHandle {
                    ::boltffi::__private::rustfuture::rust_future_new(async move {
                        self::answer().await
                    })
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_async_function_4demo6answer_poll(
                    handle: ::boltffi::__private::RustFutureHandle,
                    callback_data: u64,
                    callback: ::boltffi::__private::RustFutureContinuationCallback,
                ) -> i8 {
                    unsafe {
                        ::boltffi::__private::rustfuture::rust_future_poll::<u32>(
                            handle,
                            callback,
                            callback_data
                        )
                    }
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_async_function_4demo6answer_complete(
                    handle: ::boltffi::__private::RustFutureHandle,
                    out_status: *mut ::boltffi::__private::FfiStatus,
                ) -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    match unsafe { ::boltffi::__private::rustfuture::rust_future_complete::<u32>(handle) } {
                        Ok(__boltffi_result) => {
                            if !out_status.is_null() {
                                unsafe {
                                    *out_status = ::boltffi::__private::FfiStatus::OK;
                                }
                            }
                            <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(__boltffi_result)
                        }
                        Err(status) => {
                            if !out_status.is_null() {
                                unsafe {
                                    *out_status = status;
                                }
                            }
                            <u32 as ::boltffi::__private::crossing::Crosses<_>>::rejected_return()
                        }
                    }
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_async_function_4demo6answer_panic_message(
                    handle: ::boltffi::__private::RustFutureHandle,
                ) -> ::boltffi::__private::FfiBuf {
                    match unsafe { ::boltffi::__private::rustfuture::rust_future_panic_message::<u32>(handle) } {
                        Some(message) => ::boltffi::__private::FfiBuf::wire_encode(&message),
                        None => ::boltffi::__private::FfiBuf::empty(),
                    }
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_async_function_4demo6answer_cancel(
                    handle: ::boltffi::__private::RustFutureHandle
                ) {
                    unsafe {
                        ::boltffi::__private::rustfuture::rust_future_cancel::<u32>(handle)
                    }
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_async_function_4demo6answer_free(
                    handle: ::boltffi::__private::RustFutureHandle
                ) {
                    unsafe {
                        ::boltffi::__private::rustfuture::rust_future_free::<u32>(handle)
                    }
                }
            }
            .to_string()
        );
    }

    #[test]
    fn native_async_encoded_return_expansion_completes_with_encoded_value() {
        let source = async_greet_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub async fn greet() -> String {
                String::from("hello")
            }
        };

        let tokens = expand_function(&expansion, &source.functions[0], syntax)
            .expect("expanded async function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub async fn greet() -> String {
                    String::from("hello")
                }
                #[unsafe(no_mangle)]
                pub extern "C" fn boltffi_function_4demo5greet() -> ::boltffi::__private::RustFutureHandle {
                    ::boltffi::__private::rustfuture::rust_future_new(async move {
                        self::greet().await
                    })
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_async_function_4demo5greet_poll(
                    handle: ::boltffi::__private::RustFutureHandle,
                    callback_data: u64,
                    callback: ::boltffi::__private::RustFutureContinuationCallback,
                ) -> i8 {
                    unsafe {
                        ::boltffi::__private::rustfuture::rust_future_poll::<String>(
                            handle,
                            callback,
                            callback_data
                        )
                    }
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_async_function_4demo5greet_complete(
                    handle: ::boltffi::__private::RustFutureHandle,
                    out_status: *mut ::boltffi::__private::FfiStatus,
                ) -> ::boltffi::__private::crossing::OutOfRustReturn<String, { <String as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    match unsafe { ::boltffi::__private::rustfuture::rust_future_complete::<String>(handle) } {
                        Ok(__boltffi_result) => {
                            if !out_status.is_null() {
                                unsafe {
                                    *out_status = ::boltffi::__private::FfiStatus::OK;
                                }
                            }
                            <String as ::boltffi::__private::crossing::Crosses<_>>::send_return(__boltffi_result)
                        }
                        Err(status) => {
                            if !out_status.is_null() {
                                unsafe {
                                    *out_status = status;
                                }
                            }
                            <String as ::boltffi::__private::crossing::Crosses<_>>::rejected_return()
                        }
                    }
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_async_function_4demo5greet_panic_message(
                    handle: ::boltffi::__private::RustFutureHandle,
                ) -> ::boltffi::__private::FfiBuf {
                    match unsafe { ::boltffi::__private::rustfuture::rust_future_panic_message::<String>(handle) } {
                        Some(message) => ::boltffi::__private::FfiBuf::wire_encode(&message),
                        None => ::boltffi::__private::FfiBuf::empty(),
                    }
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_async_function_4demo5greet_cancel(
                    handle: ::boltffi::__private::RustFutureHandle
                ) {
                    unsafe {
                        ::boltffi::__private::rustfuture::rust_future_cancel::<String>(handle)
                    }
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_async_function_4demo5greet_free(
                    handle: ::boltffi::__private::RustFutureHandle
                ) {
                    unsafe {
                        ::boltffi::__private::rustfuture::rust_future_free::<String>(handle)
                    }
                }
            }
            .to_string()
        );
    }

    #[test]
    fn native_async_result_expansion_completes_with_one_fallible_slot() {
        let source = async_result_i32_string_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub async fn try_count() -> Result<i32, String> {
                Ok(7)
            }
        };

        let tokens = expand_function(&expansion, &source.functions[0], syntax)
            .expect("expanded async function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub async fn try_count () -> Result < i32 , String > {
                Ok (7) }
                # [unsafe (no_mangle)] pub extern "C" fn boltffi_function_4demo9try_count () -> :: boltffi :: __private :: RustFutureHandle {
                :: boltffi :: __private :: rustfuture :: rust_future_new (async move {
                self :: try_count () . await }) }
                # [unsafe (no_mangle)] pub unsafe extern "C" fn boltffi_async_function_4demo9try_count_poll (handle : :: boltffi :: __private :: RustFutureHandle , callback_data : u64 , callback : :: boltffi :: __private :: RustFutureContinuationCallback ,) -> i8 {
                unsafe {
                :: boltffi :: __private :: rustfuture :: rust_future_poll :: < Result < i32 , String > > (handle , callback , callback_data) }
                } # [unsafe (no_mangle)] pub unsafe extern "C" fn boltffi_async_function_4demo9try_count_complete (handle : :: boltffi :: __private :: RustFutureHandle , out_status : * mut :: boltffi :: __private :: FfiStatus ,) -> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: OutOfRustReturn < i32 , {
                < i32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND }
                > > {
                match unsafe {
                :: boltffi :: __private :: rustfuture :: rust_future_complete :: < Result < i32 , String > > (handle) }
                {
                Ok (__boltffi_result) => {
                if ! out_status . is_null () {
                unsafe {
                * out_status = :: boltffi :: __private :: FfiStatus :: OK ;
                } }
                match __boltffi_result {
                :: core :: result :: Result :: Ok (__boltffi_success) => {
                :: boltffi :: __private :: FfiFallible :: succeeded (< i32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_success)) }
                :: core :: result :: Result :: Err (__boltffi_error) => {
                :: boltffi :: __private :: FfiFallible :: failed (:: boltffi :: __private :: FfiBuf :: from_vec (:: boltffi :: __private :: wire :: WireEncode :: < _ > :: into_wire_bytes (__boltffi_error))) }
                } }
                Err (status) => {
                if ! out_status . is_null () {
                unsafe {
                * out_status = status ;
                } }
                :: boltffi :: __private :: FfiFallible :: rejected () }
                } }
                # [unsafe (no_mangle)] pub unsafe extern "C" fn boltffi_async_function_4demo9try_count_panic_message (handle : :: boltffi :: __private :: RustFutureHandle ,) -> :: boltffi :: __private :: FfiBuf {
                match unsafe {
                :: boltffi :: __private :: rustfuture :: rust_future_panic_message :: < Result < i32 , String > > (handle) }
                {
                Some (message) => :: boltffi :: __private :: FfiBuf :: wire_encode (& message) , None => :: boltffi :: __private :: FfiBuf :: empty () , }
                } # [unsafe (no_mangle)] pub unsafe extern "C" fn boltffi_async_function_4demo9try_count_cancel (handle : :: boltffi :: __private :: RustFutureHandle) {
                unsafe {
                :: boltffi :: __private :: rustfuture :: rust_future_cancel :: < Result < i32 , String > > (handle) }
                } # [unsafe (no_mangle)] pub unsafe extern "C" fn boltffi_async_function_4demo9try_count_free (handle : :: boltffi :: __private :: RustFutureHandle) {
                unsafe {
                :: boltffi :: __private :: rustfuture :: rust_future_free :: < Result < i32 , String > > (handle) }
                }
            }
            .to_string()
        );
    }

    #[test]
    fn wasm_async_void_function_expansion_exports_sync_poll_lifecycle() {
        let source = async_ping_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub async fn ping() {}
        };

        let tokens = expand_function(&expansion, &source.functions[0], syntax)
            .expect("expanded async function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub async fn ping() {}
                #[unsafe(no_mangle)]
                pub extern "C" fn boltffi_function_4demo4ping() -> ::boltffi::__private::RustFutureHandle {
                    ::boltffi::__private::rustfuture::rust_future_new(async move {
                        self::ping().await
                    })
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_async_function_4demo4ping_poll_sync(
                    handle: ::boltffi::__private::RustFutureHandle,
                ) -> i32 {
                    unsafe {
                        ::boltffi::__private::rust_future_poll_sync::<()>(handle)
                    }
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_async_function_4demo4ping_complete(
                    handle: ::boltffi::__private::RustFutureHandle,
                    out_status: *mut ::boltffi::__private::FfiStatus,
                ) {
                    match unsafe { ::boltffi::__private::rustfuture::rust_future_complete::<()>(handle) } {
                        Ok(_) => {
                            if !out_status.is_null() {
                                unsafe {
                                    *out_status = ::boltffi::__private::FfiStatus::OK;
                                }
                            }
                        }
                        Err(status) => {
                            if !out_status.is_null() {
                                unsafe {
                                    *out_status = status;
                                }
                            }
                        }
                    }
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_async_function_4demo4ping_panic_message(
                    handle: ::boltffi::__private::RustFutureHandle,
                ) -> ::boltffi::__private::FfiBuf {
                    match unsafe { ::boltffi::__private::rustfuture::rust_future_panic_message::<()>(handle) } {
                        Some(message) => ::boltffi::__private::FfiBuf::wire_encode(&message),
                        None => ::boltffi::__private::FfiBuf::empty(),
                    }
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_async_function_4demo4ping_cancel(
                    handle: ::boltffi::__private::RustFutureHandle
                ) {
                    unsafe {
                        ::boltffi::__private::rustfuture::rust_future_cancel::<()>(handle)
                    }
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_async_function_4demo4ping_free(
                    handle: ::boltffi::__private::RustFutureHandle
                ) {
                    unsafe {
                        ::boltffi::__private::rustfuture::rust_future_free::<()>(handle)
                    }
                }
            }
            .to_string()
        );
    }

    #[test]
    fn native_async_owned_string_param_expansion_decodes_before_spawning_future() {
        let source = async_string_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub async fn name_len(name: String) -> u32 {
                name.len() as u32
            }
        };

        let tokens = expand_function(&expansion, &source.functions[0], syntax)
            .expect("expanded async function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub async fn name_len(name: String) -> u32 {
                    name.len() as u32
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_function_4demo8name_len(
                    name: ::boltffi::__private::crossing::IntoRustParam<
                        String,
                        { <String as ::boltffi::__private::crossing::Crosses<_>>::KIND }
                    >
                ) -> ::boltffi::__private::RustFutureHandle {
                    let name = unsafe {
                        <String as ::boltffi::__private::crossing::Crosses<_>>::receive_param(name)
                    };
                    let name = match name {
                        Ok(value) => value,
                        Err(rejected) => {
                            rejected.record(stringify!(name));
                            return ::boltffi::__private::rustfuture::rust_future_invalid_arg::<u32>();
                        }
                    };
                    ::boltffi::__private::rustfuture::rust_future_new(async move { self::name_len(name).await })
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_async_function_4demo8name_len_poll(
                    handle: ::boltffi::__private::RustFutureHandle,
                    callback_data: u64,
                    callback: ::boltffi::__private::RustFutureContinuationCallback,
                ) -> i8 {
                    unsafe {
                        ::boltffi::__private::rustfuture::rust_future_poll::<u32>(handle, callback, callback_data)
                    }
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_async_function_4demo8name_len_complete(
                    handle: ::boltffi::__private::RustFutureHandle,
                    out_status: *mut ::boltffi::__private::FfiStatus,
                ) -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    match unsafe { ::boltffi::__private::rustfuture::rust_future_complete::<u32>(handle) } {
                        Ok(__boltffi_result) => {
                            if !out_status.is_null() {
                                unsafe {
                                    *out_status = ::boltffi::__private::FfiStatus::OK;
                                }
                            }
                            <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(__boltffi_result)
                        }
                        Err(status) => {
                            if !out_status.is_null() {
                                unsafe {
                                    *out_status = status;
                                }
                            }
                            <u32 as ::boltffi::__private::crossing::Crosses<_>>::rejected_return()
                        }
                    }
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_async_function_4demo8name_len_panic_message(
                    handle: ::boltffi::__private::RustFutureHandle,
                ) -> ::boltffi::__private::FfiBuf {
                    match unsafe { ::boltffi::__private::rustfuture::rust_future_panic_message::<u32>(handle) } {
                        Some(message) => ::boltffi::__private::FfiBuf::wire_encode(&message),
                        None => ::boltffi::__private::FfiBuf::empty(),
                    }
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_async_function_4demo8name_len_cancel(
                    handle: ::boltffi::__private::RustFutureHandle
                ) {
                    unsafe { ::boltffi::__private::rustfuture::rust_future_cancel::<u32>(handle) }
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_async_function_4demo8name_len_free(
                    handle: ::boltffi::__private::RustFutureHandle
                ) {
                    unsafe { ::boltffi::__private::rustfuture::rust_future_free::<u32>(handle) }
                }
            }
            .to_string()
        );
    }

    #[test]
    fn async_borrowed_class_param_expansion_retains_required_handle() {
        let source = async_borrowed_class_param_contract(ParameterPassing::Ref);
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub async fn engine_id(engine: &Engine) -> u32 {
                7
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert!(tokens.to_string().contains(
            &quote! {
                pub unsafe extern "C" fn boltffi_function_4demo9engine_id(
                    engine: ::boltffi::__private::crossing::IntoRustRefParam<
                        Engine,
                        { <Engine as ::boltffi::__private::crossing::CrossesByRef<_>>::KIND }
                    >
                ) -> ::boltffi::__private::RustFutureHandle {
                    let __boltffi_engine_storage = unsafe {
                        <Engine as ::boltffi::__private::crossing::CrossesByRef<_>>::retain(engine)
                    };
                    let __boltffi_engine_storage = match __boltffi_engine_storage {
                        Ok(value) => value,
                        Err(rejected) => {
                            rejected.record(stringify!(engine));
                            return ::boltffi::__private::rustfuture::rust_future_invalid_arg::<u32>();
                        }
                    };
                    ::boltffi::__private::rustfuture::rust_future_new(async move {
                        self::engine_id(
                            <Engine as ::boltffi::__private::crossing::CrossesByRef<_>>::borrow_retained(
                                &__boltffi_engine_storage
                            )
                        )
                        .await
                    })
                }
            }
            .to_string()
        ));
    }

    #[test]
    fn async_borrowed_class_param_expansion_compiles() {
        for (name, target) in [
            ("native_async_borrowed_class_param", None),
            (
                "wasm_async_borrowed_class_param",
                Some("wasm32-unknown-unknown"),
            ),
        ] {
            let source = async_borrowed_class_param_contract(ParameterPassing::Ref);
            let syntax: ItemFn = syn::parse_quote! {
                pub async fn engine_id(engine: &Engine) -> u32 {
                    engine.id()
                }
            };
            let generated = match target {
                None => {
                    let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(
                        source.clone(),
                    ))
                    .expect("lowered bindings");
                    let expansion = Expansion::new(&lowered);
                    let class_tokens = expand_class(&source, &expansion, &source.classes[0])
                        .expect("expanded class");
                    let function_tokens = expand_function(&expansion, &source.functions[0], syntax)
                        .expect("expanded function");
                    quote! { #class_tokens #function_tokens }
                }
                Some(_) => {
                    let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(
                        source.clone(),
                    ))
                    .expect("lowered bindings");
                    let expansion = Expansion::new(&lowered);
                    let class_tokens = expand_class(&source, &expansion, &source.classes[0])
                        .expect("expanded class");
                    let function_tokens = expand_function(&expansion, &source.functions[0], syntax)
                        .expect("expanded function");
                    quote! { #class_tokens #function_tokens }
                }
            };
            let generated = quote! {
                pub struct Engine;

                impl Engine {
                    pub fn id(&self) -> u32 {
                        7
                    }
                }

                #generated
            };
            syn::parse2::<syn::File>(generated.clone())
                .expect("async borrowed class param expansion parses");
            match target {
                None => assert_generated_crate_checks(name, generated),
                Some(target) => assert_generated_crate_checks_target(name, target, generated),
            }
        }
    }

    #[test]
    fn async_mutably_borrowed_class_param_expansion_is_rejected() {
        let mut source = async_borrowed_class_param_contract(ParameterPassing::RefMut);
        source.classes[0].thread_safety = ClassThreadSafety::UnsafeSingleThreaded;
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub async fn engine_id(engine: &mut Engine) -> u32 {
                7
            }
        };

        let error = expand_function(&expansion, &source.functions[0], syntax)
            .expect_err("async exclusive class borrows must not be retained");

        assert_eq!(
            error.to_string(),
            "unsupported expansion: async reference parameter"
        );
    }

    #[test]
    fn async_borrowed_optional_class_param_expansion_is_rejected() {
        let source = async_borrowed_optional_class_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub async fn engine_id(engine: &Option<Engine>) -> u32 {
                7
            }
        };

        let error = expand_function(&expansion, &source.functions[0], syntax)
            .expect_err("nullable class borrows must not be retained");

        assert_eq!(
            error.to_string(),
            "unsupported expansion: async reference parameter"
        );
    }

    #[test]
    fn void_function_expansion_returns_void() {
        let source = void_source_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn ping() {}
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn ping() {}
                #[unsafe(no_mangle)]
                pub extern "C" fn boltffi_function_4demo4ping() {
                    self::ping();
                }
            }
            .to_string()
        );
    }

    #[test]
    fn direct_record_param_expansion_unpacks_passable_input() {
        let source = direct_record_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn norm(point: Point) -> f64 {
                point.x
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn norm(point: Point) -> f64 {
                    point.x
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_function_4demo4norm(
                    point: ::boltffi::__private::crossing::IntoRustParam<Point, { <Point as ::boltffi::__private::crossing::Crosses<_>>::KIND }>
                ) -> ::boltffi::__private::crossing::OutOfRustReturn<f64, { <f64 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let point = unsafe {
                        <Point as ::boltffi::__private::crossing::Crosses<_>>::receive_param(
                            point
                        )
                    };
                    let point = match point {
                        Ok(value) => value,
                        Err(rejected) => {
                            rejected.record(stringify!(point));
                            return < f64 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: rejected_return () ;
                        }
                    };
                    let __boltffi_result = self::norm(point);
                    <f64 as ::boltffi::__private::crossing::Crosses<_>>::send_return(
                        __boltffi_result
                    )
                }
            }
            .to_string()
        );
    }

    #[test]
    fn wasm_direct_record_param_expansion_reads_writer_pointer() {
        let source = direct_record_param_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn norm(point: Point) -> f64 {
                point.x
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn norm(point: Point) -> f64 {
                    point.x
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_function_4demo4norm(
                    point: ::boltffi::__private::crossing::IntoRustParam<Point, { <Point as ::boltffi::__private::crossing::Crosses<_>>::KIND }>
                ) -> ::boltffi::__private::crossing::OutOfRustReturn<f64, { <f64 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let point = unsafe {
                        <Point as ::boltffi::__private::crossing::Crosses<_>>::receive_param(
                            point
                        )
                    };
                    let point = match point {
                        Ok(value) => value,
                        Err(rejected) => {
                            rejected.record(stringify!(point));
                            return < f64 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: rejected_return () ;
                        }
                    };
                    let __boltffi_result = self::norm(point);
                    <f64 as ::boltffi::__private::crossing::Crosses<_>>::send_return(
                        __boltffi_result
                    )
                }
            }
            .to_string()
        );
    }

    #[test]
    fn mutable_direct_record_param_expansion_passes_mutable_local() {
        let source = mutable_direct_record_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn shift(point: &mut Point) -> f64 {
                point.x += 1.0;
                point.x
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn shift(point: &mut Point) -> f64 {
                    point.x += 1.0;
                    point.x
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_function_4demo5shift(
                    point: ::boltffi::__private::crossing::IntoRustMutParam<Point, { <Point as ::boltffi::__private::crossing::CrossesByMut<_>>::KIND }>
                ) -> ::boltffi::__private::crossing::OutOfRustReturn<f64, { <f64 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let __boltffi_point_storage = unsafe {
                        <Point as ::boltffi::__private::crossing::CrossesByMut<_>>::hold(point)
                    };
                    let mut __boltffi_point_storage = match __boltffi_point_storage {
                        Ok(value) => value,
                        Err(rejected) => {
                            rejected.record(stringify!(point));
                            return < f64 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: rejected_return () ;
                        }
                    };
                    let __boltffi_result = self::shift(<Point as ::boltffi::__private::crossing::CrossesByMut<_>>::borrow_mut(&mut __boltffi_point_storage));
                    unsafe {
                        <Point as ::boltffi::__private::crossing::CrossesByMut<_>>::write_back(
                            __boltffi_point_storage,
                            point
                        )
                    };
                    <f64 as ::boltffi::__private::crossing::Crosses<_>>::send_return(
                        __boltffi_result
                    )
                }
            }
            .to_string()
        );
    }

    #[test]
    fn wasm_mutable_direct_record_param_expansion_writes_mutated_value_back() {
        let source = mutable_direct_record_param_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn shift(point: &mut Point) -> f64 {
                point.x += 1.0;
                point.x
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn shift(point: &mut Point) -> f64 {
                    point.x += 1.0;
                    point.x
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_function_4demo5shift(
                    point: ::boltffi::__private::crossing::IntoRustMutParam<Point, { <Point as ::boltffi::__private::crossing::CrossesByMut<_>>::KIND }>
                ) -> ::boltffi::__private::crossing::OutOfRustReturn<f64, { <f64 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let __boltffi_point_storage = unsafe {
                        <Point as ::boltffi::__private::crossing::CrossesByMut<_>>::hold(point)
                    };
                    let mut __boltffi_point_storage = match __boltffi_point_storage {
                        Ok(value) => value,
                        Err(rejected) => {
                            rejected.record(stringify!(point));
                            return < f64 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: rejected_return () ;
                        }
                    };
                    let __boltffi_result = self::shift(<Point as ::boltffi::__private::crossing::CrossesByMut<_>>::borrow_mut(&mut __boltffi_point_storage));
                    unsafe {
                        <Point as ::boltffi::__private::crossing::CrossesByMut<_>>::write_back(
                            __boltffi_point_storage,
                            point
                        )
                    };
                    <f64 as ::boltffi::__private::crossing::Crosses<_>>::send_return(
                        __boltffi_result
                    )
                }
            }
            .to_string()
        );
    }

    #[test]
    fn native_mutable_primitive_param_expansion_writes_back_through_one_pointer() {
        let source = mutable_direct_primitive_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn bump(count: &mut i32) {
                *count += 1;
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn bump(count: &mut i32) {
                    *count += 1;
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_function_4demo4bump(count: ::boltffi::__private::crossing::IntoRustMutParam<i32, { <i32 as ::boltffi::__private::crossing::CrossesByMut<_>>::KIND }>) -> ::boltffi::__private::FfiStatus {
                    let __boltffi_count_storage = unsafe {
                        <i32 as ::boltffi::__private::crossing::CrossesByMut<_>>::hold(count)
                    };
                    let mut __boltffi_count_storage = match __boltffi_count_storage {
                        Ok(value) => value, Err(rejected) => {
                            rejected.record(stringify!(count));
                            return ::boltffi::__private::FfiStatus::INVALID_ARG;
                        }
                    };
                    self::bump(<i32 as ::boltffi::__private::crossing::CrossesByMut<_>>::borrow_mut(&mut __boltffi_count_storage));
                    unsafe {
                        <i32 as ::boltffi::__private::crossing::CrossesByMut<_>>::write_back(__boltffi_count_storage, count)
                    };
                    ::boltffi::__private::FfiStatus::OK
                }
            }
            .to_string()
        );
    }

    #[test]
    fn native_string_param_expansion_decodes_owned_string() {
        let source = string_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn name_len(name: String) -> u32 {
                name.len() as u32
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn name_len(name: String) -> u32 {
                    name.len() as u32
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_function_4demo8name_len(
                    name: ::boltffi::__private::crossing::IntoRustParam<String, { <String as ::boltffi::__private::crossing::Crosses<_>>::KIND }>
                ) -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let name = unsafe {
                        <String as ::boltffi::__private::crossing::Crosses<_>>::receive_param(
                            name
                        )
                    };
                    let name = match name {
                        Ok(value) => value,
                        Err(rejected) => {
                            rejected.record(stringify!(name));
                            return < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: rejected_return () ;
                        }
                    };
                    let __boltffi_result = self::name_len(name);
                    <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(
                        __boltffi_result
                    )
                }
            }
            .to_string()
        );
    }

    #[test]
    fn native_borrowed_string_param_expansion_decodes_str_ref() {
        let source = borrowed_string_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn name_len(name: &str) -> u32 {
                name.len() as u32
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn name_len(name: &str) -> u32 {
                    name.len() as u32
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_function_4demo8name_len(
                    name: ::boltffi::__private::crossing::IntoRustRefParam<str, { <str as ::boltffi::__private::crossing::CrossesByRef<_>>::KIND }>
                ) -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let __boltffi_name_storage = unsafe {
                        <str as ::boltffi::__private::crossing::CrossesByRef<_>>::hold(name)
                    };
                    let __boltffi_name_storage = match __boltffi_name_storage {
                        Ok(value) => value,
                        Err(rejected) => {
                            rejected.record(stringify!(name));
                            return < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: rejected_return () ;
                        }
                    };
                    let __boltffi_result = self::name_len(<str as ::boltffi::__private::crossing::CrossesByRef<_>>::borrow(&__boltffi_name_storage));
                    <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(
                        __boltffi_result
                    )
                }
            }
            .to_string()
        );
    }

    #[test]
    fn native_mutable_str_param_expansion_reads_and_replaces_one_writeback() {
        let source = mutable_string_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn rewrite(name: &mut str) -> u32 {
                name.len() as u32
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn rewrite(name: &mut str) -> u32 {
                    name.len() as u32
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_function_4demo7rewrite(name: ::boltffi::__private::crossing::IntoRustMutParam<str, { <str as ::boltffi::__private::crossing::CrossesByMut<_>>::KIND }>) -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let __boltffi_name_storage = unsafe {
                        <str as ::boltffi::__private::crossing::CrossesByMut<_>>::hold(name)
                    };
                    let mut __boltffi_name_storage = match __boltffi_name_storage {
                        Ok(value) => value, Err(rejected) => {
                            rejected.record(stringify!(name));
                            return<u32 as ::boltffi::__private::crossing::Crosses<_>>::rejected_return();
                        }
                    };
                    let __boltffi_result = self::rewrite(<str as ::boltffi::__private::crossing::CrossesByMut<_>>::borrow_mut(&mut __boltffi_name_storage));
                    unsafe {
                        <str as ::boltffi::__private::crossing::CrossesByMut<_>>::write_back(__boltffi_name_storage, name)
                    };
                    <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(__boltffi_result)
                }
            }
            .to_string()
        );
    }

    #[test]
    fn wasm_bytes_param_crosses_in_the_slot_native_uses() {
        let source = bytes_param_contract();
        let syntax: ItemFn = syn::parse_quote! {
            pub fn bytes_len(bytes: Vec<u8>) -> u32 {
                bytes.len() as u32
            }
        };

        assert_wasm_expansion_matches_native(&source, syntax);
    }

    #[test]
    fn wasm_borrowed_bytes_param_crosses_in_the_slot_native_uses() {
        let source = borrowed_bytes_param_contract();
        let syntax: ItemFn = syn::parse_quote! {
            pub fn bytes_sum(bytes: &[u8]) -> u32 {
                bytes.iter().map(|byte| u32::from(*byte)).sum()
            }
        };

        assert_wasm_expansion_matches_native(&source, syntax);
    }

    #[test]
    fn wasm_borrowed_byte_vec_param_keeps_decoding_into_owned_storage() {
        let source = borrowed_byte_vec_param_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn vec_sum(bytes: &Vec<u8>) -> u32 {
                bytes.len() as u32
            }
        };

        let tokens = expand_function(&expansion, &source.functions[0], syntax)
            .expect("expanded function")
            .to_string();

        assert!(
            tokens.contains(
                "< Vec < u8 > as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: hold (bytes)"
            ),
            "{tokens}"
        );
        assert!(
            tokens.contains(
                "self :: vec_sum (< Vec < u8 > as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: borrow (& __boltffi_bytes_storage))"
            ),
            "{tokens}"
        );
    }

    #[test]
    fn wasm_two_borrowed_bytes_params_each_borrow_their_own_payload() {
        let source = two_borrowed_bytes_params_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn both_sum(left: &[u8], right: &[u8]) -> u32 {
                (left.len() + right.len()) as u32
            }
        };

        let tokens = expand_function(&expansion, &source.functions[0], syntax)
            .expect("expanded function")
            .to_string();

        assert!(
            tokens.contains(
                "< [u8] as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: hold (left)"
            ),
            "{tokens}"
        );
        assert!(
            tokens.contains(
                "< [u8] as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: hold (right)"
            ),
            "{tokens}"
        );
        assert!(
            tokens
                .contains("left : :: boltffi :: __private :: crossing :: IntoRustRefParam < [u8]"),
            "{tokens}"
        );
        assert!(
            tokens
                .contains("right : :: boltffi :: __private :: crossing :: IntoRustRefParam < [u8]"),
            "{tokens}"
        );
    }

    #[test]
    fn wasm_mutable_bytes_param_crosses_in_the_slot_native_uses() {
        let source = mutable_bytes_param_contract();
        let syntax: ItemFn = syn::parse_quote! {
            pub fn fill(bytes: &mut [u8]) -> u32 {
                bytes.len() as u32
            }
        };

        assert_wasm_expansion_matches_native(&source, syntax);
    }

    #[test]
    fn native_option_i32_param_expansion_receives_one_option_slot() {
        let source = option_i32_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn set_count(count: Option<i32>) {}
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn set_count(count: Option<i32>) {
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_function_4demo9set_count(count: ::boltffi::__private::crossing::IntoRustParam<Option<i32>, { <Option<i32> as ::boltffi::__private::crossing::Crosses<_>>::KIND }>) -> ::boltffi::__private::FfiStatus {
                    let count = unsafe {
                        <Option<i32> as ::boltffi::__private::crossing::Crosses<_>>::receive_param(count)
                    };
                    let count = match count {
                        Ok(value) => value, Err(rejected) => {
                            rejected.record(stringify!(count));
                            return ::boltffi::__private::FfiStatus::INVALID_ARG;
                        }
                    };
                    self::set_count(count);
                    ::boltffi::__private::FfiStatus::OK
                }
            }
            .to_string()
        );
    }

    #[test]
    fn native_encoded_record_param_expansion_returns_on_decode_failure() {
        let source = encoded_record_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn name_score(profile: Profile) -> u32 {
                profile.name.len() as u32
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn name_score(profile: Profile) -> u32 {
                    profile.name.len() as u32
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_function_4demo10name_score(
                    profile: ::boltffi::__private::crossing::IntoRustParam<Profile, { <Profile as ::boltffi::__private::crossing::Crosses<_>>::KIND }>
                ) -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let profile = unsafe {
                        <Profile as ::boltffi::__private::crossing::Crosses<_>>::receive_param(
                            profile
                        )
                    };
                    let profile = match profile {
                        Ok(value) => value,
                        Err(rejected) => {
                            rejected.record(stringify!(profile));
                            return < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: rejected_return () ;
                        }
                    };
                    let __boltffi_result = self::name_score(profile);
                    <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(
                        __boltffi_result
                    )
                }
            }
            .to_string()
        );
    }

    #[test]
    fn native_mutable_encoded_record_param_expansion_reads_and_replaces_one_writeback() {
        let source = mutable_encoded_record_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn rename(profile: &mut Profile) -> u32 {
                profile.name.len() as u32
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn rename(profile: &mut Profile) -> u32 {
                    profile.name.len() as u32
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_function_4demo6rename(profile: ::boltffi::__private::crossing::IntoRustMutParam<Profile, { <Profile as ::boltffi::__private::crossing::CrossesByMut<_>>::KIND }>) -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let __boltffi_profile_storage = unsafe {
                        <Profile as ::boltffi::__private::crossing::CrossesByMut<_>>::hold(profile)
                    };
                    let mut __boltffi_profile_storage = match __boltffi_profile_storage {
                        Ok(value) => value, Err(rejected) => {
                            rejected.record(stringify!(profile));
                            return<u32 as ::boltffi::__private::crossing::Crosses<_>>::rejected_return();
                        }
                    };
                    let __boltffi_result = self::rename(<Profile as ::boltffi::__private::crossing::CrossesByMut<_>>::borrow_mut(&mut __boltffi_profile_storage));
                    unsafe {
                        <Profile as ::boltffi::__private::crossing::CrossesByMut<_>>::write_back(__boltffi_profile_storage, profile)
                    };
                    <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(__boltffi_result)
                }
            }
            .to_string()
        );
    }

    #[test]
    fn native_class_param_expansion_consumes_required_handle_and_returns_nullable_handle() {
        let source = class_param_nullable_return_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn open(engine: Engine) -> Option<Engine> {
                Some(engine)
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn open(engine: Engine) -> Option<Engine> {
                    Some(engine)
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_function_4demo4open(
                    engine: ::boltffi::__private::crossing::IntoRustParam<Engine, { <Engine as ::boltffi::__private::crossing::Crosses<_>>::KIND }>
                ) -> ::boltffi::__private::crossing::OutOfRustReturn<Option<Engine>, { <Option<Engine> as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let engine = unsafe {
                        <Engine as ::boltffi::__private::crossing::Crosses<_>>::receive_param(
                            engine
                        )
                    };
                    let engine = match engine {
                        Ok(value) => value,
                        Err(rejected) => {
                            rejected.record(stringify!(engine));
                            return <Option<Engine> as ::boltffi::__private::crossing::Crosses<_>>::rejected_return();
                        }
                    };
                    let __boltffi_result = self::open(engine);
                    <Option<Engine> as ::boltffi::__private::crossing::Crosses<_>>::send_return(
                        __boltffi_result
                    )
                }
            }
            .to_string()
        );
    }

    #[test]
    fn wasm_owned_class_param_expansion_compiles() {
        let source = class_param_nullable_return_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn open(engine: Engine) -> Option<Engine> {
                Some(engine)
            }
        };
        let class = expand_class(&source, &expansion, &source.classes[0]).expect("expanded class");
        let function =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_generated_crate_checks_target(
            "wasm_owned_class_param",
            "wasm32-unknown-unknown",
            quote! {
                pub struct Engine;
                #class
                #function
            },
        );
    }

    #[test]
    fn native_class_expansion_emits_release_function() {
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.classes.push(engine_class());
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens = expand_class(&source, &expansion, &source.classes[0]).expect("expanded class");

        syn::parse2::<syn::File>(quote! {
            pub struct Engine;

            #tokens
        })
        .expect("class release expansion parses");
        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_release_class_4demo6Engine"));
        assert!(rendered.contains("handle : u64"));
        assert!(rendered.contains("if handle != 0"));
        assert!(rendered.contains(
            ":: boltffi :: __private :: Instance :: < Engine > :: release (handle as usize as * mut :: boltffi :: __private :: Instance :: < Engine >)"
        ));
    }

    #[test]
    fn native_class_stream_expansion_emits_direct_batch_protocol() {
        let source = engine_stream_contract(stream("values", TypeExpr::Primitive(Primitive::I32)));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let class_tokens =
            expand_class(&source, &expansion, &source.classes[0]).expect("expanded class");
        let stream_tokens = expand_stream(&expansion, &source.streams[0], &source.classes[0])
            .expect("expanded stream");

        let generated = quote! {
            use std::sync::Arc;
            use boltffi::{EventSubscription, StreamProducer};

            pub struct Engine {
                producer: StreamProducer<i32>,
            }

            impl Engine {
                pub fn values(&self) -> Arc<EventSubscription<i32>> {
                    self.producer.subscribe()
                }
            }

            #class_tokens
            #stream_tokens
        };
        syn::parse2::<syn::File>(generated.clone()).expect("stream expansion parses");
        assert_generated_crate_checks("native_direct_stream", generated);
        let rendered = stream_tokens.to_string();
        assert!(rendered.contains("fn boltffi_stream_4demo6Engine6values_subscribe"));
        assert!(rendered.contains("fn boltffi_stream_4demo6Engine6values_pop_batch"));
        assert!(rendered.contains(") -> u64"));
        assert!(rendered.contains("subscription_handle : u64"));
        assert!(
            rendered.contains("callback : :: boltffi :: __private :: StreamContinuationCallback")
        );
        assert!(rendered.contains("subscription . poll (callback_data , callback)"));
        assert!(rendered.contains("Arc :: from_raw"));
        assert!(rendered.contains(
            "request : :: boltffi :: __private :: crossing :: BatchRequest < i32 , { < i32 as :: boltffi :: __private :: crossing :: CrossesInStream < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "< i32 as :: boltffi :: __private :: crossing :: CrossesInStream < _ >> :: pop_batch (subscription , request)"
        ));
    }

    #[test]
    fn native_class_stream_expansion_emits_direct_record_batch_protocol() {
        let source = point_stream_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let record_tokens =
            expand_record(&source, &expansion, &source.records[0]).expect("expanded record");
        let class_tokens =
            expand_class(&source, &expansion, &source.classes[0]).expect("expanded class");
        let stream_tokens = expand_stream(&expansion, &source.streams[0], &source.classes[0])
            .expect("expanded stream");

        let generated = quote! {
            use std::sync::Arc;
            use boltffi::{EventSubscription, StreamProducer};

            #[repr(C)]
            #[derive(Clone, Copy)]
            pub struct Point {
                pub x: f64,
            }

            pub struct Engine {
                producer: StreamProducer<Point>,
            }

            impl Engine {
                pub fn points(&self) -> Arc<EventSubscription<Point>> {
                    self.producer.subscribe()
                }
            }

            #record_tokens
            #class_tokens
            #stream_tokens
        };
        syn::parse2::<syn::File>(generated.clone()).expect("direct record stream expansion parses");
        assert_generated_crate_checks("native_direct_record_stream", generated);
        let rendered = stream_tokens.to_string();
        assert!(rendered.contains("subscription_handle : u64"));
        assert!(rendered.contains(
            "request : :: boltffi :: __private :: crossing :: BatchRequest < Point , { < Point as :: boltffi :: __private :: crossing :: CrossesInStream < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "< Point as :: boltffi :: __private :: crossing :: CrossesInStream < _ >> :: pop_batch (subscription , request)"
        ));
    }

    #[test]
    fn native_class_stream_expansion_packs_direct_enum_items() {
        let source = status_stream_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let enum_tokens =
            expand_enumeration(&source, &expansion, &source.enums[0]).expect("expanded enum");
        let class_tokens =
            expand_class(&source, &expansion, &source.classes[0]).expect("expanded class");
        let stream_tokens = expand_stream(&expansion, &source.streams[0], &source.classes[0])
            .expect("expanded stream");

        let generated = quote! {
            use std::sync::Arc;
            use boltffi::{EventSubscription, StreamProducer};

            #[repr(i32)]
            #[derive(Clone, Copy)]
            pub enum Status {
                Ready = 0,
                Failed = 1,
            }

            pub struct Engine {
                producer: StreamProducer<Status>,
            }

            impl Engine {
                pub fn statuses(&self) -> Arc<EventSubscription<Status>> {
                    self.producer.subscribe()
                }
            }

            #enum_tokens
            #class_tokens
            #stream_tokens
        };
        syn::parse2::<syn::File>(generated.clone()).expect("direct enum stream expansion parses");
        assert_generated_crate_checks("native_direct_enum_stream", generated);
        let rendered = stream_tokens.to_string();
        assert!(rendered.contains(
            "request : :: boltffi :: __private :: crossing :: BatchRequest < Status , { < Status as :: boltffi :: __private :: crossing :: CrossesInStream < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "< Status as :: boltffi :: __private :: crossing :: CrossesInStream < _ >> :: pop_batch (subscription , request)"
        ));
    }

    #[test]
    fn native_class_stream_expansion_emits_encoded_batch_protocol() {
        let source = profile_stream_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let record_tokens =
            expand_record(&source, &expansion, &source.records[0]).expect("expanded record");
        let class_tokens =
            expand_class(&source, &expansion, &source.classes[0]).expect("expanded class");
        let stream_tokens = expand_stream(&expansion, &source.streams[0], &source.classes[0])
            .expect("expanded stream");

        let generated = quote! {
            use std::sync::Arc;
            use boltffi::{EventSubscription, StreamProducer};

            #[derive(Clone)]
            pub struct Profile {
                pub name: String,
            }

            pub struct Engine {
                producer: StreamProducer<Profile>,
            }

            impl Engine {
                pub fn profiles(&self) -> Arc<EventSubscription<Profile>> {
                    self.producer.subscribe()
                }
            }

            #record_tokens
            #class_tokens
            #stream_tokens
        };
        syn::parse2::<syn::File>(generated.clone()).expect("encoded stream expansion parses");
        assert_generated_crate_checks("native_encoded_stream", generated);
        let rendered = stream_tokens.to_string();
        assert!(rendered.contains(
            "request : :: boltffi :: __private :: crossing :: BatchRequest < Profile , { < Profile as :: boltffi :: __private :: crossing :: CrossesInStream < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "< Profile as :: boltffi :: __private :: crossing :: CrossesInStream < _ >> :: pop_batch (subscription , request)"
        ));
    }

    #[test]
    fn native_class_stream_expansion_uses_owned_storage_for_str_items() {
        let source = engine_stream_contract(stream("lines", TypeExpr::Str));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let class_tokens =
            expand_class(&source, &expansion, &source.classes[0]).expect("expanded class");
        let stream_tokens = expand_stream(&expansion, &source.streams[0], &source.classes[0])
            .expect("expanded stream");

        let generated = quote! {
            use std::sync::Arc;
            use boltffi::{EventSubscription, StreamProducer};

            pub struct Engine {
                producer: StreamProducer<String>,
            }

            impl Engine {
                pub fn lines(&self) -> Arc<EventSubscription<String>> {
                    self.producer.subscribe()
                }
            }

            #class_tokens
            #stream_tokens
        };
        syn::parse2::<syn::File>(generated.clone()).expect("str stream expansion parses");
        assert_generated_crate_checks("native_str_stream", generated);
        let rendered = stream_tokens.to_string();
        assert!(rendered.contains("EventSubscription < String >"));
    }

    #[test]
    fn native_class_stream_expansion_uses_owned_storage_for_slice_items() {
        let source = engine_stream_contract(stream(
            "byte_chunks",
            TypeExpr::slice(TypeExpr::Primitive(Primitive::U8)),
        ));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let class_tokens =
            expand_class(&source, &expansion, &source.classes[0]).expect("expanded class");
        let stream_tokens = expand_stream(&expansion, &source.streams[0], &source.classes[0])
            .expect("expanded stream");

        let generated = quote! {
            use std::sync::Arc;
            use boltffi::{EventSubscription, StreamProducer};

            pub struct Engine {
                producer: StreamProducer<Vec<u8>>,
            }

            impl Engine {
                pub fn byte_chunks(&self) -> Arc<EventSubscription<Vec<u8>>> {
                    self.producer.subscribe()
                }
            }

            #class_tokens
            #stream_tokens
        };
        syn::parse2::<syn::File>(generated.clone()).expect("slice stream expansion parses");
        assert_generated_crate_checks("native_slice_stream", generated);
        let rendered = stream_tokens.to_string();
        assert!(rendered.contains("EventSubscription < Vec < u8 > >"));
    }

    #[test]
    fn native_class_stream_expansion_emits_tuple_batches() {
        let source = engine_stream_contract(stream(
            "points",
            TypeExpr::tuple(vec![TypeExpr::Primitive(Primitive::I32), TypeExpr::String]),
        ));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let class_tokens =
            expand_class(&source, &expansion, &source.classes[0]).expect("expanded class");
        let stream_tokens = expand_stream(&expansion, &source.streams[0], &source.classes[0])
            .expect("expanded stream");

        let generated = quote! {
            use std::sync::Arc;
            use boltffi::{EventSubscription, StreamProducer};

            pub struct Engine {
                producer: StreamProducer<(i32, String)>,
            }

            impl Engine {
                pub fn points(&self) -> Arc<EventSubscription<(i32, String)>> {
                    self.producer.subscribe()
                }
            }

            #class_tokens
            #stream_tokens
        };
        syn::parse2::<syn::File>(generated.clone()).expect("tuple stream expansion parses");
        assert_generated_crate_checks("native_tuple_stream", generated);
        let rendered = stream_tokens.to_string();
        assert!(rendered.contains(
            "request : :: boltffi :: __private :: crossing :: BatchRequest < (i32 , String) , { < (i32 , String) as :: boltffi :: __private :: crossing :: CrossesInStream < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "< (i32 , String) as :: boltffi :: __private :: crossing :: CrossesInStream < _ >> :: pop_batch (subscription , request)"
        ));
    }

    #[test]
    fn native_class_stream_expansion_emits_map_batches() {
        let source = engine_stream_contract(stream(
            "counts",
            TypeExpr::hash_map(TypeExpr::String, TypeExpr::Primitive(Primitive::U32)),
        ));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let class_tokens =
            expand_class(&source, &expansion, &source.classes[0]).expect("expanded class");
        let stream_tokens = expand_stream(&expansion, &source.streams[0], &source.classes[0])
            .expect("expanded stream");

        let generated = quote! {
            use std::collections::HashMap;
            use std::sync::Arc;
            use boltffi::{EventSubscription, StreamProducer};

            pub struct Engine {
                producer: StreamProducer<HashMap<String, u32>>,
            }

            impl Engine {
                pub fn counts(&self) -> Arc<EventSubscription<HashMap<String, u32>>> {
                    self.producer.subscribe()
                }
            }

            #class_tokens
            #stream_tokens
        };
        syn::parse2::<syn::File>(generated.clone()).expect("map stream expansion parses");
        assert_generated_crate_checks("native_map_stream", generated);
        let rendered = stream_tokens.to_string();
        assert!(rendered.contains("CrossesInStream < _ >> :: pop_batch (subscription , request)"));
    }

    #[test]
    fn native_class_stream_encodes_custom_items_through_their_codec() {
        let source = timestamp_stream_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let class_tokens =
            expand_class(&source, &expansion, &source.classes[0]).expect("expanded class");
        let stream_tokens = expand_stream(&expansion, &source.streams[0], &source.classes[0])
            .expect("expanded stream");

        let rendered = stream_tokens.to_string();
        assert!(!rendered.contains("timestamp_into_ffi"));
        let registration = timestamp_registration();
        assert_generated_crate_checks(
            "native_custom_stream",
            quote! {
                use std::sync::Arc;
                use boltffi::{EventSubscription, StreamProducer};

                #[derive(Clone)]
                pub struct Timestamp(i64);

                pub fn timestamp_into_ffi(value: &Timestamp) -> i64 {
                    value.0
                }

                pub fn timestamp_try_from_ffi(value: i64) -> Result<Timestamp, ()> {
                    Ok(Timestamp(value))
                }

                pub struct Engine {
                    producer: StreamProducer<Timestamp>,
                }

                impl Engine {
                    pub fn timestamps(&self) -> Arc<EventSubscription<Timestamp>> {
                        self.producer.subscribe()
                    }
                }

                #registration
                #class_tokens
                #stream_tokens
            },
        );
    }

    #[test]
    fn native_class_stream_encodes_custom_tuple_items_through_their_codec() {
        let mut source = engine_stream_contract(stream(
            "events",
            TypeExpr::tuple(vec![
                custom_timestamp(),
                TypeExpr::Primitive(Primitive::I32),
            ]),
        ));
        source.customs.push(timestamp_custom_def());
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let class_tokens =
            expand_class(&source, &expansion, &source.classes[0]).expect("expanded class");
        let stream_tokens = expand_stream(&expansion, &source.streams[0], &source.classes[0])
            .expect("expanded stream");

        let rendered = stream_tokens.to_string();
        assert!(!rendered.contains("timestamp_into_ffi"));
        let registration = timestamp_registration();
        assert_generated_crate_checks(
            "native_custom_tuple_stream",
            quote! {
                use std::sync::Arc;
                use boltffi::{EventSubscription, StreamProducer};

                #[derive(Clone)]
                pub struct Timestamp(i64);

                pub fn timestamp_into_ffi(value: &Timestamp) -> i64 {
                    value.0
                }

                pub fn timestamp_try_from_ffi(value: i64) -> Result<Timestamp, ()> {
                    Ok(Timestamp(value))
                }

                pub struct Engine {
                    producer: StreamProducer<(Timestamp, i32)>,
                }

                impl Engine {
                    pub fn events(&self) -> Arc<EventSubscription<(Timestamp, i32)>> {
                        self.producer.subscribe()
                    }
                }

                #registration
                #class_tokens
                #stream_tokens
            },
        );
    }

    #[test]
    fn native_class_stream_encodes_custom_map_items_through_their_codec() {
        let mut source = engine_stream_contract(stream(
            "timeline",
            TypeExpr::hash_map(TypeExpr::String, custom_timestamp()),
        ));
        source.customs.push(timestamp_custom_def());
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let class_tokens =
            expand_class(&source, &expansion, &source.classes[0]).expect("expanded class");
        let stream_tokens = expand_stream(&expansion, &source.streams[0], &source.classes[0])
            .expect("expanded stream");

        let rendered = stream_tokens.to_string();
        assert!(!rendered.contains("timestamp_into_ffi"));
        let registration = timestamp_registration();
        assert_generated_crate_checks(
            "native_custom_map_stream",
            quote! {
                use std::collections::HashMap;
                use std::sync::Arc;
                use boltffi::{EventSubscription, StreamProducer};

                #[derive(Clone)]
                pub struct Timestamp(i64);

                pub fn timestamp_into_ffi(value: &Timestamp) -> i64 {
                    value.0
                }

                pub fn timestamp_try_from_ffi(value: i64) -> Result<Timestamp, ()> {
                    Ok(Timestamp(value))
                }

                pub struct Engine {
                    producer: StreamProducer<HashMap<String, Timestamp>>,
                }

                impl Engine {
                    pub fn timeline(&self) -> Arc<EventSubscription<HashMap<String, Timestamp>>> {
                        self.producer.subscribe()
                    }
                }

                #registration
                #class_tokens
                #stream_tokens
            },
        );
    }

    #[test]
    fn wasm_class_stream_expansion_returns_encoded_batches_by_value() {
        let source = profile_stream_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let record_tokens =
            expand_record(&source, &expansion, &source.records[0]).expect("expanded record");
        let class_tokens =
            expand_class(&source, &expansion, &source.classes[0]).expect("expanded class");
        let stream_tokens = expand_stream(&expansion, &source.streams[0], &source.classes[0])
            .expect("expanded stream");

        let generated = quote! {
            use std::sync::Arc;
            use boltffi::{EventSubscription, StreamProducer};

            #[derive(Clone)]
            pub struct Profile {
                pub name: String,
            }

            pub struct Engine {
                producer: StreamProducer<Profile>,
            }

            impl Engine {
                pub fn profiles(&self) -> Arc<EventSubscription<Profile>> {
                    self.producer.subscribe()
                }
            }

            #record_tokens
            #class_tokens
            #stream_tokens
        };
        syn::parse2::<syn::File>(generated.clone()).expect("wasm stream expansion parses");
        assert_generated_crate_checks_target(
            "wasm_encoded_stream",
            "wasm32-unknown-unknown",
            generated,
        );
        let rendered = stream_tokens.to_string();
        assert!(rendered.contains("fn boltffi_stream_4demo6Engine8profiles_pop_batch"));
        assert!(rendered.contains("fn boltffi_stream_4demo6Engine8profiles_subscribe"));
        assert!(rendered.contains(
            "fn boltffi_stream_4demo6Engine8profiles_poll (subscription_handle : u32 ,)"
        ));
        assert!(rendered.contains("subscription . poll_wasm (subscription_handle)"));
        assert!(!rendered.contains("StreamContinuationCallback"));
        assert!(rendered.contains(") -> u32"));
        assert!(rendered.contains("subscription_handle : u32"));
        assert!(!rendered.contains("into_packed ()"));
        assert!(rendered.contains(
            "request : :: boltffi :: __private :: crossing :: BatchRequest < Profile , { < Profile as :: boltffi :: __private :: crossing :: CrossesInStream < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "< Profile as :: boltffi :: __private :: crossing :: CrossesInStream < _ >> :: pop_batch (subscription , request)"
        ));
    }

    #[test]
    fn native_class_expansion_emits_initializer_and_static_method_wrappers() {
        let initializer = record_method(
            "new",
            Receiver::None,
            vec![parameter("seed", TypeExpr::Primitive(Primitive::U64))],
            ReturnDef::value(TypeExpr::SelfType),
        );
        let static_method = record_method(
            "count",
            Receiver::None,
            Vec::new(),
            ReturnDef::value(TypeExpr::Primitive(Primitive::U32)),
        );
        let mut class = engine_class_with_method(initializer);
        class.methods.push(static_method);
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.classes.push(class);
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens = expand_class(&source, &expansion, &source.classes[0]).expect("expanded class");

        syn::parse2::<syn::File>(quote! {
            pub struct Engine;

            impl Engine {
                pub fn new(seed: u64) -> Self {
                    Self
                }

                pub fn count() -> u32 {
                    1
                }
            }

            #tokens
        })
        .expect("class static exports parse");
        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_init_class_4demo6Engine3new"));
        assert!(rendered.contains("Engine :: new (seed)"));
        assert!(rendered.contains("fn boltffi_method_class_4demo6Engine5count"));
        assert!(rendered.contains("Engine :: count ()"));
        assert!(rendered.contains("trait BoltFFIThreadSafe : Send + Sync"));
        assert!(!rendered.contains("fn boltffi_init_class_demo_engine_count"));
    }

    #[test]
    fn native_class_expansion_emits_instance_method_wrapper() {
        let method = record_method("start", Receiver::Shared, Vec::new(), ReturnDef::Void);
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.classes.push(engine_class_with_method(method));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens = expand_class(&source, &expansion, &source.classes[0]).expect("expanded class");

        syn::parse2::<syn::File>(quote! {
            pub struct Engine;

            impl Engine {
                pub fn start(&self) {}
            }

            #tokens
        })
        .expect("class instance method expansion parses");
        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_method_class_4demo6Engine5start"));
        assert!(rendered.contains(
            "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustRefParam < Engine , { < Engine as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "< Engine as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: hold (__boltffi_receiver)"
        ));
        assert!(rendered.contains("rejected . record (stringify ! (__boltffi_receiver))"));
        assert!(rendered.contains(":: borrow (& ____boltffi_boltffi_receiver_storage) . start ()"));
        assert!(rendered.contains("trait BoltFFIThreadSafe : Send + Sync"));
        assert!(rendered.contains("_assert :: < Engine > ()"));
    }

    #[test]
    fn native_single_threaded_class_expansion_omits_thread_safety_assertion() {
        let method = record_method("start", Receiver::Mutable, Vec::new(), ReturnDef::Void);
        let mut class = engine_class_with_method(method);
        class.thread_safety = ClassThreadSafety::UnsafeSingleThreaded;
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.classes.push(class);
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens = expand_class(&source, &expansion, &source.classes[0]).expect("expanded class");

        syn::parse2::<syn::File>(quote! {
            pub struct Engine;

            impl Engine {
                pub fn start(&mut self) {}
            }

            #tokens
        })
        .expect("single-threaded class instance method expansion parses");
        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_method_class_4demo6Engine5start"));
        assert!(!rendered.contains("BoltFFIThreadSafe"));
    }

    #[test]
    fn native_class_method_returning_self_renders_concrete_class_type() {
        let method = record_method(
            "clone_engine",
            Receiver::Shared,
            Vec::new(),
            ReturnDef::value(TypeExpr::SelfType),
        );
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.classes.push(engine_class_with_method(method));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens = expand_class(&source, &expansion, &source.classes[0]).expect("expanded class");

        syn::parse2::<syn::File>(quote! {
            pub struct Engine;

            impl Engine {
                pub fn clone_engine(&self) -> Self {
                    Self
                }
            }

            #tokens
        })
        .expect("class self-returning method expansion parses");
        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_method_class_4demo6Engine12clone_engine"));
        assert!(rendered.contains(
            "< Engine as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_result)"
        ));
        assert!(!rendered.contains("< Self as"));
    }

    #[test]
    fn native_class_expansion_emits_async_instance_method_wrapper() {
        let mut method = record_method(
            "compute",
            Receiver::Shared,
            Vec::new(),
            ReturnDef::value(TypeExpr::Primitive(Primitive::U32)),
        );
        method.execution = ExecutionKind::Async;
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.classes.push(engine_class_with_method(method));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens = expand_class(&source, &expansion, &source.classes[0]).expect("expanded class");

        let generated = quote! {
            pub struct Engine;

            impl Engine {
                pub async fn compute(&self) -> u32 {
                    7
                }
            }

            #tokens
        };
        syn::parse2::<syn::File>(generated.clone()).expect("class async method expansion parses");
        assert_generated_crate_checks("native_class_async_method", generated);
        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_method_class_4demo6Engine7compute"));
        assert!(rendered.contains("fn boltffi_async_method_class_4demo6Engine7compute_poll"));
        assert!(rendered.contains("rust_future_new (async move"));
        assert!(rendered.contains(
            "let ____boltffi_boltffi_receiver_storage = unsafe { < Engine as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: retain (__boltffi_receiver) } ;"
        ));
        assert!(rendered.contains(
            "< Engine as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: borrow_retained (& ____boltffi_boltffi_receiver_storage) . compute () . await"
        ));
    }

    #[test]
    fn wasm_class_expansion_uses_wasm_handle_carrier() {
        let method = record_method(
            "id",
            Receiver::Shared,
            Vec::new(),
            ReturnDef::value(TypeExpr::Primitive(Primitive::U32)),
        );
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.classes.push(engine_class_with_method(method));
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens = expand_class(&source, &expansion, &source.classes[0]).expect("expanded class");

        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_release_class_4demo6Engine (handle : u32)"));
        assert!(rendered.contains("fn boltffi_method_class_4demo6Engine2id"));
        assert!(rendered.contains(
            "__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustRefParam < Engine , { < Engine as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(":: borrow (& ____boltffi_boltffi_receiver_storage) . id ()"));
    }

    #[test]
    fn native_class_initializer_with_closure_param_expands() {
        let initializer = record_method(
            "new",
            Receiver::None,
            vec![parameter(
                "build",
                impl_closure(
                    vec![TypeExpr::Primitive(Primitive::U32)],
                    ReturnDef::value(TypeExpr::Primitive(Primitive::U32)),
                ),
            )],
            ReturnDef::value(TypeExpr::SelfType),
        );
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.classes.push(engine_class_with_method(initializer));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens = expand_class(&source, &expansion, &source.classes[0]).expect("expanded class");

        syn::parse2::<syn::File>(quote! {
            pub struct Engine;

            impl Engine {
                pub fn new(build: impl Fn(u32) -> u32) -> Self {
                    let _ = build(1);
                    Self
                }
            }

            #tokens
        })
        .expect("class closure-param initializer parses");
        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_init_class_4demo6Engine3new"));
        assert!(rendered.contains("__boltffi_build_closure . into_owned ()"));
        assert!(rendered.contains("Engine :: new (build)"));
        assert_generated_crate_checks(
            "native_class_initializer_with_closure_param",
            quote! {
                pub struct Engine;

                impl Engine {
                    pub fn new(build: impl Fn(u32) -> u32) -> Self {
                        let _ = build(1);
                        Self
                    }
                }

                #tokens
            },
        );
    }

    #[test]
    fn native_class_method_returning_closure_expands() {
        let method = record_method(
            "handler",
            Receiver::Shared,
            Vec::new(),
            ReturnDef::value(impl_closure(
                vec![TypeExpr::Primitive(Primitive::U32)],
                ReturnDef::value(TypeExpr::Primitive(Primitive::U32)),
            )),
        );
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.classes.push(engine_class_with_method(method));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens = expand_class(&source, &expansion, &source.classes[0]).expect("expanded class");

        syn::parse2::<syn::File>(quote! {
            pub struct Engine;

            impl Engine {
                pub fn handler(&self) -> impl Fn(u32) -> u32 {
                    |value| value + 1
                }
            }

            #tokens
        })
        .expect("class closure-return method parses");
        let rendered = tokens.to_string();
        assert!(rendered.contains(
            "fn boltffi_method_class_4demo6Engine7handler (__boltffi_receiver : :: boltffi :: __private :: crossing :: IntoRustRefParam < Engine , { < Engine as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: KIND } >) -> :: boltffi :: __private :: FfiClosure < Option < unsafe extern \"C\" fn (* mut :: core :: ffi :: c_void , :: boltffi :: __private :: crossing :: IntoRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > > , Option < :: boltffi :: __private :: FfiRelease >>"
        ));
        assert!(rendered.contains("__boltffi_handler_closure_call"));
        assert!(rendered.contains("< Engine as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: borrow (& ____boltffi_boltffi_receiver_storage) . handler ()"));
    }

    #[test]
    fn native_class_method_with_callback_param_and_return_expands() {
        let method = record_method(
            "replace",
            Receiver::Shared,
            vec![parameter("listener", boxed_listener())],
            ReturnDef::value(boxed_listener()),
        );
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.traits.push(listener_trait_with_method());
        source.classes.push(engine_class_with_method(method));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens = expand_class(&source, &expansion, &source.classes[0]).expect("expanded class");
        let callback_tokens =
            expand_native_callback(&expansion, &source.traits[0]).expect("expanded callback");

        syn::parse2::<syn::File>(quote! {
            pub trait Listener {
                fn on_value(&self, value: u32) -> u32;
            }

            pub struct Engine;

            impl Engine {
                pub fn replace(&self, listener: Box<dyn Listener>) -> Box<dyn Listener> {
                    listener
                }
            }

            #callback_tokens
            #tokens
        })
        .expect("class callback handle method with callback protocol parses");
        let rendered = quote! {
            #callback_tokens
            #tokens
        }
        .to_string();
        assert!(rendered.contains("fn boltffi_method_class_4demo6Engine7replace"));
        assert!(rendered.contains("BoxFromCallbackHandle"));
        assert!(rendered.contains("pub struct ListenerVTable"));
        assert!(
            rendered
                .contains("pub unsafe extern \"C\" fn boltffi_register_callback_4demo8Listener")
        );
        assert!(rendered.contains("__boltffi_local_4demo8Listener_handle"));
        assert!(rendered.contains("< Engine as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: borrow (& ____boltffi_boltffi_receiver_storage) . replace (listener)"));
        assert_generated_crate_checks(
            "native_class_method_with_callback_param_and_return",
            quote! {
                pub trait Listener {
                    fn on_value(&self, value: u32) -> u32;
                }

                pub struct Engine;

                impl Engine {
                    pub fn replace(&self, listener: Box<dyn Listener>) -> Box<dyn Listener> {
                        listener
                    }
                }

                #callback_tokens
                #tokens
            },
        );
    }

    #[test]
    fn native_class_method_with_custom_param_and_return_expands() {
        let method = record_method(
            "stamp",
            Receiver::Shared,
            vec![parameter("when", custom_timestamp())],
            ReturnDef::value(custom_timestamp()),
        );
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.customs.push(timestamp_custom_def());
        source.classes.push(engine_class_with_method(method));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens = expand_class(&source, &expansion, &source.classes[0]).expect("expanded class");

        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_method_class_4demo6Engine5stamp"));
        assert!(rendered.contains(&format!(
            "{} :: receive_param (when)",
            crosses_as("Timestamp")
        )));
        assert!(rendered.contains(&format!("{} :: send_return", crosses_as("Timestamp"))));
        assert!(rendered.contains(&format!(
            "{} :: borrow (& ____boltffi_boltffi_receiver_storage) . stamp (when)",
            "< Engine as :: boltffi :: __private :: crossing :: CrossesByRef < _ >>"
        )));
        assert!(!rendered.contains("timestamp_into_ffi"));
        assert!(!rendered.contains("timestamp_try_from_ffi"));
        assert!(!rendered.contains("wire_encode"));
        let registration = timestamp_registration();
        assert_generated_crate_checks(
            "native_class_method_with_custom_param_and_return",
            quote! {
                pub struct Timestamp(i64);

                pub fn timestamp_into_ffi(value: &Timestamp) -> i64 {
                    value.0
                }

                pub fn timestamp_try_from_ffi(value: i64) -> Result<Timestamp, ()> {
                    Ok(Timestamp(value))
                }

                pub struct Engine;

                impl Engine {
                    pub fn stamp(&self, when: Timestamp) -> Timestamp {
                        when
                    }
                }

                #registration
                #tokens
            },
        );
    }

    #[test]
    fn wasm_class_method_with_custom_param_and_return_expands() {
        let method = record_method(
            "stamp",
            Receiver::Shared,
            vec![parameter("when", custom_timestamp())],
            ReturnDef::value(custom_timestamp()),
        );
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.customs.push(timestamp_custom_def());
        source.classes.push(engine_class_with_method(method));
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens = expand_class(&source, &expansion, &source.classes[0]).expect("expanded class");

        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_method_class_4demo6Engine5stamp"));
        assert!(rendered.contains(&format!(
            "{} :: receive_param (when)",
            crosses_as("Timestamp")
        )));
        assert!(rendered.contains(&format!("{} :: send_return", crosses_as("Timestamp"))));
        assert!(rendered.contains(&format!(
            "{} :: borrow (& ____boltffi_boltffi_receiver_storage) . stamp (when)",
            "< Engine as :: boltffi :: __private :: crossing :: CrossesByRef < _ >>"
        )));
        assert!(!rendered.contains("timestamp_into_ffi"));
        assert!(!rendered.contains("timestamp_try_from_ffi"));
        assert!(!rendered.contains("wire_encode"));
        let registration = timestamp_registration();
        assert_generated_crate_checks_target(
            "wasm_class_method_with_custom_param_and_return",
            "wasm32-unknown-unknown",
            quote! {
                pub struct Timestamp(i64);

                pub fn timestamp_into_ffi(value: &Timestamp) -> i64 {
                    value.0
                }

                pub fn timestamp_try_from_ffi(value: i64) -> Result<Timestamp, ()> {
                    Ok(Timestamp(value))
                }

                pub struct Engine;

                impl Engine {
                    pub fn stamp(&self, when: Timestamp) -> Timestamp {
                        when
                    }
                }

                #registration
                #tokens
            },
        );
    }

    #[test]
    fn native_class_result_self_initializer_expands() {
        let initializer = record_method(
            "try_new",
            Receiver::None,
            Vec::new(),
            result_return(TypeExpr::SelfType, TypeExpr::String),
        );
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.classes.push(engine_class_with_method(initializer));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens = expand_class(&source, &expansion, &source.classes[0]).expect("expanded class");

        syn::parse2::<syn::File>(quote! {
            pub struct Engine;

            impl Engine {
                pub fn try_new() -> Result<Self, String> {
                    Ok(Self)
                }
            }

            #tokens
        })
        .expect("class fallible initializer parses");
        let rendered = tokens.to_string();
        assert!(rendered.contains(
            "fn boltffi_init_class_4demo6Engine7try_new () -> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: OutOfRustReturn < Engine , { < Engine as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > >"
        ));
        assert!(rendered.contains("let __boltffi_result = Engine :: try_new () ;"));
        assert!(rendered.contains(
            ":: core :: result :: Result :: Ok (__boltffi_success) => { :: boltffi :: __private :: FfiFallible :: succeeded (< Engine as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_success)) }"
        ));
    }

    #[test]
    fn native_class_method_returning_nullable_self_expands() {
        let method = record_method(
            "maybe_self",
            Receiver::Shared,
            Vec::new(),
            ReturnDef::value(TypeExpr::option(TypeExpr::SelfType)),
        );
        let mut source = SourceContract::new(PackageInfo::new("demo", None));
        source.classes.push(engine_class_with_method(method));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens = expand_class(&source, &expansion, &source.classes[0]).expect("expanded class");

        syn::parse2::<syn::File>(quote! {
            pub struct Engine;

            impl Engine {
                pub fn maybe_self(&self) -> Option<Self> {
                    None
                }
            }

            #tokens
        })
        .expect("class nullable self-return method parses");
        let rendered = tokens.to_string();
        assert!(rendered.contains("fn boltffi_method_class_4demo6Engine10maybe_self"));
        assert!(rendered.contains(
            "-> :: boltffi :: __private :: crossing :: OutOfRustReturn < Option < Engine > , { < Option < Engine > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "< Option < Engine > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_result)"
        ));
    }

    #[test]
    fn native_boxed_callback_param_expansion_recovers_boxed_trait_object() {
        let source = boxed_callback_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn listen(listener: Box<dyn Listener>) {}
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn listen(listener: Box<dyn Listener>) {}
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_function_4demo6listen(
                    listener: ::boltffi::__private::CallbackHandle
                ) -> ::boltffi::__private::FfiStatus {
                    let __boltffi_listener_handle = listener;
                    if __boltffi_listener_handle.is_null() {
                        ::boltffi::__private::set_last_error(concat!(stringify!(listener), ": null callback handle"));
                        return ::boltffi::__private::FfiStatus::INVALID_ARG;
                    }
                    let listener: Box<dyn Listener> = unsafe {
                        ::boltffi::__private::callback_box(Listener, __boltffi_listener_handle) as _
                    };
                    self::listen(listener);
                    ::boltffi::__private::FfiStatus::OK
                }
            }
            .to_string()
        );
    }

    #[test]
    fn native_bounded_callback_param_expansion_recovers_foreign_proxy() {
        let source = boxed_send_callback_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn listen(listener: Box<dyn Listener + Send>) {
                drop(listener);
            }
        };

        let function_tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let callback_tokens =
            expand_native_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = function_tokens.to_string();

        assert!(rendered.contains("let listener : Box < dyn Listener + Send > = unsafe"));
        assert!(rendered.contains(":: boltffi :: __private :: callback_box (Listener ,"));
        assert_generated_crate_checks(
            "native_bounded_callback_param",
            quote! {
                pub trait Listener {}

                #callback_tokens
                #function_tokens
            },
        );
    }

    #[test]
    fn native_impl_trait_callback_param_expansion_recovers_foreign_proxy() {
        let source = impl_callback_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn listen(listener: impl Listener) {
                let _ = listener.on_value(1);
            }
        };

        let function_tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let callback_tokens =
            expand_native_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = function_tokens.to_string();

        assert!(rendered.contains("listener : :: boltffi :: __private :: CallbackHandle"));
        assert!(rendered.contains("let listener : _ = unsafe"));
        assert!(rendered.contains(":: boltffi :: __private :: callback_box (Listener ,"));
        assert!(rendered.contains("listen (listener)"));
        assert_generated_crate_checks(
            "native_impl_trait_callback_param",
            quote! {
                pub trait Listener {
                    fn on_value(&self, value: u32) -> u32;
                }

                #callback_tokens
                #function_tokens
            },
        );
    }

    #[test]
    fn wasm_impl_trait_callback_param_expansion_recovers_foreign_proxy() {
        let source = impl_callback_param_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn listen(listener: impl Listener) {
                let _ = listener.on_value(1);
            }
        };

        let function_tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let callback_tokens =
            expand_wasm_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = function_tokens.to_string();

        assert!(rendered.contains("listener : u32"));
        assert!(rendered.contains(":: boltffi :: __private :: CallbackHandle :: from_wasm_handle"));
        assert!(rendered.contains("let listener : _ = unsafe"));
        assert!(rendered.contains(":: boltffi :: __private :: callback_box (Listener ,"));
        assert_generated_crate_checks(
            "wasm_impl_trait_callback_param",
            quote! {
                pub trait Listener {
                    fn on_value(&self, value: u32) -> u32;
                }

                #callback_tokens
                #[cfg(all(target_arch = "wasm32", not(target_os = "wasi")))]
                const _: () = {
                    #function_tokens
                };
            },
        );
    }

    #[test]
    fn native_async_impl_trait_callback_param_expansion_captures_foreign_proxy() {
        let source = async_impl_callback_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub async fn listen(listener: impl Listener) -> u32 {
                listener.on_value(1)
            }
        };

        let function_tokens = expand_function(&expansion, &source.functions[0], syntax)
            .expect("expanded async function");
        let callback_tokens =
            expand_native_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = function_tokens.to_string();

        assert!(rendered.contains("listener : :: boltffi :: __private :: CallbackHandle"));
        assert!(rendered.contains("let listener : _ = unsafe"));
        assert!(
            rendered
                .contains(":: boltffi :: __private :: rustfuture :: rust_future_new (async move")
        );
        assert!(rendered.contains("listen (listener) . await"));
        assert_generated_crate_checks(
            "native_async_impl_trait_callback_param",
            quote! {
                pub trait Listener {
                    fn on_value(&self, value: u32) -> u32;
                }

                #callback_tokens
                #function_tokens
            },
        );
    }

    #[test]
    fn wasm_async_impl_trait_callback_param_expansion_captures_foreign_proxy() {
        let source = async_impl_callback_param_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub async fn listen(listener: impl Listener) -> u32 {
                listener.on_value(1)
            }
        };

        let function_tokens = expand_function(&expansion, &source.functions[0], syntax)
            .expect("expanded async function");
        let callback_tokens =
            expand_wasm_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = function_tokens.to_string();

        assert!(rendered.contains("listener : u32"));
        assert!(rendered.contains(":: boltffi :: __private :: CallbackHandle :: from_wasm_handle"));
        assert!(rendered.contains("let listener : _ = unsafe"));
        assert!(
            rendered
                .contains(":: boltffi :: __private :: rustfuture :: rust_future_new (async move")
        );
        assert!(rendered.contains("listen (listener) . await"));
        assert_generated_crate_checks(
            "wasm_async_impl_trait_callback_param",
            quote! {
                pub trait Listener {
                    fn on_value(&self, value: u32) -> u32;
                }

                #callback_tokens
                #[cfg(all(target_arch = "wasm32", not(target_os = "wasi")))]
                const _: () = {
                    #function_tokens
                };
            },
        );
    }

    #[test]
    fn native_callback_trait_expansion_emits_vtable_and_local_handle_protocol() {
        let source = listener_trait_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_native_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = tokens.to_string();

        assert!(rendered.contains("pub struct ListenerVTable"));
        assert!(rendered.contains("pub on_value : extern \"C\" fn (handle : u64 , :: boltffi :: __private :: crossing :: OutOfRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: IntoRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"));
        assert!(rendered.contains(
            "< u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: lend (value)"
        ));
        assert!(rendered.contains(
            "< u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return ("
        ));
        assert!(rendered.contains(
            "< u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return ("
        ));
        assert!(
            rendered
                .contains("pub unsafe extern \"C\" fn boltffi_register_callback_4demo8Listener")
        );
        assert!(rendered.contains("pub extern \"C\" fn boltffi_create_callback_4demo8Listener"));
        assert!(rendered.contains("impl Listener for ForeignListener"));
        assert!(
            rendered
                .contains("impl :: boltffi :: __private :: ArcFromCallbackHandle for dyn Listener")
        );
        assert!(rendered.contains("pub fn __boltffi_local_4demo8Listener_handle"));
        assert!(rendered.contains("static __BOLTFFI_LOCAL_LISTENER_VTABLE"));
    }

    #[test]
    fn wasm_callback_trait_expansion_emits_imports_and_local_registry_protocol() {
        let source = listener_trait_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_wasm_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = tokens.to_string();

        assert!(
            rendered.contains("fn __boltffi_callback_lifecycle_4demo8Listener_free (handle : u32)")
        );
        assert!(rendered.contains(
            "fn __boltffi_callback_lifecycle_4demo8Listener_clone (handle : u32) -> u32"
        ));
        assert!(rendered.contains(
            "fn __boltffi_callback_method_4demo8Listener8on_value (handle : u32 , __boltffi_arg0 : :: boltffi :: __private :: crossing :: OutOfRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: IntoRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains("pub extern \"C\" fn boltffi_create_callback_4demo8Listener"));
        assert!(rendered.contains("impl Listener for ForeignListener"));
        assert!(rendered.contains("pub struct LocalListener"));
        assert!(rendered.contains("impl Listener for LocalListener"));
        assert!(rendered.contains("if handle < 2147483648u32"));
        assert!(rendered.contains("let handle = __boltffi_local_4demo8Listener_clone (handle)"));
        assert!(rendered.contains(":: std :: sync :: Arc :: new (LocalListener { handle })"));
        assert!(rendered.contains("Box :: new (LocalListener { handle })"));
        let local_drop = rendered
            .split("impl Drop for LocalListener")
            .nth(1)
            .and_then(|tail| tail.split("impl Listener for LocalListener").next())
            .expect("local listener drop body");
        assert!(local_drop.contains("__boltffi_local_4demo8Listener_free (self . handle)"));
        assert!(!local_drop.contains("__boltffi_callback_lifecycle_4demo8Listener_free"));
        assert!(rendered.contains("static __BOLTFFI_LOCAL_LISTENER_REGISTRY"));
        assert!(rendered.contains("pub extern \"C\" fn __boltffi_local_4demo8Listener8on_value"));
        assert!(rendered.contains("pub fn __boltffi_local_4demo8Listener_handle"));
    }

    #[test]
    fn wasm_callback_method_returning_bytes_returns_the_buffer_by_value() {
        let source = bytes_returning_listener_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_wasm_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded callback parses");

        assert!(rendered.contains(
            "fn __boltffi_callback_method_4demo8Listener7payload (handle : u32) -> :: boltffi :: __private :: crossing :: IntoRustReturn < Vec < u8 > , { < Vec < u8 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "unsafe { < Vec < u8 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return (__boltffi_callback_method_4demo8Listener7payload (self . handle)) }"
        ));
        assert!(rendered.contains(
            "pub extern \"C\" fn __boltffi_local_4demo8Listener7payload (handle : u32) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < Vec < u8 > , { < Vec < u8 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "fn payload (& self) -> Vec < u8 > { __boltffi_local_4demo8Listener_handle_lookup (self . handle) . payload () }"
        ));
        assert!(!rendered.contains("WasmCallbackOutBuf"));
        assert!(!rendered.contains("take_packed_bytes"));
    }

    #[test]
    fn native_callback_method_direct_returns_use_return_renderers() {
        let source = direct_returning_listener_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_native_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded callback parses");

        assert!(rendered.contains(
            "pub maybe_count : extern \"C\" fn (handle : u64) -> :: boltffi :: __private :: crossing :: IntoRustReturn < :: core :: option :: Option < i32 > , { < :: core :: option :: Option < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "pub numbers : extern \"C\" fn (handle : u64) -> :: boltffi :: __private :: crossing :: IntoRustReturn < Vec < i32 > , { < Vec < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "< Option < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return"
        ));
        assert!(rendered.contains(
            "< Option < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (callback . maybe_count ())"
        ));
        assert!(rendered.contains(
            "< Vec < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (callback . numbers ())"
        ));
        assert!(rendered.contains(
            ":: boltffi :: __private :: crossing :: DirectVec :: < i32 > :: receive_bytes (__boltffi_bytes)"
        ));
    }

    #[test]
    fn wasm_callback_method_direct_returns_use_return_renderers() {
        let source = direct_returning_listener_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_wasm_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded callback parses");

        assert!(rendered.contains(
            "fn __boltffi_callback_method_4demo8Listener11maybe_count (handle : u32) -> :: boltffi :: __private :: crossing :: IntoRustReturn < :: core :: option :: Option < i32 > , { < :: core :: option :: Option < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "fn __boltffi_callback_method_4demo8Listener7numbers (handle : u32) -> :: boltffi :: __private :: crossing :: IntoRustReturn < Vec < i32 > , { < Vec < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "< Option < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return (unsafe { __boltffi_callback_method_4demo8Listener11maybe_count (self . handle) })"
        ));
        assert!(rendered.contains(
            "pub extern \"C\" fn __boltffi_local_4demo8Listener11maybe_count (handle : u32) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < :: core :: option :: Option < i32 > , { < :: core :: option :: Option < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "pub extern \"C\" fn __boltffi_local_4demo8Listener7numbers (handle : u32) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < Vec < i32 > , { < Vec < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "< Vec < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (callback . numbers ())"
        ));
        assert!(rendered.contains(
            ":: boltffi :: __private :: crossing :: DirectVec :: < i32 > :: receive_bytes (__boltffi_bytes)"
        ));
        assert!(!rendered.contains("write_return_slot"));
        assert!(!rendered.contains("take_return_slot_vec"));
    }

    #[test]
    fn native_callback_method_borrowed_string_param_encodes_reference() {
        let source = borrowed_string_listener_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_native_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded callback parses");

        assert!(rendered.contains("fn on_name (& self , name : & str)"));
        assert!(rendered.contains(
            "pub on_name : extern \"C\" fn (handle : u64 , :: boltffi :: __private :: crossing :: OutOfRustRefParam < str , { < str as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: KIND } >)"
        ));
        assert!(rendered.contains(
            "let __boltffi_name_lent = < str as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: lend (name) ;"
        ));
    }

    #[test]
    fn native_callback_method_borrowed_direct_scalar_param_passes_value() {
        let source = borrowed_u32_listener_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_native_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded callback parses");

        assert!(rendered.contains("fn on_value (& self , value : & u32) -> u32"));
        assert!(rendered.contains(
            "let __boltffi_value_lent = < u32 as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: lend (value) ;"
        ));
        assert!(rendered.contains(
            "(self . handle , < u32 as :: boltffi :: __private :: crossing :: CrossesByRef < _ >> :: lent_param (& __boltffi_value_lent))"
        ));
    }

    #[test]
    fn native_async_callback_method_expansion_uses_completion_callback() {
        let source = async_string_listener_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_native_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded callback parses");

        assert!(rendered.contains(
            "pub on_event : extern \"C\" fn (handle : u64 , :: boltffi :: __private :: crossing :: OutOfRustParam < i32 , { < i32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > , completion : :: boltffi :: __private :: AsyncCallback < :: boltffi :: __private :: crossing :: IntoRustReturn < String , { < String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > > , completion_data : * mut :: core :: ffi :: c_void)"
        ));
        assert!(rendered.contains("async fn on_event (& self , value : i32) -> String"));
        assert!(rendered.contains("__boltffi_completion_data"));
        assert!(rendered.contains(
            "< String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return (__boltffi_result)"
        ));
        assert!(
            !rendered
                .contains("impl :: boltffi :: __private :: ArcFromCallbackHandle for dyn Listener")
        );
        assert!(
            !rendered
                .contains("impl :: boltffi :: __private :: BoxFromCallbackHandle for dyn Listener")
        );
        assert!(
            !rendered
                .contains("impl :: boltffi :: __private :: CallbackForeignType for dyn Listener")
        );
    }

    #[test]
    fn native_async_trait_callback_method_expansion_uses_async_trait_attribute() {
        let mut source = async_string_listener_contract();
        source.traits[0].user_attrs.push(UserAttr::new(
            Path::single("async_trait"),
            AttributeInput::Empty,
        ));
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_native_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens).expect("expanded callback parses");

        assert!(
            rendered
                .contains("# [:: async_trait :: async_trait] impl Listener for ForeignListener")
        );
    }

    #[test]
    fn wasm_async_callback_method_expansion_uses_start_import_and_complete_export() {
        let source = async_string_listener_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_wasm_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded callback parses");

        assert!(rendered.contains(
            "fn __boltffi_callback_async_start_4demo8Listener8on_event (handle : u32 , request_id : u32 , __boltffi_arg0 : :: boltffi :: __private :: crossing :: OutOfRustParam < i32 , { < i32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >)"
        ));
        assert!(rendered.contains(
            "pub unsafe extern \"C\" fn boltffi_callback_4demo8Listener8on_event_complete"
        ));
        assert!(rendered.contains("AsyncCallbackRegistry :: current"));
        assert!(rendered.contains("async callback return conversion failed"));
        assert!(!rendered.contains("pub struct LocalListener"));
        assert!(
            !rendered
                .contains("impl :: boltffi :: __private :: ArcFromCallbackHandle for dyn Listener")
        );
        assert!(
            !rendered
                .contains("impl :: boltffi :: __private :: BoxFromCallbackHandle for dyn Listener")
        );
        assert!(
            !rendered
                .contains("impl :: boltffi :: __private :: CallbackForeignType for dyn Listener")
        );
    }

    #[test]
    fn native_async_callback_method_direct_returns_use_buffer_completion() {
        let source = async_direct_returning_listener_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_native_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded callback parses");

        assert!(rendered.contains(
            "completion : :: boltffi :: __private :: AsyncCallback < :: boltffi :: __private :: FfiBuf >"
        ));
        assert!(rendered.contains("completion : :: boltffi :: __private :: AsyncCallback < :: boltffi :: __private :: crossing :: IntoRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > >"));
        assert!(rendered.contains(
            "completion : :: boltffi :: __private :: AsyncCallback < :: boltffi :: __private :: crossing :: IntoRustReturn < Option < i32 > , { < Option < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > >"
        ));
        assert!(rendered.contains(
            "< Option < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return (__boltffi_result)"
        ));
        assert!(rendered.contains(
            ":: boltffi :: __private :: crossing :: DirectVec :: < i32 > :: receive_bytes (__boltffi_bytes)"
        ));
    }

    #[test]
    fn wasm_async_callback_method_direct_returns_use_completion_bytes() {
        let source = async_direct_returning_listener_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_wasm_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded callback parses");

        assert!(rendered.contains(
            "fn __boltffi_callback_async_start_4demo8Listener11maybe_count (handle : u32 , request_id : u32)"
        ));
        assert!(rendered.contains(
            "fn __boltffi_callback_async_start_4demo8Listener5count (handle : u32 , request_id : u32)"
        ));
        assert!(rendered.contains("wire :: decode :: < u32 , _ >"));
        assert!(rendered.contains("wire :: decode :: < Option < i32 > , _ >"));
        assert!(rendered.contains("__boltffi_completion . data . as_slice ()"));
        assert!(rendered.contains(
            "receive_bytes (:: boltffi :: __private :: FfiSpan :: of (__boltffi_completion . data . as_slice ()))"
        ));
    }

    #[test]
    fn wasm_async_callback_method_callback_return_uses_completion_bytes() {
        let source = async_callback_returning_listener_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_wasm_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded callback parses");

        assert!(rendered.contains(
            "fn __boltffi_callback_async_start_4demo8Listener8listener (handle : u32 , request_id : u32)"
        ));
        assert!(rendered.contains("wire :: decode :: < u32 , _ >"));
        assert!(rendered.contains("CallbackHandle :: from_wasm_handle"));
        assert!(rendered.contains(":: boltffi :: __private :: callback_box (Listener ,"));
    }

    #[test]
    fn native_async_callback_method_result_return_settles_one_fallible_completion() {
        let source = async_fallible_listener_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_native_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded callback parses");

        assert!(rendered.contains(
            "completion : :: boltffi :: __private :: AsyncCallback < :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: IntoRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > >>"
        ));
        assert!(rendered.contains(
            "completion : :: boltffi :: __private :: AsyncCallback < :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: IntoRustReturn < Vec < u8 > , { < Vec < u8 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > >>"
        ));
        assert!(rendered.contains("async fn try_count (& self) -> Result < u32 , String >"));
        assert!(
            rendered.contains("async fn try_numbers (& self) -> Result < Vec < u8 > , String >")
        );
        assert!(rendered.contains(
            "ForeignCall :: < :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: IntoRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > > > :: start"
        ));
        assert!(rendered.contains("match __boltffi_result . settle ()"));
        assert!(rendered.contains(
            "Ok (Ok (__boltffi_result)) => Ok (match unsafe { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return (__boltffi_result) }"
        ));
        assert!(rendered.contains(":: boltffi :: __private :: wire :: decode :: < String , _ >"));
        assert!(!rendered.contains(":: boltffi :: __private :: wire :: decode :: < u32 , _ >"));
    }

    #[test]
    fn native_typed_callback_errors_restore_unexpected_error_conversion() {
        let source = typed_fallible_listener_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_native_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens).expect("expanded callback parses");
        let enumeration = expand_enumeration(&source, &expansion, &source.enums[0])
            .expect("expanded enum")
            .to_string();

        assert_eq!(
            rendered
                .matches(":: boltffi :: __private :: callback_error ! (Status ,")
                .count(),
            2
        );
        assert!(
            enumeration
                .contains("impl :: boltffi :: __private :: ClassifiedCallbackError for Status { }")
        );
    }

    #[test]
    fn wasm_typed_callback_errors_convert_unexpected_sync_and_async_errors() {
        let source = typed_fallible_listener_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_wasm_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens).expect("expanded callback parses");

        assert_eq!(
            rendered
                .matches(":: boltffi :: __private :: callback_error ! (Status ,")
                .count(),
            2
        );
        assert!(rendered.contains(
            ":: boltffi :: __private :: UnexpectedFfiCallbackError :: new (\"async callback request was cancelled\" ,)"
        ));
        assert!(rendered.contains("async callback request was cancelled"));
        assert!(rendered.contains("AsyncCallbackCompletionCode :: Cancelled"));
    }

    #[test]
    fn wasm_callback_unit_result_settles_one_fallible_slot_on_both_sides() {
        let source = unit_fallible_listener_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_wasm_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens).expect("expanded callback parses");

        assert!(rendered.contains(
            "fn __boltffi_callback_method_4demo8Listener3run (handle : u32) -> :: boltffi :: __private :: FfiFallible < () >"
        ));
        assert!(rendered.contains(
            "pub extern \"C\" fn __boltffi_local_4demo8Listener3run (handle : u32) -> :: boltffi :: __private :: FfiFallible < () >"
        ));
        assert!(rendered.contains("fn run (& self) -> Result < () , String >"));
        assert!(
            rendered.contains("Ok (Ok (__boltffi_success)) => Ok (unsafe { __boltffi_success ; })")
        );
        assert!(rendered.contains(
            "fn run (& self) -> Result < () , String > { __boltffi_local_4demo8Listener_handle_lookup (self . handle) . run () }"
        ));
    }

    #[test]
    fn wasm_async_callback_method_result_return_decodes_completion_branch() {
        let source = async_fallible_listener_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_wasm_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded callback parses");

        assert!(rendered.contains(
            "fn __boltffi_callback_async_start_4demo8Listener9try_count (handle : u32 , request_id : u32)"
        ));
        assert!(rendered.contains(
            "fn __boltffi_callback_async_start_4demo8Listener11try_numbers (handle : u32 , request_id : u32)"
        ));
        assert!(rendered.contains("async fn try_count (& self) -> Result < u32 , String >"));
        assert!(
            rendered.contains("async fn try_numbers (& self) -> Result < Vec < u8 > , String >")
        );
        assert!(rendered.contains("if __boltffi_completion . code . is_success ()"));
        assert!(rendered.contains(
            ":: boltffi :: __private :: wire :: decode :: < u32 , _ > (__boltffi_completion . data . as_slice ())"
        ));
        assert!(rendered.contains(
            ":: boltffi :: __private :: wire :: decode :: < Vec < u8 > , _ > (__boltffi_completion . data . as_slice ())"
        ));
        assert!(rendered.contains(
            ":: boltffi :: __private :: wire :: decode :: < String , _ > (__boltffi_completion . data . as_slice ())"
        ));
    }

    #[test]
    fn native_callback_method_closure_param_expansion_registers_closure() {
        let source = closure_taking_listener_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_native_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded callback parses");

        assert!(rendered.contains("fn on_render (& self , callback : impl Fn (u32) -> u32)"));
        assert!(rendered.contains("__boltffi_callback_call"));
        assert!(rendered.contains("__boltffi_callback_context"));
        assert!(rendered.contains("__boltffi_callback_release"));
        assert!(rendered.contains("pub on_render : extern \"C\" fn"));
        assert!(
            !rendered
                .contains("impl :: boltffi :: __private :: ArcFromCallbackHandle for dyn Listener")
        );
        assert!(!rendered.contains("pub (crate) fn __boltffi_local_4demo8Listener_handle"));
    }

    #[test]
    fn native_callback_method_closure_param_expansion_encodes_closure_invocation() {
        let source = string_closure_taking_listener_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_native_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded callback parses");

        assert!(rendered.contains("fn on_render (& self , callback : impl Fn (String) -> String)"));
        assert!(rendered.contains(
            "extern \"C\" fn __boltffi_callback_call (__boltffi_context : * mut :: core :: ffi :: c_void , __boltffi_arg0 : :: boltffi :: __private :: crossing :: IntoRustParam < String , { < String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < String , { < String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains("let __boltffi_arg0 = unsafe { < String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_param (__boltffi_arg0) } ;"));
        assert!(rendered.contains(
            "< String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return ("
        ));
        assert!(
            !rendered
                .contains("impl :: boltffi :: __private :: ArcFromCallbackHandle for dyn Listener")
        );
    }

    #[test]
    fn wasm_callback_method_closure_param_expansion_encodes_closure_invocation() {
        let source = string_closure_taking_listener_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_wasm_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded callback parses");

        assert!(rendered.contains("fn on_render (& self , callback : impl Fn (String) -> String)"));
        assert!(rendered.contains("pub unsafe extern \"C\" fn boltffi_closure_"));
        assert!(rendered.contains(
            "(__boltffi_context : u32 , __boltffi_arg0 : :: boltffi :: __private :: crossing :: IntoRustParam < String , { < String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < String , { < String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains("let __boltffi_arg0 = unsafe { < String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_param (__boltffi_arg0) } ;"));
        assert!(rendered.contains(
            "< String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return ("
        ));
        assert!(
            !rendered
                .contains("impl :: boltffi :: __private :: ArcFromCallbackHandle for dyn Listener")
        );
    }

    #[test]
    fn native_callback_method_closure_return_expansion_reads_native_registration() {
        let source = closure_returning_listener_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_native_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded callback parses");

        assert!(rendered.contains(
            "pub make_handler : extern \"C\" fn (handle : u64) -> :: boltffi :: __private :: FfiClosure < Option < unsafe extern \"C\" fn (* mut :: core :: ffi :: c_void , :: boltffi :: __private :: crossing :: OutOfRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: IntoRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > > , Option < :: boltffi :: __private :: FfiRelease >>"
        ));
        assert!(rendered.contains("fn make_handler (& self) -> impl Fn (u32) -> u32"));
        assert!(rendered.contains(
            "let __boltffi_closure_closure : :: boltffi :: __private :: FfiClosure < Option < unsafe extern \"C\" fn (* mut :: core :: ffi :: c_void , :: boltffi :: __private :: crossing :: OutOfRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: IntoRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > > , Option < :: boltffi :: __private :: FfiRelease >> = unsafe { ((* self . vtable) . make_handler) (self . handle) }"
        ));
        assert!(rendered.contains(
            "let (__boltffi_closure_call , __boltffi_closure_owner) = __boltffi_closure_closure . into_owned ()"
        ));
    }

    #[test]
    fn wasm_callback_method_closure_return_expansion_reads_wasm_handle() {
        let source = closure_returning_listener_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_wasm_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded callback parses");

        assert!(rendered.contains(
            "fn __boltffi_callback_method_4demo8Listener12make_handler (handle : u32) -> u32"
        ));
        assert!(rendered.contains("fn make_handler (& self) -> impl Fn (u32) -> u32"));
        assert!(rendered.contains(
            "let __boltffi_closure : u32 = unsafe { __boltffi_callback_method_4demo8Listener12make_handler (self . handle) }"
        ));
        assert!(rendered.contains("WasmCallbackOwner :: new (__boltffi_closure"));
        assert!(!rendered.contains("__boltffi_return_out"));
    }

    #[test]
    fn native_callback_local_method_closure_return_expansion_writes_local_registration() {
        let source = boxed_closure_returning_listener_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_native_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded callback parses");

        assert!(rendered.contains(
            "extern \"C\" fn __boltffi_local_4demo8Listener12make_handler (handle : u64) -> :: boltffi :: __private :: FfiClosure < Option < unsafe extern \"C\" fn (* mut :: core :: ffi :: c_void , :: boltffi :: __private :: crossing :: OutOfRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: IntoRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > > , Option < :: boltffi :: __private :: FfiRelease >>"
        ));
        assert!(rendered.contains(":: boltffi :: __private :: FfiClosure :: present (:: boltffi :: __private :: FfiClosure :: new ("));
    }

    #[test]
    fn native_callback_method_returning_callback_result_carries_handle_in_fallible_slot() {
        let source = fallible_callback_returning_listener_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_native_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded callback parses");

        assert!(rendered.contains(
            "pub listener : extern \"C\" fn (handle : u64) -> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: CallbackHandle >"
        ));
        assert!(rendered.contains("match __boltffi_fallible . settle ()"));
        assert!(rendered.contains("BoxFromCallbackHandle"));
        assert!(rendered.contains(
            "Ok (Ok (__boltffi_success)) => Ok (unsafe { :: boltffi :: __private :: callback_box (Listener , unsafe { __boltffi_success }) as _ })"
        ));
        assert!(rendered.contains(
            ":: boltffi :: __private :: FfiFallible :: succeeded ({ { let __boltffi_result = __boltffi_success ; < dyn Listener as :: boltffi :: __private :: CallbackLocalHandle > :: local_callback_handle (:: std :: sync :: Arc :: from (__boltffi_result)) } })"
        ));
        assert!(!rendered.contains("boltffi_create_callback_4demo8Listener (__boltffi_success)"));
    }

    #[test]
    fn native_callback_method_crosses_a_custom_as_its_representation() {
        let source = custom_listener_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);

        let tokens =
            expand_native_callback(&expansion, &source.traits[0]).expect("expanded callback");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded callback parses");

        assert!(rendered.contains("pub moved : extern \"C\" fn (handle : u64 , :: boltffi :: __private :: crossing :: OutOfRustParam < Timestamp , { < Timestamp as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: IntoRustReturn < Timestamp , { < Timestamp as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"));
        assert!(rendered.contains(&format!("{} :: lend (at)", crosses_as("Timestamp"))));
        assert!(!rendered.contains("timestamp_into_ffi"));
        assert!(!rendered.contains("timestamp_try_from_ffi"));
        assert!(!rendered.contains("wire_encode"));
    }

    #[test]
    fn wasm_nullable_arc_callback_param_expansion_recovers_optional_shared_trait_object() {
        let source = nullable_arc_callback_param_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn maybe(listener: Option<std::sync::Arc<dyn Listener>>) -> u32 {
                listener.is_some() as u32
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn maybe(listener: Option<std::sync::Arc<dyn Listener> >) -> u32 {
                    listener.is_some() as u32
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_function_4demo5maybe(
                    listener: u32
                ) -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let __boltffi_listener_handle =
                        ::boltffi::__private::CallbackHandle::from_wasm_handle(listener);
                    let listener: Option<::std::sync::Arc<dyn Listener> > =
                        if __boltffi_listener_handle.is_null() {
                            None
                        } else {
                            Some(unsafe {
                                ::boltffi::__private::callback_arc(Listener, __boltffi_listener_handle) as _
                            })
                        };
                    let __boltffi_result = self::maybe(listener);
                    <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(__boltffi_result)
                }
            }
            .to_string()
        );
    }

    #[test]
    fn native_boxed_callback_return_expansion_creates_callback_handle() {
        let source = boxed_callback_return_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn make_listener() -> Box<dyn Listener> {
                unimplemented!()
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn make_listener() -> Box<dyn Listener> {
                    unimplemented!()
                }
                #[unsafe(no_mangle)]
                pub extern "C" fn boltffi_function_4demo13make_listener() -> ::boltffi::__private::CallbackHandle {
                    let __boltffi_result = self::make_listener();
                    <dyn Listener as ::boltffi::__private::CallbackLocalHandle>::local_callback_handle(
                        ::std::sync::Arc::from(__boltffi_result)
                    )
                }
            }
            .to_string()
        );
    }

    #[test]
    fn native_arc_callback_return_expansion_reuses_shared_callback_handle() {
        let source = arc_callback_return_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn shared_listener() -> std::sync::Arc<dyn Listener> {
                unimplemented!()
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn shared_listener() -> std::sync::Arc<dyn Listener> {
                    unimplemented!()
                }
                #[unsafe(no_mangle)]
                pub extern "C" fn boltffi_function_4demo15shared_listener() -> ::boltffi::__private::CallbackHandle
                {
                    let __boltffi_result = self::shared_listener();
                    <dyn Listener as ::boltffi::__private::CallbackLocalHandle>::local_callback_handle(
                        __boltffi_result
                    )
                }
            }
            .to_string()
        );
    }

    #[test]
    fn wasm_nullable_arc_callback_return_expansion_creates_optional_callback_handle() {
        let source = nullable_arc_callback_return_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn maybe_listener() -> Option<std::sync::Arc<dyn Listener>> {
                None
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn maybe_listener () -> Option < std :: sync :: Arc < dyn Listener > > {
                None }
                # [unsafe (no_mangle)] pub extern "C" fn boltffi_function_4demo14maybe_listener () -> u32 {
                let __boltffi_result = self :: maybe_listener () ;
                match __boltffi_result {
                :: core :: option :: Option :: Some (__boltffi_callback) => < dyn Listener as :: boltffi :: __private :: CallbackLocalHandle > :: local_callback_handle (__boltffi_callback) . handle () as u32 , :: core :: option :: Option :: None => 0 , }
                }
            }
            .to_string()
        );
    }

    #[test]
    fn wasm_nullable_boxed_callback_return_expansion_creates_optional_callback_handle() {
        let source = nullable_boxed_callback_return_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn maybe_boxed_listener() -> Option<Box<dyn Listener>> {
                None
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn maybe_boxed_listener () -> Option < Box < dyn Listener > > {
                None }
                # [unsafe (no_mangle)] pub extern "C" fn boltffi_function_4demo20maybe_boxed_listener () -> u32 {
                let __boltffi_result = self :: maybe_boxed_listener () ;
                match __boltffi_result {
                :: core :: option :: Option :: Some (__boltffi_callback) => < dyn Listener as :: boltffi :: __private :: CallbackLocalHandle > :: local_callback_handle (:: std :: sync :: Arc :: from (__boltffi_callback)) . handle () as u32 , :: core :: option :: Option :: None => 0 , }
                }
            }
            .to_string()
        );
    }

    #[test]
    fn native_result_boxed_callback_return_expansion_returns_handle_in_fallible_slot() {
        let source = result_boxed_callback_return_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn try_make_listener() -> Result<Box<dyn Listener>, String> {
                unimplemented!()
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn try_make_listener () -> Result < Box < dyn Listener > , String > {
                unimplemented ! () }
                # [unsafe (no_mangle)] pub extern "C" fn boltffi_function_4demo17try_make_listener () -> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: CallbackHandle > {
                let __boltffi_result = self :: try_make_listener () ;
                match __boltffi_result {
                :: core :: result :: Result :: Ok (__boltffi_success) => {
                :: boltffi :: __private :: FfiFallible :: succeeded (< dyn Listener as :: boltffi :: __private :: CallbackLocalHandle > :: local_callback_handle (:: std :: sync :: Arc :: from (__boltffi_success))) }
                :: core :: result :: Result :: Err (__boltffi_error) => {
                :: boltffi :: __private :: FfiFallible :: failed (:: boltffi :: __private :: FfiBuf :: from_vec (:: boltffi :: __private :: wire :: WireEncode :: < _ > :: into_wire_bytes (__boltffi_error))) }
                } }
            }
            .to_string()
        );
    }

    #[test]
    fn native_closure_param_expansion_builds_invoke_context_closure() {
        let source = closure_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn render(callback: impl Fn(u32) -> u32) -> u32 {
                callback(41)
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn render(callback: impl Fn(u32) -> u32) -> u32 {
                    callback(41)
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_function_4demo5apply(
                    __boltffi_callback_closure: ::boltffi::__private::FfiClosure<
                        unsafe extern "C" fn(
                            *mut ::core::ffi::c_void,
                            ::boltffi::__private::crossing::OutOfRustParam<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }>
                        ) -> ::boltffi::__private::crossing::IntoRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }>
                    >
                ) -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let (__boltffi_callback_call, __boltffi_callback_owner) =
                        __boltffi_callback_closure.into_owned();
                    let callback = move |__boltffi_arg0: u32| { {
                        let __boltffi_returned = unsafe {
                            let ____boltffi_boltffi_arg0_lent =
                                <u32 as ::boltffi::__private::crossing::Crosses<_>>::lend(__boltffi_arg0);
                            __boltffi_callback_call(
                                __boltffi_callback_owner.context(),
                                <u32 as ::boltffi::__private::crossing::Crosses<_>>::lent_param(&____boltffi_boltffi_arg0_lent)
                            )
                        };
                        match unsafe {
                            <u32 as ::boltffi::__private::crossing::Crosses<_>>::receive_return(__boltffi_returned)
                        } {
                            Ok(value) => value,
                            Err(rejected) => {
                                rejected.record("closure return");
                                panic!("boltffi: a foreign closure returned a value Rust rejected")
                            }
                        }
                    } };
                    let __boltffi_result = self::apply(callback);
                    <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(__boltffi_result)
                }
            }
            .to_string()
        );
    }

    #[test]
    fn wasm_closure_param_expansion_builds_import_backed_closure() {
        let source = closure_param_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn render(callback: impl Fn(u32) -> u32) -> u32 {
                callback(41)
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn render(callback: impl Fn(u32) -> u32) -> u32 {
                    callback(41)
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_function_4demo5apply(callback: u32) -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let __boltffi_callback_owner = (callback != 0).then(|| {
                        ::boltffi::__private::WasmCallbackOwner::new(
                            callback,
                            __boltffi_callback_closure____closure__u32_to_u32_free
                        )
                    });
                    #[link(wasm_import_module = "env")]
                    unsafe extern "C" {
                        fn __boltffi_callback_closure____closure__u32_to_u32_call(
                            handle: u32,
                            __boltffi_ffi_arg0: ::boltffi::__private::crossing::OutOfRustParam<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }>
                        ) -> ::boltffi::__private::crossing::IntoRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }>;
                        fn __boltffi_callback_closure____closure__u32_to_u32_free(handle: u32);
                    }
                    let Some(__boltffi_callback_owner) = __boltffi_callback_owner else {
                        ::boltffi::__private::set_last_error(concat!(stringify!(callback), ": null closure handle"));
                        return <u32 as ::boltffi::__private::crossing::Crosses<_>>::rejected_return();
                    };
                    let callback = move |__boltffi_arg0: u32| { {
                        let __boltffi_returned = unsafe {
                            let ____boltffi_boltffi_arg0_lent =
                                <u32 as ::boltffi::__private::crossing::Crosses<_>>::lend(__boltffi_arg0);
                            __boltffi_callback_closure____closure__u32_to_u32_call(
                                __boltffi_callback_owner.handle(),
                                <u32 as ::boltffi::__private::crossing::Crosses<_>>::lent_param(&____boltffi_boltffi_arg0_lent)
                            )
                        };
                        match unsafe {
                            <u32 as ::boltffi::__private::crossing::Crosses<_>>::receive_return(__boltffi_returned)
                        } {
                            Ok(value) => value,
                            Err(rejected) => {
                                rejected.record("closure return");
                                panic!("boltffi: a foreign closure returned a value Rust rejected")
                            }
                        }
                    } };
                    let __boltffi_result = self::apply(callback);
                    <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(__boltffi_result)
                }
            }
            .to_string()
        );
    }

    #[test]
    fn native_closure_param_hands_a_custom_argument_over_as_its_representation() {
        let source = custom_argument_closure_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn apply(callback: impl Fn(Timestamp) -> u32) -> u32 {
                callback(Timestamp(7))
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let rendered = tokens.to_string();

        assert!(rendered.contains(&format!(
            "{} :: lend (__boltffi_arg0)",
            crosses_as("Timestamp")
        )));
        assert!(!rendered.contains("timestamp_into_ffi"));
        let registration = timestamp_registration();
        assert_generated_crate_checks(
            "native_closure_param_custom_argument",
            quote! {
                pub struct Timestamp(i64);

                pub fn timestamp_into_ffi(value: &Timestamp) -> i64 {
                    value.0
                }

                pub fn timestamp_try_from_ffi(value: i64) -> Result<Timestamp, ()> {
                    Ok(Timestamp(value))
                }

                const _: () = assert!(
                    <Timestamp as ::boltffi::__private::crossing::Crosses<_>>::KIND
                        == <i64 as ::boltffi::__private::crossing::Crosses<_>>::KIND
                );

                #registration
                #tokens
            },
        );
    }

    #[test]
    fn native_closure_return_receives_a_custom_argument_as_its_representation() {
        let source = custom_argument_closure_return_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn make_reader() -> impl Fn(Timestamp) -> u32 {
                |value| value.year()
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let rendered = tokens.to_string();

        assert!(rendered.contains(
            "__boltffi_arg0 : :: boltffi :: __private :: crossing :: IntoRustParam < Timestamp , { < Timestamp as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(&format!(
            "{} :: receive_param (__boltffi_arg0)",
            crosses_as("Timestamp")
        )));
        assert!(!rendered.contains("timestamp_try_from_ffi"));
        let registration = timestamp_registration();
        assert_generated_crate_checks(
            "native_closure_return_custom_argument",
            quote! {
                pub struct Timestamp(i64);

                pub fn timestamp_into_ffi(value: &Timestamp) -> i64 {
                    value.0
                }

                pub fn timestamp_try_from_ffi(value: i64) -> Result<Timestamp, ()> {
                    Ok(Timestamp(value))
                }

                impl Timestamp {
                    fn year(&self) -> u32 {
                        self.0 as u32
                    }
                }

                #registration
                #tokens
            },
        );
    }

    #[test]
    fn native_closure_param_expansion_decodes_encoded_invoke_return() {
        let source = string_closure_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn render(callback: impl Fn(String) -> String) -> u32 {
                callback("x".to_string()).len() as u32
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded closure param parses");

        assert!(rendered.contains("extern \"C\" fn (* mut :: core :: ffi :: c_void , :: boltffi :: __private :: crossing :: OutOfRustParam < String , { < String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: IntoRustReturn < String , { < String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"));
        assert!(rendered.contains(
            "< String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: lend (__boltffi_arg0)"
        ));
        assert!(rendered.contains(
            "< String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return ("
        ));
        assert!(rendered.contains("apply (callback)"));
    }

    #[test]
    fn native_closure_param_receives_a_custom_invoke_return_as_its_representation() {
        let source = custom_closure_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn apply(callback: impl Fn() -> Timestamp) -> u32 {
                callback().year()
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let rendered = tokens.to_string();

        assert!(rendered.contains(
            "let __boltffi_returned = unsafe { __boltffi_callback_call (__boltffi_callback_owner . context ()) } ;"
        ));
        assert!(rendered.contains(&format!(
            "{} :: receive_return (__boltffi_returned)",
            crosses_as("Timestamp")
        )));
        assert!(!rendered.contains("timestamp_try_from_ffi"));
        assert!(!rendered.contains("wire :: decode"));
        let registration = timestamp_registration();
        assert_generated_crate_checks(
            "native_closure_param_custom_return",
            quote! {
                pub struct Timestamp(i64);

                pub fn timestamp_into_ffi(value: &Timestamp) -> i64 {
                    value.0
                }

                pub fn timestamp_try_from_ffi(value: i64) -> Result<Timestamp, ()> {
                    Ok(Timestamp(value))
                }

                impl Timestamp {
                    fn year(&self) -> u32 {
                        self.0 as u32
                    }
                }

                #registration
                #tokens
            },
        );
    }

    #[test]
    fn native_closure_param_receives_a_fallible_custom_sequence_through_the_custom_codec() {
        let source = fallible_custom_sequence_closure_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn apply(callback: impl Fn() -> Result<Vec<Timestamp>, String>) -> u32 {
                callback()
                    .map(|values| values.into_iter().map(|value| value.year()).sum())
                    .unwrap_or_default()
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded function parses");

        assert!(rendered.contains("match __boltffi_fallible . settle ()"));
        assert!(rendered.contains(&format!(
            "{} :: receive_return (__boltffi_success)",
            crosses_as("Vec < Timestamp >")
        )));
        assert!(!rendered.contains("timestamp_try_from_ffi"));
        assert!(!rendered.contains("Vec < i64 >"));
        let registration = timestamp_registration();
        assert_generated_crate_checks(
            "native_custom_sequence_closure_param",
            quote! {
                pub struct Timestamp(i64);

                pub fn timestamp_into_ffi(value: &Timestamp) -> i64 {
                    value.0
                }

                pub fn timestamp_try_from_ffi(value: i64) -> Result<Timestamp, ()> {
                    Ok(Timestamp(value))
                }

                impl Timestamp {
                    fn year(&self) -> u32 {
                        self.0 as u32
                    }
                }

                #registration
                #tokens
            },
        );
    }

    #[test]
    fn wasm_closure_param_receives_a_fallible_custom_sequence_through_the_custom_codec() {
        let source = fallible_custom_sequence_closure_param_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn apply(callback: impl Fn() -> Result<Vec<Timestamp>, String>) -> u32 {
                callback()
                    .map(|values| values.into_iter().map(|value| value.year()).sum())
                    .unwrap_or_default()
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded function parses");

        assert!(rendered.contains("match __boltffi_fallible . settle ()"));
        assert!(rendered.contains(&format!(
            "{} :: receive_return (__boltffi_success)",
            crosses_as("Vec < Timestamp >")
        )));
        assert!(!rendered.contains("timestamp_try_from_ffi"));
        assert!(!rendered.contains("Vec < i64 >"));
        assert!(!rendered.contains("take_packed_bytes"));
    }

    #[test]
    fn native_closure_param_receives_a_fallible_custom_invoke_return_as_its_representation() {
        let source = fallible_custom_closure_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn apply(callback: impl Fn() -> Result<Timestamp, String>) -> u32 {
                callback().map(|value| value.year()).unwrap_or_default()
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let rendered = tokens.to_string();

        assert!(rendered.contains(":: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: IntoRustReturn < Timestamp , { < Timestamp as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > >"));
        assert!(!rendered.contains("timestamp_try_from_ffi"));
        let registration = timestamp_registration();
        assert_generated_crate_checks(
            "native_closure_param_fallible_custom_return",
            quote! {
                pub struct Timestamp(i64);

                pub fn timestamp_into_ffi(value: &Timestamp) -> i64 {
                    value.0
                }

                pub fn timestamp_try_from_ffi(value: i64) -> Result<Timestamp, ()> {
                    Ok(Timestamp(value))
                }

                impl Timestamp {
                    fn year(&self) -> u32 {
                        self.0 as u32
                    }
                }

                #registration
                #tokens
            },
        );
    }

    #[test]
    fn wasm_closure_param_receives_a_fallible_custom_invoke_return_as_its_representation() {
        let source = fallible_custom_closure_param_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn apply(callback: impl Fn() -> Result<Timestamp, String>) -> u32 {
                callback().map(|value| value.year()).unwrap_or_default()
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded function parses");

        assert!(rendered.contains(
            "-> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: IntoRustReturn < Timestamp , { < Timestamp as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > >"
        ));
        assert!(rendered.contains(&format!(
            "{} :: receive_return (__boltffi_success)",
            crosses_as("Timestamp")
        )));
        assert!(!rendered.contains("timestamp_try_from_ffi"));
        assert!(!rendered.contains("wire :: decode :: < i64 , _ >"));
        assert!(!rendered.contains("MaybeUninit"));
    }

    #[test]
    fn native_async_function_hands_back_a_custom_as_its_representation() {
        let source = async_custom_return_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub async fn stamp() -> Timestamp {
                Timestamp(7)
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let rendered = tokens.to_string();

        assert!(rendered.contains(&format!("{} :: send_return", crosses_as("Timestamp"))));
        assert!(!rendered.contains("timestamp_into_ffi"));
        let registration = timestamp_registration();
        assert_generated_crate_checks(
            "native_async_custom_return",
            quote! {
                pub struct Timestamp(i64);

                pub fn timestamp_into_ffi(value: &Timestamp) -> i64 {
                    value.0
                }

                pub fn timestamp_try_from_ffi(value: i64) -> Result<Timestamp, ()> {
                    Ok(Timestamp(value))
                }

                const _: () = assert!(
                    <Timestamp as ::boltffi::__private::crossing::Crosses<_>>::KIND
                        == <i64 as ::boltffi::__private::crossing::Crosses<_>>::KIND
                );

                #registration
                #tokens
            },
        );
    }

    #[test]
    fn wasm_closure_param_expansion_decodes_string_invoke_return_from_its_buffer() {
        let source = string_closure_param_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn render(callback: impl Fn(String) -> String) -> u32 {
                callback("x".to_string()).len() as u32
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded wasm closure param parses");

        assert!(rendered.contains(
            "fn __boltffi_callback_closure____closure__string_to_string_call (handle : u32 , __boltffi_ffi_arg0 : :: boltffi :: __private :: crossing :: OutOfRustParam < String , { < String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: IntoRustReturn < String , { < String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "__boltffi_callback_closure____closure__string_to_string_call (__boltffi_callback_owner . handle ()"
        ));
        assert!(rendered.contains(
            "< String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return ("
        ));
        assert!(!rendered.contains("take_packed"));
    }

    #[test]
    fn native_closure_param_expansion_receives_optional_scalar_return() {
        let source = optional_scalar_closure_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn apply(callback: impl Fn() -> Option<i32>) -> i32 {
                callback().unwrap_or_default()
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded closure param parses");

        assert!(rendered.contains(
            "extern \"C\" fn (* mut :: core :: ffi :: c_void) -> :: boltffi :: __private :: crossing :: IntoRustReturn < Option < i32 > , { < Option < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "< Option < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return"
        ));
    }

    #[test]
    fn wasm_closure_param_expansion_decodes_optional_scalar_return() {
        let source = optional_scalar_closure_param_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn apply(callback: impl Fn() -> Option<i32>) -> i32 {
                callback().unwrap_or_default()
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded closure param parses");

        assert!(rendered.contains(
            "fn __boltffi_callback_closure____closure__to_opt_i32_call (handle : u32) -> :: boltffi :: __private :: crossing :: IntoRustReturn < Option < i32 > , { < Option < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "< Option < i32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return (__boltffi_result_value)"
        ));
    }

    #[test]
    fn native_closure_param_expansion_decodes_direct_vector_return() {
        let source = direct_vector_closure_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn apply(callback: impl Fn() -> Vec<u32>) -> u32 {
                callback().into_iter().sum()
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded closure param parses");

        assert!(rendered.contains(
            "extern \"C\" fn (* mut :: core :: ffi :: c_void) -> :: boltffi :: __private :: FfiBuf"
        ));
        assert!(rendered.contains(
            ":: boltffi :: __private :: crossing :: DirectVec :: < u32 > :: receive_bytes (__boltffi_bytes)"
        ));
    }

    #[test]
    fn native_closure_param_expansion_passes_direct_vector_argument() {
        let source = direct_vector_argument_closure_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn apply(callback: impl Fn(Vec<u32>) -> u32) -> u32 {
                callback(vec![1, 2, 3])
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded closure param parses");

        assert!(rendered.contains(
            "extern \"C\" fn (* mut :: core :: ffi :: c_void , :: boltffi :: __private :: crossing :: OutOfRustParam < Vec < u32 > , { < Vec < u32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: IntoRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "let ____boltffi_boltffi_arg0_lent = < Vec < u32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: lend (__boltffi_arg0) ;"
        ));
        assert!(rendered.contains(
            "__boltffi_callback_call (__boltffi_callback_owner . context () , < Vec < u32 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: lent_param (& ____boltffi_boltffi_arg0_lent))"
        ));
    }

    #[test]
    fn wasm_closure_param_expansion_decodes_direct_vector_return() {
        let source = direct_vector_closure_param_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn apply(callback: impl Fn() -> Vec<u32>) -> u32 {
                callback().into_iter().sum()
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded closure param parses");

        assert!(rendered.contains(
            "fn __boltffi_callback_closure____closure__to_vec_u32_call (handle : u32) -> :: boltffi :: __private :: FfiBuf"
        ));
        assert!(rendered.contains(
            ":: boltffi :: __private :: crossing :: DirectVec :: < u32 > :: receive_bytes (__boltffi_bytes)"
        ));
        assert!(!rendered.contains("take_return_slot_vec"));
    }

    #[test]
    fn native_closure_param_expansion_returns_fallible_void_result() {
        let source = fallible_closure_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn render(callback: impl Fn() -> Result<(), String>) {
                let _ = callback();
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded fallible closure param parses");

        assert!(
            rendered.contains("__boltffi_callback_call (__boltffi_callback_owner . context ())")
        );
        assert!(rendered.contains(
            "unsafe extern \"C\" fn (* mut :: core :: ffi :: c_void) -> :: boltffi :: __private :: FfiFallible < () >"
        ));
        assert!(rendered.contains(
            "match __boltffi_fallible . settle () { Ok (Ok (__boltffi_success)) => Ok (())"
        ));
        assert!(rendered.contains(
            ":: boltffi :: __private :: wire :: decode :: < String , _ > (__boltffi_error_bytes)"
        ));
    }

    #[test]
    fn wasm_closure_param_expansion_returns_fallible_void_result() {
        let source = fallible_closure_param_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn render(callback: impl Fn() -> Result<(), String>) {
                let _ = callback();
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded fallible closure param parses");

        assert!(rendered.contains(
            "fn __boltffi_callback_closure____closure__to_result_void_err_string_call (handle : u32) -> :: boltffi :: __private :: FfiFallible < () >"
        ));
        assert!(rendered.contains(
            "__boltffi_callback_closure____closure__to_result_void_err_string_call (__boltffi_callback_owner . handle ())"
        ));
        assert!(rendered.contains("Ok (Ok (__boltffi_success)) => Ok (())"));
        assert!(rendered.contains(
            ":: boltffi :: __private :: wire :: decode :: < String , _ > (__boltffi_error_bytes)"
        ));
        assert!(!rendered.contains("take_packed_bytes"));
    }

    #[test]
    fn native_closure_param_expansion_receives_fallible_direct_success_slot() {
        let source = fallible_i32_closure_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn render(callback: impl Fn() -> Result<i32, String>) {
                let _ = callback();
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded fallible closure param parses");

        assert!(rendered.contains(
            "extern \"C\" fn (* mut :: core :: ffi :: c_void) -> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: IntoRustReturn < i32 , { < i32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > >"
        ));
        assert!(rendered.contains("Ok (Ok (__boltffi_success)) => Ok (match unsafe { < i32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return (__boltffi_success) }"));
        assert!(rendered.contains(":: boltffi :: __private :: wire :: decode :: < String , _ >"));
    }

    #[test]
    fn wasm_closure_param_expansion_settles_fallible_encoded_success_from_one_slot() {
        let source = fallible_string_closure_param_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn render(callback: impl Fn() -> Result<String, String>) {
                let _ = callback();
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded fallible closure param parses");

        assert!(rendered.contains(
            "fn __boltffi_callback_closure____closure__to_result_string_err_string_call (handle : u32) -> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: IntoRustReturn < String , { < String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > >"
        ));
        assert!(rendered.contains("match __boltffi_fallible . settle ()"));
        assert!(rendered.contains("Ok (Ok (__boltffi_success)) => Ok (match unsafe { < String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_return (__boltffi_success) }"));
        assert!(rendered.contains(
            ":: boltffi :: __private :: wire :: decode :: < String , _ > (__boltffi_error_bytes)"
        ));
        assert!(!rendered.contains("MaybeUninit"));
        assert!(!rendered.contains("take_packed_bytes"));
    }

    #[test]
    fn native_closure_return_expansion_writes_owned_context_out_pointer() {
        let source = closure_return_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn make_callback() -> impl Fn(u32) -> u32 {
                |value| value + 1
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded closure return parses");
        let rendered = tokens.to_string();

        assert!(rendered.contains(
            "pub extern \"C\" fn boltffi_function_4demo13make_callback () -> :: boltffi :: __private :: FfiClosure < Option < unsafe extern \"C\" fn (* mut :: core :: ffi :: c_void , :: boltffi :: __private :: crossing :: IntoRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > > , Option < :: boltffi :: __private :: FfiRelease >>"
        ));
        assert!(rendered.contains(
            ":: boltffi :: __private :: FfiClosure :: present (:: boltffi :: __private :: FfiClosure :: new (__boltffi_make_callback_closure_call as unsafe extern \"C\" fn (* mut :: core :: ffi :: c_void , :: boltffi :: __private :: crossing :: IntoRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > , __boltffi_closure_context , __boltffi_make_callback_closure_release) ,)"
        ));
    }

    #[test]
    fn wasm_closure_return_expansion_exports_call_free_and_returns_handle() {
        let source = closure_return_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn make_callback() -> impl Fn(u32) -> u32 {
                |value| value + 1
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded closure return parses");
        let rendered = tokens.to_string();

        assert!(
            rendered
                .contains("pub extern \"C\" fn boltffi_function_4demo13make_callback () -> u32")
        );
        assert!(rendered.contains(
            "# [cfg (target_arch = \"wasm32\")] # [unsafe (no_mangle)] pub unsafe extern \"C\" fn boltffi_closure_function_4demo13make_callback_0_call (__boltffi_context : u32 , __boltffi_arg0 : :: boltffi :: __private :: crossing :: IntoRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "# [cfg (target_arch = \"wasm32\")] # [unsafe (no_mangle)] pub unsafe extern \"C\" fn boltffi_closure_function_4demo13make_callback_0_free (__boltffi_context : u32)"
        ));
        assert!(rendered.contains(
            "let __boltffi_result = self :: make_callback () ; Box :: into_raw (Box :: new (Box :: new (__boltffi_result) as Box < dyn Fn (u32) -> u32 + 'static >)) as usize as u32 }"
        ));
        assert!(!rendered.contains("__boltffi_return_out"));
    }

    #[test]
    fn native_async_boxed_closure_return_expansion_writes_owned_context_out_pointer() {
        let source = async_boxed_closure_return_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub async fn make_callback() -> Box<dyn Fn(u32) -> u32> {
                Box::new(|value| value + 1)
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded async closure return parses");
        let rendered = tokens.to_string();

        assert!(rendered.contains(
            "pub unsafe extern \"C\" fn boltffi_async_function_4demo13make_callback_complete"
        ));
        assert!(rendered.contains(
            "out_status : * mut :: boltffi :: __private :: FfiStatus ,) -> :: boltffi :: __private :: FfiClosure < Option < unsafe extern \"C\" fn (* mut :: core :: ffi :: c_void , :: boltffi :: __private :: crossing :: IntoRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > > , Option < :: boltffi :: __private :: FfiRelease >>"
        ));
        assert!(rendered.contains("__boltffi_make_callback_closure_call"));
        assert!(rendered.contains(":: boltffi :: __private :: FfiClosure :: absent ()"));
    }

    #[test]
    fn wasm_async_boxed_closure_return_expansion_completes_with_the_wasm_handle() {
        let source = async_boxed_closure_return_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub async fn make_callback() -> Box<dyn Fn(u32) -> u32> {
                Box::new(|value| value + 1)
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded async closure return parses");
        let rendered = tokens.to_string();

        assert!(rendered.contains(
            "pub unsafe extern \"C\" fn boltffi_async_function_4demo13make_callback_complete (handle : :: boltffi :: __private :: RustFutureHandle , out_status : * mut :: boltffi :: __private :: FfiStatus ,) -> u32"
        ));
        assert!(rendered.contains("boltffi_closure_"));
        assert!(
            rendered.contains("Box :: into_raw (Box :: new (__boltffi_result as Box < dyn Fn (u32) -> u32 + 'static >)) as usize as u32")
        );
        assert!(rendered.contains("* out_status = status ; } } 0u32"));
        assert!(!rendered.contains("__boltffi_return_out"));
    }

    #[test]
    fn wasm_closure_return_invoke_reads_direct_record_param_from_pointer() {
        let source = closure_return_with_record_param_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn make_callback() -> impl Fn(Point) -> u32 {
                |point| point.x as u32
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded closure return parses");
        let rendered = tokens.to_string();

        assert!(rendered.contains(
            "pub unsafe extern \"C\" fn boltffi_closure_function_4demo13make_callback_0_call (__boltffi_context : u32 , __boltffi_arg0 : :: boltffi :: __private :: crossing :: IntoRustParam < Point , { < Point as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "let __boltffi_arg0 = unsafe { < Point as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_param (__boltffi_arg0) }"
        ));
    }

    #[test]
    fn native_function_pointer_closure_return_expansion_boxes_pointer_context() {
        let source = function_pointer_closure_return_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn make_callback() -> fn(u32) -> u32 {
                fn increment(value: u32) -> u32 {
                    value + 1
                }
                increment
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded function-pointer closure parses");
        let rendered = tokens.to_string();

        assert!(rendered.contains(
            "unsafe extern \"C\" fn __boltffi_make_callback_closure_call (__boltffi_context : * mut :: core :: ffi :: c_void , __boltffi_arg0 : :: boltffi :: __private :: crossing :: IntoRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(
            rendered
                .contains("Box :: new (__boltffi_result) as Box < dyn Fn (u32) -> u32 + 'static >")
        );
        assert!(rendered.contains("-> :: boltffi :: __private :: FfiClosure < Option < unsafe extern \"C\" fn (* mut :: core :: ffi :: c_void , :: boltffi :: __private :: crossing :: IntoRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > > , Option < :: boltffi :: __private :: FfiRelease >>"));
    }

    #[test]
    fn wasm_function_pointer_closure_return_expansion_boxes_pointer_context() {
        let source = function_pointer_closure_return_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn make_callback() -> fn(u32) -> u32 {
                fn increment(value: u32) -> u32 {
                    value + 1
                }
                increment
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded function-pointer closure parses");
        let rendered = tokens.to_string();

        assert!(rendered.contains(
            "# [cfg (target_arch = \"wasm32\")] # [unsafe (no_mangle)] pub unsafe extern \"C\" fn boltffi_closure_function_4demo13make_callback_0_call (__boltffi_context : u32 , __boltffi_arg0 : :: boltffi :: __private :: crossing :: IntoRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "pub extern \"C\" fn boltffi_function_4demo13make_callback () -> u32 { let __boltffi_result = self :: make_callback () ; Box :: into_raw (Box :: new (Box :: new (__boltffi_result) as Box < dyn Fn (u32) -> u32 + 'static >)) as usize as u32 }"
        ));
    }

    #[test]
    fn native_closure_return_invoke_accepts_closure_parameter() {
        let source = closure_return_with_closure_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn make_runner() -> impl Fn(Box<dyn Fn(u32) -> u32>) -> u32 {
                |callback| callback(41)
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded nested closure return parses");
        let rendered = tokens.to_string();

        assert!(rendered.contains(
            "unsafe extern \"C\" fn __boltffi_make_runner_closure_call (__boltffi_context : * mut :: core :: ffi :: c_void , __boltffi_arg0_closure : :: boltffi :: __private :: FfiClosure < unsafe extern \"C\" fn (* mut :: core :: ffi :: c_void , :: boltffi :: __private :: crossing :: OutOfRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: IntoRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "let __boltffi_arg0 : Box < dyn Fn (u32) -> u32 > = Box :: new (move | __boltffi_arg0 : u32 |"
        ));
        assert!(
            rendered.contains(
                "__boltffi_arg0_call (__boltffi_arg0_owner . context () , < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: lent_param (& ____boltffi_boltffi_arg0_lent))"
            )
        );
    }

    #[test]
    fn wasm_closure_return_invoke_accepts_closure_parameter() {
        let source = closure_return_with_closure_param_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn make_runner() -> impl Fn(Box<dyn Fn(u32) -> u32>) -> u32 {
                |callback| callback(41)
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded nested closure return parses");
        let rendered = tokens.to_string();

        assert!(rendered.contains(
            "pub unsafe extern \"C\" fn boltffi_closure_function_4demo11make_runner_0_call (__boltffi_context : u32 , __boltffi_arg0 : u32) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "unsafe extern \"C\" { fn __boltffi_callback_closure____closure__u32_to_u32_call (handle : u32 , __boltffi_ffi_arg0 : :: boltffi :: __private :: crossing :: OutOfRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: IntoRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > ; fn __boltffi_callback_closure____closure__u32_to_u32_free (handle : u32) ; }"
        ));
        assert!(rendered.contains(
            "__boltffi_callback_closure____closure__u32_to_u32_call (__boltffi_arg0_owner . handle () , < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: lent_param (& ____boltffi_boltffi_arg0_lent))"
        ));
    }

    #[test]
    fn native_encoded_closure_return_invoke_decodes_arg_and_returns_buffer() {
        let source = string_closure_return_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn make_mapper() -> impl Fn(String) -> String {
                |value| value
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded encoded closure return parses");
        let rendered = tokens.to_string();

        assert!(rendered.contains(
            "unsafe extern \"C\" fn __boltffi_make_mapper_closure_call (__boltffi_context : * mut :: core :: ffi :: c_void , __boltffi_arg0 : :: boltffi :: __private :: crossing :: IntoRustParam < String , { < String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < String , { < String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains("let __boltffi_arg0 = unsafe { < String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_param (__boltffi_arg0) } ;"));
        assert!(rendered.contains(
            "< String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return ("
        ));
    }

    #[test]
    fn native_closure_return_invoke_hands_back_a_custom_as_its_representation() {
        let source = custom_closure_return_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn make_clock() -> impl Fn() -> Timestamp {
                || Timestamp::now()
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let rendered = tokens.to_string();
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded custom closure return parses");

        assert!(rendered.contains(
            "fn __boltffi_make_clock_closure_call (__boltffi_context : * mut :: core :: ffi :: c_void ,) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < Timestamp , { < Timestamp as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(&format!("{} :: send_return (", crosses_as("Timestamp"))));
        assert!(!rendered.contains("timestamp_into_ffi"));
        assert!(!rendered.contains("wire_encode"));
    }

    #[test]
    fn wasm_encoded_closure_return_invoke_decodes_arg_and_returns_buffer_by_value() {
        let source = string_closure_return_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn make_mapper() -> impl Fn(String) -> String {
                |value| value
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded encoded closure return parses");
        let rendered = tokens.to_string();

        assert!(rendered.contains(
            "# [cfg (target_arch = \"wasm32\")] # [unsafe (no_mangle)] pub unsafe extern \"C\" fn boltffi_closure_function_4demo11make_mapper_0_call (__boltffi_context : u32 , __boltffi_arg0 : :: boltffi :: __private :: crossing :: IntoRustParam < String , { < String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < String , { < String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains("let __boltffi_arg0 = unsafe { < String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: receive_param (__boltffi_arg0) } ;"));
        assert!(rendered.contains("let __boltffi_result = __boltffi_closure (__boltffi_arg0) ; < String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_result)"));
        assert!(!rendered.contains("into_packed"));
    }

    #[test]
    fn native_result_closure_return_expansion_writes_closure_in_fallible_slot() {
        let source = result_closure_return_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn try_make_callback() -> Result<Box<dyn Fn(u32) -> u32>, String> {
                Ok(Box::new(|value| value + 1))
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded closure result parses");
        let rendered = tokens.to_string();

        assert!(rendered.contains(
            "pub extern \"C\" fn boltffi_function_4demo17try_make_callback () -> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: FfiClosure < Option < unsafe extern \"C\" fn (* mut :: core :: ffi :: c_void , :: boltffi :: __private :: crossing :: IntoRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > > , Option < :: boltffi :: __private :: FfiRelease >> >"
        ));
        assert!(rendered.contains(
            ":: core :: result :: Result :: Ok (__boltffi_success) => { :: boltffi :: __private :: FfiFallible :: succeeded ({ let __boltffi_closure_context = Box :: into_raw (Box :: new (Box :: new (__boltffi_success) as Box < dyn Fn (u32) -> u32 + 'static >))"
        ));
        assert!(rendered.contains(
            ":: boltffi :: __private :: FfiClosure :: new (__boltffi_try_make_callback_closure_call as unsafe extern \"C\" fn (* mut :: core :: ffi :: c_void , :: boltffi :: __private :: crossing :: IntoRustParam < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >) -> :: boltffi :: __private :: crossing :: OutOfRustReturn < u32 , { < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > , __boltffi_closure_context , __boltffi_try_make_callback_closure_release)"
        ));
        assert!(rendered.contains(
            ":: core :: result :: Result :: Err (__boltffi_error) => { :: boltffi :: __private :: FfiFallible :: failed (:: boltffi :: __private :: FfiBuf :: from_vec (:: boltffi :: __private :: wire :: WireEncode :: < _ > :: into_wire_bytes (__boltffi_error))) }"
        ));
    }

    #[test]
    fn native_closure_return_invoke_returns_fallible_direct_success_slot() {
        let source = fallible_i32_closure_return_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn make_callback() -> impl Fn() -> Result<i32, String> {
                || Ok(7)
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded fallible closure invoke parses");
        let rendered = tokens.to_string();

        assert!(rendered.contains(
            "unsafe extern \"C\" fn __boltffi_make_callback_closure_call (__boltffi_context : * mut :: core :: ffi :: c_void ,) -> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: OutOfRustReturn < i32 , { < i32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > >"
        ));
        assert!(
            rendered
                .contains("let __boltffi_result = __boltffi_closure () ; match __boltffi_result")
        );
        assert!(rendered.contains(
            ":: core :: result :: Result :: Ok (__boltffi_success) => { :: boltffi :: __private :: FfiFallible :: succeeded (< i32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_success)) }"
        ));
        assert!(rendered.contains(
            ":: core :: result :: Result :: Err (__boltffi_error) => { :: boltffi :: __private :: FfiFallible :: failed (:: boltffi :: __private :: FfiBuf :: from_vec (:: boltffi :: __private :: wire :: WireEncode :: < _ > :: into_wire_bytes (__boltffi_error))) }"
        ));
    }

    #[test]
    fn wasm_closure_return_invoke_returns_fallible_encoded_success_in_one_slot() {
        let source = fallible_string_closure_return_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn make_mapper() -> impl Fn() -> Result<String, String> {
                || Ok("x".to_string())
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        syn::parse2::<syn::File>(tokens.clone()).expect("expanded fallible closure invoke parses");
        let rendered = tokens.to_string();

        assert!(rendered.contains(
            "# [cfg (target_arch = \"wasm32\")] # [unsafe (no_mangle)] pub unsafe extern \"C\" fn boltffi_closure_function_4demo11make_mapper_0_call (__boltffi_context : u32 ,) -> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: OutOfRustReturn < String , { < String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } > >"
        ));
        assert!(
            rendered
                .contains("let __boltffi_result = __boltffi_closure () ; match __boltffi_result")
        );
        assert!(rendered.contains(
            ":: core :: result :: Result :: Ok (__boltffi_success) => { :: boltffi :: __private :: FfiFallible :: succeeded (< String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_success)) }"
        ));
        assert!(rendered.contains(
            ":: core :: result :: Result :: Err (__boltffi_error) => { :: boltffi :: __private :: FfiFallible :: failed (:: boltffi :: __private :: FfiBuf :: from_vec (:: boltffi :: __private :: wire :: WireEncode :: < _ > :: into_wire_bytes (__boltffi_error))) }"
        ));
        assert!(!rendered.contains("__boltffi_success_out"));
        assert!(!rendered.contains("into_packed"));
    }

    #[test]
    fn wasm_borrowed_class_param_expansion_borrows_required_handle() {
        let source = borrowed_class_param_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn engine_id(engine: &Engine) -> u32 {
                7
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn engine_id(engine: &Engine) -> u32 {
                    7
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_function_4demo9engine_id(
                    engine: ::boltffi::__private::crossing::IntoRustRefParam<Engine, { <Engine as ::boltffi::__private::crossing::CrossesByRef<_>>::KIND }>
                ) -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let __boltffi_engine_storage = unsafe {
                        <Engine as ::boltffi::__private::crossing::CrossesByRef<_>>::hold(engine)
                    };
                    let __boltffi_engine_storage = match __boltffi_engine_storage {
                        Ok(value) => value,
                        Err(rejected) => {
                            rejected.record(stringify!(engine));
                            return < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: rejected_return () ;
                        }
                    };
                    let __boltffi_result =
                        self::engine_id(<Engine as ::boltffi::__private::crossing::CrossesByRef<_>>::borrow(&__boltffi_engine_storage));
                    <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(
                        __boltffi_result
                    )
                }
            }
            .to_string()
        );
    }

    #[test]
    fn native_result_class_string_expansion_returns_handle_in_fallible_slot() {
        let source = result_class_string_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn try_open() -> Result<Engine, String> {
                Ok(Engine)
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn try_open () -> Result < Engine , String > {
                Ok (Engine) }
                # [unsafe (no_mangle)] pub extern "C" fn boltffi_function_4demo8try_open () -> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: OutOfRustReturn < Engine , {
                < Engine as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND }
                > > {
                let __boltffi_result = self :: try_open () ;
                match __boltffi_result {
                :: core :: result :: Result :: Ok (__boltffi_success) => {
                :: boltffi :: __private :: FfiFallible :: succeeded (< Engine as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_success)) }
                :: core :: result :: Result :: Err (__boltffi_error) => {
                :: boltffi :: __private :: FfiFallible :: failed (:: boltffi :: __private :: FfiBuf :: from_vec (:: boltffi :: __private :: wire :: WireEncode :: < _ > :: into_wire_bytes (__boltffi_error))) }
                } }
            }
            .to_string()
        );
    }

    #[test]
    fn wasm_option_i32_param_expansion_decodes_nan_sentinel_scalar() {
        let source = option_i32_param_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn set_count(count: Option<i32>) {}
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn set_count(count: Option<i32>) {}
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_function_4demo9set_count(
                    count: ::boltffi::__private::crossing::IntoRustParam<Option<i32>, { <Option<i32> as ::boltffi::__private::crossing::Crosses<_>>::KIND }>
                ) -> ::boltffi::__private::FfiStatus {
                    let count = unsafe {
                        <Option<i32> as ::boltffi::__private::crossing::Crosses<_>>::receive_param(count)
                    };
                    let count = match count {
                        Ok(value) => value,
                        Err(rejected) => {
                            rejected.record(stringify!(count));
                            return ::boltffi::__private::FfiStatus::INVALID_ARG;
                        }
                    };
                    self::set_count(count);
                    ::boltffi::__private::FfiStatus::OK
                }
            }
            .to_string()
        );
    }

    #[test]
    fn native_vec_u32_param_expansion_receives_one_span() {
        let source = vec_u32_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn sum(values: Vec<u32>) -> u32 {
                values.into_iter().sum()
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn sum(values: Vec<u32>) -> u32 {
                    values.into_iter().sum()
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_function_4demo3sum(
                    values: ::boltffi::__private::crossing::IntoRustParam<Vec<u32>, { <Vec<u32> as ::boltffi::__private::crossing::Crosses<_>>::KIND }>
                ) -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let values = unsafe {
                        <Vec<u32> as ::boltffi::__private::crossing::Crosses<_>>::receive_param(
                            values
                        )
                    };
                    let values = match values {
                        Ok(value) => value,
                        Err(rejected) => {
                            rejected.record(stringify!(values));
                            return < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: rejected_return () ;
                        }
                    };
                    let __boltffi_result = self::sum(values);
                    <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(
                        __boltffi_result
                    )
                }
            }
            .to_string()
        );
    }

    #[test]
    fn native_vec_record_param_expansion_receives_one_span() {
        let source = vec_point_param_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn count_points(points: Vec<Point>) -> u32 {
                points.len() as u32
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn count_points(points: Vec<Point>) -> u32 {
                    points.len() as u32
                }
                #[unsafe(no_mangle)]
                pub unsafe extern "C" fn boltffi_function_4demo12count_points(
                    points: ::boltffi::__private::crossing::IntoRustParam<Vec<Point>, { <Vec<Point> as ::boltffi::__private::crossing::Crosses<_>>::KIND }>
                ) -> ::boltffi::__private::crossing::OutOfRustReturn<u32, { <u32 as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let points = unsafe {
                        <Vec<Point> as ::boltffi::__private::crossing::Crosses<_>>::receive_param(
                            points
                        )
                    };
                    let points = match points {
                        Ok(value) => value,
                        Err(rejected) => {
                            rejected.record(stringify!(points));
                            return < u32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: rejected_return () ;
                        }
                    };
                    let __boltffi_result = self::count_points(points);
                    <u32 as ::boltffi::__private::crossing::Crosses<_>>::send_return(
                        __boltffi_result
                    )
                }
            }
            .to_string()
        );
    }

    #[test]
    fn direct_record_return_expansion_packs_passable_output() {
        let source = direct_record_return_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn origin() -> Point {
                Point { x: 0.0 }
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn origin() -> Point {
                    Point { x: 0.0 }
                }
                #[unsafe(no_mangle)]
                pub extern "C" fn boltffi_function_4demo6origin()
                -> ::boltffi::__private::crossing::OutOfRustReturn<Point, { <Point as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let __boltffi_result = self::origin();
                    <Point as ::boltffi::__private::crossing::Crosses<_>>::send_return(
                        __boltffi_result
                    )
                }
            }
            .to_string()
        );
    }

    #[test]
    fn wasm_direct_record_return_expansion_returns_the_record_by_value() {
        let source = direct_record_return_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn origin() -> Point {
                Point { x: 0.0 }
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn origin() -> Point {
                    Point { x: 0.0 }
                }
                #[unsafe(no_mangle)]
                pub extern "C" fn boltffi_function_4demo6origin(
                ) -> ::boltffi::__private::crossing::OutOfRustReturn<Point, { <Point as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let __boltffi_result = self::origin();
                    <Point as ::boltffi::__private::crossing::Crosses<_>>::send_return(__boltffi_result)
                }
            }
            .to_string()
        );
    }

    #[test]
    fn native_result_i32_string_expansion_returns_one_fallible_slot() {
        let source = result_i32_string_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn try_count() -> Result<i32, String> {
                Ok(7)
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn try_count () -> Result < i32 , String > {
                Ok (7) }
                # [unsafe (no_mangle)] pub extern "C" fn boltffi_function_4demo9try_count () -> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: OutOfRustReturn < i32 , {
                < i32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND }
                > > {
                let __boltffi_result = self :: try_count () ;
                match __boltffi_result {
                :: core :: result :: Result :: Ok (__boltffi_success) => {
                :: boltffi :: __private :: FfiFallible :: succeeded (< i32 as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_success)) }
                :: core :: result :: Result :: Err (__boltffi_error) => {
                :: boltffi :: __private :: FfiFallible :: failed (:: boltffi :: __private :: FfiBuf :: from_vec (:: boltffi :: __private :: wire :: WireEncode :: < _ > :: into_wire_bytes (__boltffi_error))) }
                } }
            }
            .to_string()
        );
    }

    #[test]
    fn wasm_result_unit_string_expansion_returns_a_unit_fallible_slot() {
        let source = result_unit_string_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn try_ping() -> Result<(), String> {
                Ok(())
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn try_ping () -> Result < () , String > {
                Ok (()) }
                # [unsafe (no_mangle)] pub extern "C" fn boltffi_function_4demo8try_ping () -> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: OutOfRustReturn < () , {
                < () as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND }
                > > {
                let __boltffi_result = self :: try_ping () ;
                match __boltffi_result {
                :: core :: result :: Result :: Ok (__boltffi_success) => {
                :: boltffi :: __private :: FfiFallible :: succeeded (< () as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_success)) }
                :: core :: result :: Result :: Err (__boltffi_error) => {
                :: boltffi :: __private :: FfiFallible :: failed (:: boltffi :: __private :: FfiBuf :: from_vec (:: boltffi :: __private :: wire :: WireEncode :: < _ > :: into_wire_bytes (__boltffi_error))) }
                } }
            }
            .to_string()
        );
    }

    #[test]
    fn wasm_result_string_string_expansion_returns_one_fallible_slot() {
        let source = result_string_string_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn try_greet() -> Result<String, String> {
                Ok(String::from("hello"))
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn try_greet () -> Result < String , String > {
                Ok (String :: from ("hello")) }
                # [unsafe (no_mangle)] pub extern "C" fn boltffi_function_4demo9try_greet () -> :: boltffi :: __private :: FfiFallible < :: boltffi :: __private :: crossing :: OutOfRustReturn < String , {
                < String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND }
                > > {
                let __boltffi_result = self :: try_greet () ;
                match __boltffi_result {
                :: core :: result :: Result :: Ok (__boltffi_success) => {
                :: boltffi :: __private :: FfiFallible :: succeeded (< String as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_success)) }
                :: core :: result :: Result :: Err (__boltffi_error) => {
                :: boltffi :: __private :: FfiFallible :: failed (:: boltffi :: __private :: FfiBuf :: from_vec (:: boltffi :: __private :: wire :: WireEncode :: < _ > :: into_wire_bytes (__boltffi_error))) }
                } }
            }
            .to_string()
        );
    }

    #[test]
    fn native_option_i32_return_expansion_returns_one_option_slot() {
        let source = option_i32_return_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn maybe_count() -> Option<i32> {
                Some(7)
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn maybe_count() -> Option<i32> {
                    Some(7)
                }
                #[unsafe(no_mangle)]
                pub extern "C" fn boltffi_function_4demo11maybe_count() -> ::boltffi::__private::crossing::OutOfRustReturn<Option<i32>, { <Option<i32> as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let __boltffi_result = self::maybe_count();
                    <Option<i32> as ::boltffi::__private::crossing::Crosses<_>>::send_return(__boltffi_result)
                }
            }
            .to_string()
        );
    }

    #[test]
    fn wasm_async_option_c_style_enum_return_crosses_as_the_enum_declares() {
        let source = async_option_status_return_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub async fn maybe_status() -> Option<Status> {
                Some(Status::Ready)
            }
        };

        let function =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let enumeration = expand_enumeration(&source, &expansion, &source.enums[0])
            .expect("expanded enum")
            .to_string();
        let function = function.to_string();

        assert!(
            function.contains(
                "< Option < Status > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_result)"
            ),
            "async optional enum return must cross through the option: {function}"
        );
        assert!(
            enumeration.contains(
                "impl :: boltffi :: __private :: crossing :: CrossesInOption < Status > for Status { type As = :: boltffi :: __private :: crossing :: OptionalEnum < Status > ; }"
            ),
            "a C-style enum must return its option in the slot of its discriminant on wasm32: {enumeration}"
        );
    }

    #[test]
    fn wasm_option_i32_return_expansion_returns_nan_sentinel_scalar() {
        let source = option_i32_return_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn maybe_count() -> Option<i32> {
                Some(7)
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn maybe_count() -> Option<i32> {
                    Some(7)
                }
                #[unsafe(no_mangle)]
                pub extern "C" fn boltffi_function_4demo11maybe_count(
                ) -> ::boltffi::__private::crossing::OutOfRustReturn<Option<i32>, { <Option<i32> as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let __boltffi_result = self::maybe_count();
                    <Option<i32> as ::boltffi::__private::crossing::Crosses<_>>::send_return(__boltffi_result)
                }
            }
            .to_string()
        );
    }

    #[test]
    fn wasm_option_f64_return_expansion_tracks_nan_presence() {
        let source = option_f64_return_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn maybe_ratio() -> Option<f64> {
                Some(7.0)
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");
        let rendered = tokens.to_string();

        assert!(rendered.contains(
            "extern \"C\" fn boltffi_function_4demo11maybe_ratio () -> :: boltffi :: __private :: crossing :: OutOfRustReturn < Option < f64 > , { < Option < f64 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: KIND } >"
        ));
        assert!(rendered.contains(
            "< Option < f64 > as :: boltffi :: __private :: crossing :: Crosses < _ >> :: send_return (__boltffi_result)"
        ));
    }

    #[test]
    fn native_vec_i32_return_expansion_sends_direct_vector_buffer() {
        let source = vec_i32_return_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn numbers() -> Vec<i32> {
                vec![1, 2, 3]
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn numbers() -> Vec<i32> {
                    vec![1, 2, 3]
                }
                #[unsafe(no_mangle)]
                pub extern "C" fn boltffi_function_4demo7numbers()
                    -> ::boltffi::__private::crossing::OutOfRustReturn<Vec<i32>, { <Vec<i32> as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let __boltffi_result = self::numbers();
                    <Vec<i32> as ::boltffi::__private::crossing::Crosses<_>>::send_return(
                        __boltffi_result
                    )
                }
            }
            .to_string()
        );
    }

    #[test]
    fn wasm_vec_i32_return_expansion_returns_the_vector_buffer_by_value() {
        let source = vec_i32_return_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn numbers() -> Vec<i32> {
                vec![1, 2, 3]
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn numbers() -> Vec<i32> {
                    vec![1, 2, 3]
                }
                #[unsafe(no_mangle)]
                pub extern "C" fn boltffi_function_4demo7numbers(
                ) -> ::boltffi::__private::crossing::OutOfRustReturn<Vec<i32>, { <Vec<i32> as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let __boltffi_result = self::numbers();
                    <Vec<i32> as ::boltffi::__private::crossing::Crosses<_>>::send_return(__boltffi_result)
                }
            }
            .to_string()
        );
    }

    #[test]
    fn native_string_return_expansion_returns_buffer() {
        let source = string_return_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn greet() -> String {
                String::from("hello")
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn greet() -> String {
                    String::from("hello")
                }
                #[unsafe(no_mangle)]
                pub extern "C" fn boltffi_function_4demo5greet()
                -> ::boltffi::__private::crossing::OutOfRustReturn<String, { <String as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let __boltffi_result = self::greet();
                    <String as ::boltffi::__private::crossing::Crosses<_>>::send_return(
                        __boltffi_result
                    )
                }
            }
            .to_string()
        );
    }

    #[test]
    fn wasm_string_return_expansion_returns_the_buffer_by_value() {
        let source = string_return_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn greet() -> String {
                String::from("hello")
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn greet() -> String {
                    String::from("hello")
                }
                #[unsafe(no_mangle)]
                pub extern "C" fn boltffi_function_4demo5greet(
                ) -> ::boltffi::__private::crossing::OutOfRustReturn<String, { <String as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let __boltffi_result = self::greet();
                    <String as ::boltffi::__private::crossing::Crosses<_>>::send_return(__boltffi_result)
                }
            }
            .to_string()
        );
    }

    #[test]
    fn native_bytes_return_expansion_keeps_wire_framing() {
        let source = bytes_return_contract();
        let lowered = lower_with_declarations::<Native>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn payload() -> Vec<u8> {
                vec![1, 2, 3]
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn payload() -> Vec<u8> {
                    vec![1, 2, 3]
                }
                #[unsafe(no_mangle)]
                pub extern "C" fn boltffi_function_4demo7payload()
                -> ::boltffi::__private::crossing::OutOfRustReturn<Vec<u8>, { <Vec<u8> as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let __boltffi_result = self::payload();
                    <Vec<u8> as ::boltffi::__private::crossing::Crosses<_>>::send_return(
                        __boltffi_result
                    )
                }
            }
            .to_string()
        );
    }

    #[test]
    fn wasm_bytes_return_expansion_hands_back_the_buffer_unframed() {
        let source = bytes_return_contract();
        let lowered = lower_with_declarations::<Wasm32>(&boltffi_testing::compiled(source.clone()))
            .expect("lowered bindings");
        let expansion = Expansion::new(&lowered);
        let syntax = syn::parse_quote! {
            pub fn payload() -> Vec<u8> {
                vec![1, 2, 3]
            }
        };

        let tokens =
            expand_function(&expansion, &source.functions[0], syntax).expect("expanded function");

        assert_eq!(
            expansion_string(&tokens),
            quote! {
                pub fn payload() -> Vec<u8> {
                    vec![1, 2, 3]
                }
                #[unsafe(no_mangle)]
                pub extern "C" fn boltffi_function_4demo7payload(
                ) -> ::boltffi::__private::crossing::OutOfRustReturn<Vec<u8>, { <Vec<u8> as ::boltffi::__private::crossing::Crosses<_>>::KIND }> {
                    let __boltffi_result = self::payload();
                    <Vec<u8> as ::boltffi::__private::crossing::Crosses<_>>::send_return(__boltffi_result)
                }
            }
            .to_string()
        );
    }
}
