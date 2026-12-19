use std::collections::BTreeSet;

use askama::Template;
use boltffi_binding::{
    Bindings, CanonicalName, DeclarationId, DeclarationRef, EnumDecl, Native, native,
};

use crate::{
    core::Result,
    target::java::{JavaHost, name_style::Name},
};

// Only exported futures enter BoltFfiAsync.call. Streams and Rust-owned
// callbacks have different completion protocols. Overloads forward to the
// same callable, so each has exactly one slot regardless of Java arity.
fn operations(
    bindings: &Bindings<Native>,
) -> impl Iterator<
    Item = (
        Option<DeclarationId>,
        &CanonicalName,
        &native::AsyncProtocol,
    ),
> {
    bindings.decls().iter().flat_map(|decl| {
        let declaration = DeclarationRef::from(decl);
        let (function, initializers, methods) = match declaration {
            DeclarationRef::Function(f) => (Some(f), &[][..], &[][..]),
            DeclarationRef::Class(c) => (None, c.initializers(), c.methods()),
            DeclarationRef::Record(r) => (None, r.initializers(), r.methods()),
            DeclarationRef::Enum(e) => (None, e.initializers(), e.methods()),
            _ => (None, &[][..], &[][..]),
        };
        let owner = function.is_none().then(|| declaration.id());
        function
            .into_iter()
            .map(|f| (f.name(), f.callable()))
            .chain(initializers.iter().map(|i| (i.name(), i.callable())))
            .chain(methods.iter().map(|m| (m.name(), m.callable())))
            .filter_map(move |(name, signature)| {
                signature
                    .execution()
                    .map(|protocol| (owner, name, protocol))
            })
    })
}

pub(super) fn operation_index(
    bindings: &Bindings<Native>,
    protocol: &native::AsyncProtocol,
) -> Result<usize> {
    operations(bindings)
        .position(|(_, _, candidate)| candidate == protocol)
        .ok_or_else(|| {
            JavaHost::broken_bridge_contract("Java async call has an exported operation")
        })
}

fn available(names: &BTreeSet<String>, preferred: &str, fallback: &str) -> String {
    if !names.contains(preferred) {
        return preferred.to_owned();
    }
    if !names.contains(fallback) {
        return fallback.to_owned();
    }
    (2..)
        .map(|n| format!("{fallback}{n}"))
        .find(|name| !names.contains(name))
        .expect("finite set of Java names")
}

struct TypeNames {
    used: BTreeSet<String>,
    operation: String,
    group: String,
}

impl TypeNames {
    fn new(host: &JavaHost, bindings: &Bindings<Native>) -> Result<Self> {
        let mut used = BTreeSet::from([host.file().as_str().to_owned()]);
        for decl in bindings.decls() {
            let name = match DeclarationRef::from(decl) {
                DeclarationRef::Record(r) => r.name(),
                DeclarationRef::Class(c) => c.name(),
                DeclarationRef::Enum(e) => e.name(),
                DeclarationRef::Callback(c) => c.name(),
                _ => continue,
            };
            used.insert(
                Name::new(name)
                    .type_name(host.java_version())?
                    .as_str()
                    .to_owned(),
            );
        }
        Ok(Self {
            operation: available(&used, "AsyncOperation", "BoltFfiAsyncOperation"),
            group: available(&used, "AsyncOperationGroup", "BoltFfiAsyncOperationGroup"),
            used,
        })
    }
}

pub(super) struct AsyncApi {
    pub operation_count: usize,
    pub configure_executor: String,
    pub configure: String,
    pub with_executor: String,
    pub config: String,
    pub builder: String,
    pub operation: String,
    pub group: String,
    pub namespace: Option<AsyncNamespace>,
}

impl AsyncApi {
    pub fn new(host: &JavaHost, bindings: &Bindings<Native>) -> Result<Option<Self>> {
        let operation_count = operations(bindings).count();
        if operation_count == 0 {
            return Ok(None);
        }
        let mut functions = BTreeSet::new();
        for decl in bindings.decls() {
            if let DeclarationRef::Function(f) = DeclarationRef::from(decl) {
                functions.insert(
                    Name::new(f.name())
                        .function(host.java_version())?
                        .as_str()
                        .to_owned(),
                );
            }
        }
        let types = TypeNames::new(host, bindings)?;
        let namespace = AsyncNamespace::new(host, bindings, None, &types)?;
        Ok(Some(Self {
            operation_count,
            configure_executor: available(
                &functions,
                "configureAsyncExecutor",
                "configureBoltFfiAsyncExecutor",
            ),
            configure: available(&functions, "configureAsync", "configureBoltFfiAsync"),
            with_executor: available(&functions, "withAsyncExecutor", "withBoltFfiAsyncExecutor"),
            config: available(&types.used, "AsyncConfig", "BoltFfiAsyncConfig"),
            builder: available(&types.used, "Builder", "AsyncConfigBuilder"),
            operation: types.operation,
            group: types.group,
            namespace,
        }))
    }
}

#[derive(Template)]
#[template(path = "target/java/async_namespace.java", escape = "none")]
pub(crate) struct AsyncNamespace {
    name: String,
    operation: String,
    group: String,
    fields: Vec<(String, usize)>,
}

impl AsyncNamespace {
    pub fn for_owner(
        host: &JavaHost,
        bindings: &Bindings<Native>,
        decl: DeclarationRef<'_, Native>,
    ) -> Result<Option<Self>> {
        if !decl.uses_async_execution() {
            return Ok(None);
        }
        let mut types = TypeNames::new(host, bindings)?;
        if let DeclarationRef::Enum(EnumDecl::Data(e)) = decl {
            for variant in e.variants() {
                types.used.insert(
                    Name::new(variant.name())
                        .variant(host.java_version())?
                        .as_str()
                        .to_owned(),
                );
            }
        }
        Self::new(host, bindings, Some(decl.id()), &types)
    }

    fn new(
        host: &JavaHost,
        bindings: &Bindings<Native>,
        owner: Option<DeclarationId>,
        types: &TypeNames,
    ) -> Result<Option<Self>> {
        let mut fields = Vec::new();
        let mut names = BTreeSet::new();
        for (index, (id, name, _)) in operations(bindings).enumerate() {
            if id != owner {
                continue;
            }
            let base = Name::new(name).enum_entry(host.java_version())?;
            let mut field = base.as_str().to_owned();
            let mut n = 2;
            while !names.insert(field.clone()) {
                field = format!("{base}_{n}");
                n += 1;
            }
            fields.push((field, index));
        }
        Ok((!fields.is_empty()).then(|| Self {
            name: available(&types.used, "Async", "BoltFfiAsyncOperations"),
            operation: format!("{}.{}", host.file(), types.operation),
            group: format!("{}.{}", host.file(), types.group),
            fields,
        }))
    }
}
