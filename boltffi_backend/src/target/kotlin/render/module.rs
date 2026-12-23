use std::collections::HashSet;

use askama::Template as AskamaTemplate;

use boltffi_binding::{BuiltinType, DeclarationRef, Native, Walk};

use crate::{
    bridge::jni::JniBridgeContract,
    core::{
        Diagnostic, Error, FilePath, GeneratedFile, GeneratedOutput, RenderContext,
        RenderedDeclaration, Result,
    },
    target::kotlin::{
        KotlinApiStyle, KotlinHost, KotlinPackage, KotlinTimeTypes,
        render::{
            closure::Closures,
            native::{NativeFunction, NativeMethods},
            native_library_loader::NativeLibraryLoader,
        },
    },
};

#[derive(AskamaTemplate)]
#[template(path = "target/kotlin/module.kt", escape = "none")]
struct ModuleTemplate {
    package: KotlinPackage,
    native_library_loader: String,
    runtime: String,
    closures: String,
    native_functions: Vec<NativeFunction>,
    declarations: String,
    async_runtime: bool,
    stream_runtime: bool,
}

#[derive(AskamaTemplate)]
#[template(path = "target/kotlin/runtime.kt", escape = "none")]
struct RuntimeTemplate {
    record_vectors: bool,
}

#[derive(AskamaTemplate)]
#[template(path = "target/kotlin/runtime/result.kt", escape = "none")]
struct ResultRuntimeTemplate;

#[derive(AskamaTemplate, Clone, Copy, Debug, Default, Eq, PartialEq)]
#[template(path = "target/kotlin/runtime/builtin.kt", escape = "none")]
struct BuiltinRuntimeTemplate {
    duration: bool,
    instant: bool,
    uuid: bool,
    uri: bool,
    kotlin_time: bool,
}

#[derive(AskamaTemplate)]
#[template(path = "target/kotlin/runtime/async.kt", escape = "none")]
struct AsyncRuntimeTemplate;

#[derive(AskamaTemplate)]
#[template(path = "target/kotlin/runtime/stream.kt", escape = "none")]
struct StreamRuntimeTemplate;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct RuntimeFeatures {
    asynchronous: bool,
    streaming: bool,
    builtins: BuiltinRuntimeTemplate,
    result: bool,
    record_vectors: bool,
}

pub struct Module<'host, 'bridge, 'decl> {
    host: &'host KotlinHost,
    bridge: &'bridge JniBridgeContract,
    context: &'decl RenderContext<'decl, Native>,
    declarations: Vec<RenderedDeclaration<'decl, Native>>,
}

impl<'host, 'bridge, 'decl> Module<'host, 'bridge, 'decl> {
    pub fn new(
        host: &'host KotlinHost,
        bridge: &'bridge JniBridgeContract,
        context: &'decl RenderContext<'decl, Native>,
        declarations: Vec<RenderedDeclaration<'decl, Native>>,
    ) -> Self {
        Self {
            host,
            bridge,
            context,
            declarations,
        }
    }

    pub fn render(self) -> Result<GeneratedOutput> {
        let diagnostics = self.diagnostics();
        let native_functions = self.native_functions()?;
        let closures = self.closures()?;
        let declarations = self.declarations()?;
        let features = RuntimeFeatures::from_declarations(&self.declarations, self.host.time_types);
        let contents = ModuleTemplate {
            package: self.host.package().clone(),
            native_library_loader: NativeLibraryLoader::new(self.host.native_libraries())
                .render()?,
            runtime: Runtime::new(features).render()?,
            closures,
            native_functions,
            declarations,
            async_runtime: features.asynchronous,
            stream_runtime: features.streaming,
        }
        .render()?;
        Ok(GeneratedOutput::new(
            vec![GeneratedFile::new(
                FilePath::new(self.host.file().path(self.host.package()))?,
                contents,
            )],
            diagnostics,
        ))
    }

    fn native_functions(&self) -> Result<Vec<NativeFunction>> {
        let methods = NativeMethods::new(self.bridge);
        let functions = self
            .declarations
            .iter()
            .map(|declaration| match declaration.declaration() {
                DeclarationRef::Function(function) => methods.function(function),
                DeclarationRef::Record(record) => methods.record(record),
                DeclarationRef::Enum(enumeration) => methods.enumeration(enumeration),
                DeclarationRef::Class(class) => methods.class(class),
                DeclarationRef::Callback(callback) => methods.callback(callback),
                DeclarationRef::Stream(stream) => methods.stream(stream),
                DeclarationRef::Constant(constant) => methods.constant(constant),
                _ => Ok(Vec::new()),
            })
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .flatten()
            .chain(methods.callback_handle_lifecycle()?)
            .chain(methods.callback_completions()?)
            .collect::<Vec<_>>();
        Self::unique_native_functions(functions)
    }

    fn closures(&self) -> Result<String> {
        Ok(
            Closures::from_declarations(&self.declarations, self.host, self.bridge, self.context)?
                .render()?
                .into_iter()
                .collect::<Vec<_>>()
                .join("\n\n"),
        )
    }

    fn unique_native_functions(functions: Vec<NativeFunction>) -> Result<Vec<NativeFunction>> {
        let mut names = HashSet::new();
        functions
            .into_iter()
            .try_fold(Vec::new(), |mut unique, function| {
                if names.insert(function.name().clone()) {
                    unique.push(function);
                    Ok(unique)
                } else {
                    Err(Error::KotlinNameCollision {
                        scope: "Native".to_owned(),
                        name: function.name().to_string(),
                    })
                }
            })
    }

    fn functions(&self) -> Result<Vec<String>> {
        self.primary_chunks(|declaration| {
            matches!(declaration.declaration(), DeclarationRef::Function(_))
        })
    }

    fn records(&self) -> Result<Vec<String>> {
        self.primary_chunks(|declaration| {
            matches!(declaration.declaration(), DeclarationRef::Record(_))
        })
    }

    fn enumerations(&self) -> Result<Vec<String>> {
        self.primary_chunks(|declaration| {
            matches!(declaration.declaration(), DeclarationRef::Enum(_))
        })
    }

    fn classes(&self) -> Result<Vec<String>> {
        self.primary_chunks(|declaration| {
            matches!(declaration.declaration(), DeclarationRef::Class(_))
        })
    }

    fn callbacks(&self) -> Result<Vec<String>> {
        self.primary_chunks(|declaration| {
            matches!(declaration.declaration(), DeclarationRef::Callback(_))
        })
    }

    fn streams(&self) -> Result<Vec<String>> {
        self.primary_chunks(|declaration| {
            matches!(declaration.declaration(), DeclarationRef::Stream(_))
        })
    }

    fn constants(&self) -> Result<Vec<String>> {
        self.primary_chunks(|declaration| {
            matches!(declaration.declaration(), DeclarationRef::Constant(_))
        })
    }

    fn custom_types(&self) -> Result<Vec<String>> {
        self.primary_chunks(|declaration| {
            matches!(declaration.declaration(), DeclarationRef::CustomType(_))
        })
    }

    fn api_declarations(&self, declarations: String) -> String {
        match self.host.api_layout() {
            KotlinApiStyle::TopLevel => declarations,
            KotlinApiStyle::ModuleObject => format!(
                "object {} {{\n{}\n}}",
                self.host.file(),
                Self::indent_declarations(declarations)
            ),
        }
    }

    fn indent_declarations(declarations: String) -> String {
        declarations
            .lines()
            .map(|line| match line.is_empty() {
                true => String::new(),
                false => format!("    {line}"),
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn declarations(&self) -> Result<String> {
        match self.host.api_layout() {
            KotlinApiStyle::TopLevel => self.all_declarations(),
            KotlinApiStyle::ModuleObject => {
                let callbacks = self.callbacks()?.join("\n\n");
                let declarations = self.api_declarations(self.object_declarations()?);
                Ok([callbacks, declarations]
                    .into_iter()
                    .filter(|chunk| !chunk.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n\n"))
            }
        }
    }

    fn all_declarations(&self) -> Result<String> {
        Ok(Self::join_declarations([
            self.custom_types()?,
            self.records()?,
            self.enumerations()?,
            self.callbacks()?,
            self.classes()?,
            self.streams()?,
            self.constants()?,
            self.functions()?,
        ]))
    }

    fn object_declarations(&self) -> Result<String> {
        Ok(Self::join_declarations([
            self.custom_types()?,
            self.records()?,
            self.enumerations()?,
            self.classes()?,
            self.streams()?,
            self.constants()?,
            self.functions()?,
        ]))
    }

    fn join_declarations<const COUNT: usize>(groups: [Vec<String>; COUNT]) -> String {
        groups
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    fn primary_chunks(
        &self,
        include: impl Fn(&RenderedDeclaration<'decl, Native>) -> bool,
    ) -> Result<Vec<String>> {
        self.declarations
            .iter()
            .filter(|declaration| {
                let chunk = declaration.emitted().primary_chunk();
                include(declaration) && !chunk.is_empty()
            })
            .map(Self::primary_chunk)
            .collect()
    }

    fn primary_chunk(declaration: &RenderedDeclaration<'decl, Native>) -> Result<String> {
        Ok(declaration
            .emitted()
            .primary_chunk()
            .as_str()
            .trim_end()
            .to_owned())
    }

    fn diagnostics(&self) -> Vec<Diagnostic> {
        self.declarations
            .iter()
            .flat_map(|declaration| declaration.emitted().diagnostics().iter().cloned())
            .collect()
    }
}

struct Runtime {
    features: RuntimeFeatures,
}

impl Runtime {
    fn new(features: RuntimeFeatures) -> Self {
        Self { features }
    }

    fn render(self) -> Result<String> {
        let mut blocks = vec![
            RuntimeTemplate {
                record_vectors: self.features.record_vectors,
            }
            .render()?,
        ];
        if self.features.asynchronous {
            blocks.push(AsyncRuntimeTemplate.render()?);
        }
        if self.features.streaming {
            blocks.push(StreamRuntimeTemplate.render()?);
        }
        let builtins = self.features.builtins.render()?;
        if !builtins.trim().is_empty() {
            blocks.push(builtins.trim().to_owned());
        }
        if self.features.result {
            blocks.push(ResultRuntimeTemplate.render()?);
        }
        Ok(blocks.join("\n\n"))
    }
}

impl RuntimeFeatures {
    fn from_declarations(
        declarations: &[RenderedDeclaration<'_, Native>],
        time_types: KotlinTimeTypes,
    ) -> Self {
        let uses = |kind| {
            declarations
                .iter()
                .any(|declaration| declaration.declaration().uses_builtin_codec(kind))
        };
        Self {
            asynchronous: declarations.iter().any(|declaration| {
                declaration.declaration().uses_async_execution()
                    || matches!(declaration.declaration(), DeclarationRef::Stream(_))
            }),
            streaming: declarations
                .iter()
                .any(|declaration| matches!(declaration.declaration(), DeclarationRef::Stream(_))),
            builtins: BuiltinRuntimeTemplate {
                duration: uses(BuiltinType::Duration),
                instant: uses(BuiltinType::SystemTime),
                uuid: uses(BuiltinType::Uuid),
                uri: uses(BuiltinType::Url),
                kotlin_time: time_types == KotlinTimeTypes::Kotlin,
            },
            result: declarations
                .iter()
                .any(|declaration| declaration.declaration().uses_result_codec()),
            record_vectors: declarations
                .iter()
                .any(|declaration| declaration.declaration().uses_direct_record_vector()),
        }
    }
}
