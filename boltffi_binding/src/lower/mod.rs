//! Lowers a scanned Rust source contract into a binding contract for a
//! target [`Surface`].
//!
//! The pass runs once. The returned [`Bindings<S>`] contains the
//! decisions consumers render: direct records carry layout, encoded
//! records carry codec plans, and enums have already been split into
//! c-style or data-bearing forms. Source shapes that do not have a
//! binding-IR representation yet return [`LowerError`] instead of being
//! guessed.
//!
//! # Pipeline
//!
//! 1. Build [`DeclarationIds`] from the source. Duplicate ids in the
//!    same family fail here, before any walk.
//! 2. Build an [`Index`] of the source for cross-decl lookups during
//!    type and codec lowering.
//! 3. Lower every record into [`RecordDecl<S>`], every enum into
//!    [`EnumDecl<S>`], every class into [`ClassDecl<S>`], every trait
//!    into [`CallbackDecl<S>`] (the trait's per-surface dispatch
//!    protocol), every free function into [`FunctionDecl<S>`], every
//!    stream into [`StreamDecl<S>`], every custom type into
//!    [`CustomTypeDecl`], and every constant into [`ConstantDecl<S>`].
//! 4. Hand the collected decls to [`Bindings::from_decls`], which
//!    derives the native symbol table from the symbols the decls
//!    reference and validates the result.
//!
//! Each step in the pipeline returns either final IR or the
//! infrastructure the next step uses; nothing returns a private
//! domain-shaped middle value.
//!
//! The surface is selected at the call site:
//!
//! ```ignore
//! let native = boltffi_binding::lower::<boltffi_binding::Native>(&source)?;
//! let wasm   = boltffi_binding::lower::<boltffi_binding::Wasm32>(&source)?;
//! ```

mod async_protocol;
mod callable;
mod callbacks;
mod classes;
mod codecs;
mod constants;
mod customs;
mod enums;
mod error;
mod foreign_names;
mod functions;
mod ids;
mod index;
mod layout;
mod metadata;
mod methods;
mod names;
mod primitive;
mod records;
mod streams;
mod surface;
mod symbol;
mod types;
mod wasm_closure;

use boltffi_ast::SourceContract;

use crate::{BindingError, Bindings, CanonicalName, Decl, PackageInfo};

pub use self::callable::{lower_param, lower_return};
pub use self::callbacks::has_local_protocol;
pub use self::error::{
    DeclarationFamily, LowerError, LowerErrorKind, SourceLocation, SourcePosition, UnsupportedType,
};
pub use self::records::RecordCrossing;
pub use self::streams::lower_stream_item;
pub use self::surface::SurfaceLower;
pub use self::symbol::linkage_anchor;

use self::{ids::DeclarationIds, index::Index, symbol::SymbolAllocator};

pub use self::ids::DeclarationMap;

/// Binding contract plus the source declaration ids that produced it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LoweredBindings<S: crate::Surface> {
    bindings: Bindings<S>,
    declarations: DeclarationMap,
}

impl<S: crate::Surface> LoweredBindings<S> {
    /// Builds a lowered binding result.
    pub fn new(bindings: Bindings<S>, declarations: DeclarationMap) -> Self {
        Self {
            bindings,
            declarations,
        }
    }

    /// Returns the binding contract.
    pub fn bindings(&self) -> &Bindings<S> {
        &self.bindings
    }

    /// Returns the source-to-binding declaration map.
    pub fn declarations(&self) -> &DeclarationMap {
        &self.declarations
    }

    /// Returns the binding contract.
    pub fn into_bindings(self) -> Bindings<S> {
        self.bindings
    }
}

/// Declarations one macro invocation owns, plus the source declaration ids that produced
/// them. They may reference declarations of other invocations, so this is not a
/// [`Bindings`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LoweredInvocation<S: crate::Surface> {
    decls: Vec<Decl<S>>,
    declarations: DeclarationMap,
}

impl<S: crate::Surface> LoweredInvocation<S> {
    /// Returns the invocation's declarations.
    pub fn decls(&self) -> &[Decl<S>] {
        &self.decls
    }

    /// Returns the source-to-binding declaration map.
    pub fn declarations(&self) -> &DeclarationMap {
        &self.declarations
    }
}

/// Lowers a source contract into a binding contract for surface `S`.
///
/// See the module-level docs for the steps each call runs through.
pub fn lower<S: SurfaceLower>(source: &SourceContract) -> Result<Bindings<S>, LowerError> {
    lower_with_declarations(source).map(LoweredBindings::into_bindings)
}

/// Lowers a source contract and keeps the source-to-binding declaration map.
pub fn lower_with_declarations<S: SurfaceLower>(
    source: &SourceContract,
) -> Result<LoweredBindings<S>, LowerError> {
    foreign_names::require_unique(source)?;
    let ids = DeclarationIds::from_source(source)?;
    let bindings = lower_with_ids::<S>(source, &ids)?;
    let declarations = ids.declaration_map();
    Ok(LoweredBindings::new(bindings, declarations))
}

/// Lowers only the declarations in `selected`, as one macro invocation expands them.
///
/// Every other declaration in `source` is lookup-only: it answers id and shape
/// questions for the selected ones, which never look past a referenced declaration's
/// own fields. `shallow` names selected declarations that arrived lookup-only, such as
/// a `#[data(impl)]` target, and lower without fields or variants. Customs always
/// lower, since expansion reads their conversions. A record not yet compiled lowers
/// encoded: the invocation renders the encoding, and rustc chooses between the
/// record's memory and that encoding when it compiles the record.
pub fn lower_invocation<S: SurfaceLower>(
    source: &SourceContract,
    selected: &std::collections::HashSet<String>,
    shallow: &std::collections::HashSet<String>,
) -> Result<LoweredInvocation<S>, LowerError> {
    let ids = DeclarationIds::from_source(source)?;
    let uncompiled = source
        .records
        .iter()
        .filter(|record| record.compiled.is_none())
        .map(|record| (record.id.clone(), RecordCrossing::Encoded))
        .collect::<Vec<_>>();
    let index = Index::new(source)
        .lowering(selected, shallow)
        .deciding(&uncompiled);
    let decls = lower_decls::<S>(&index, &ids)?;
    Ok(LoweredInvocation {
        decls: Bindings::check_invocation_decls(package_info(source), decls)?,
        declarations: ids.declaration_map(),
    })
}

fn lower_with_ids<S: SurfaceLower>(
    source: &SourceContract,
    ids: &DeclarationIds,
) -> Result<Bindings<S>, LowerError> {
    let decls = lower_decls::<S>(&Index::new(source), ids)?;
    Ok(Bindings::from_decls(package_info(source), decls)?)
}

fn package_info(source: &SourceContract) -> PackageInfo {
    PackageInfo::new(
        CanonicalName::single(source.package.name.as_str()),
        source.package.version.clone(),
    )
}

fn lower_decls<S: SurfaceLower>(
    index: &Index,
    ids: &DeclarationIds,
) -> Result<Vec<Decl<S>>, LowerError> {
    let mut allocator = SymbolAllocator::new();

    let records = records::lower::<S>(index, ids, &mut allocator)?;
    let enums = enums::lower::<S>(index, ids, &mut allocator)?;
    let classes = classes::lower::<S>(index, ids, &mut allocator)?;
    let callbacks = callbacks::lower::<S>(index, ids, &mut allocator)?;
    let functions = functions::lower::<S>(index, ids, &mut allocator)?;
    let streams = streams::lower::<S>(index, ids, &mut allocator)?;
    let constants = constants::lower::<S>(index, ids, &mut allocator)?;
    let customs = customs::lower(index, ids)?;

    let decls = records
        .into_iter()
        .map(|record| Decl::Record(Box::new(record)))
        .chain(
            enums
                .into_iter()
                .map(|enumeration| Decl::Enum(Box::new(enumeration))),
        )
        .chain(
            classes
                .into_iter()
                .map(|class| Decl::Class(Box::new(class))),
        )
        .chain(
            callbacks
                .into_iter()
                .map(|callback| Decl::Callback(Box::new(callback))),
        )
        .chain(
            functions
                .into_iter()
                .map(|function| Decl::Function(Box::new(function))),
        )
        .chain(
            streams
                .into_iter()
                .map(|stream| Decl::Stream(Box::new(stream))),
        )
        .chain(
            customs
                .into_iter()
                .map(|custom| Decl::CustomType(Box::new(custom))),
        )
        .chain(
            constants
                .into_iter()
                .map(|constant| Decl::Constant(Box::new(constant))),
        )
        .collect::<Vec<_>>();
    Ok(decls)
}

impl From<BindingError> for LowerError {
    fn from(error: BindingError) -> Self {
        Self::new(LowerErrorKind::InvalidBindings(error))
    }
}

#[cfg(test)]
mod tests {
    use boltffi_ast::{
        BuiltinType, CanonicalName as SourceName, DeclarationId as SourceDeclarationId,
        FunctionDef as SourceFunction, FunctionId as SourceFunctionId,
        PackageInfo as SourcePackage, ParameterDef as SourceParameter,
        Primitive as SourcePrimitive, ReturnDef as SourceReturn, SourceContract,
        TypeExpr as SourceType,
    };

    use crate::{
        CanonicalName, ClosureRegistration, CodecNode, Crossing, Decl, DeclarationId, FunctionId,
        Native, TypeRef, ValueRef, native,
    };

    use super::{lower, lower_invocation, lower_with_declarations};

    fn closure_maker(name: &str) -> SourceFunction {
        let mut function = SourceFunction::new(
            SourceFunctionId::new(format!("demo::{name}")),
            SourceName::single(name),
        );
        function.returns = SourceReturn::value(SourceType::boxed(SourceType::dyn_fn(
            boltffi_ast::FnTrait::new(
                boltffi_ast::FnTraitKind::Fn,
                boltffi_ast::FnSig::new(
                    vec![SourceType::Primitive(SourcePrimitive::I32)],
                    SourceReturn::value(SourceType::Primitive(SourcePrimitive::I32)),
                ),
            ),
        )));
        function
    }

    fn closure_exports(decls: &[Decl<crate::Wasm32>]) -> Vec<String> {
        decls
            .iter()
            .filter_map(|decl| match decl {
                Decl::Function(function) => match function.callable().returns() {
                    Some(Crossing::Closure(closure)) => match closure.registration() {
                        ClosureRegistration::Outgoing(registration) => {
                            Some(registration.call().name().as_str().to_owned())
                        }
                        ClosureRegistration::Incoming(_) => None,
                    },
                    _ => None,
                },
                _ => None,
            })
            .collect()
    }

    fn source_contract() -> SourceContract {
        let mut function = SourceFunction::new(
            SourceFunctionId::new("demo::answer"),
            SourceName::single("answer"),
        );
        function.returns = SourceReturn::value(SourceType::Primitive(SourcePrimitive::U32));

        let mut source = SourceContract::new(SourcePackage::new("demo", None));
        source.functions.push(function);
        source
    }

    #[test]
    fn wasm_closure_exports_match_between_crate_and_invocation_lowering() {
        let mut source = SourceContract::new(SourcePackage::new("demo", None));
        source.functions.push(closure_maker("make_adder"));
        source.functions.push(closure_maker("make_doubler"));
        let none = std::collections::HashSet::new();

        let crate_wide = closure_exports(
            lower::<crate::Wasm32>(&boltffi_testing::compiled(source.clone()))
                .expect("two closure makers lower together")
                .decls(),
        );
        let per_invocation = ["demo::make_adder", "demo::make_doubler"]
            .into_iter()
            .flat_map(|id| {
                let selected = std::collections::HashSet::from([id.to_owned()]);
                closure_exports(
                    lower_invocation::<crate::Wasm32>(&source, &selected, &none)
                        .expect("one closure maker lowers alone")
                        .decls(),
                )
            })
            .collect::<Vec<_>>();

        assert_eq!(
            crate_wide,
            [
                "boltffi_closure_function_4demo10make_adder_0_call",
                "boltffi_closure_function_4demo12make_doubler_0_call",
            ]
        );
        assert_eq!(per_invocation, crate_wide);
    }

    #[test]
    fn lower_with_declarations_preserves_function_identity() {
        let source = source_contract();
        let lowered = lower_with_declarations::<Native>(&source).expect("lowered bindings");

        assert_eq!(
            lowered
                .declarations()
                .get(&SourceDeclarationId::Function(SourceFunctionId::new(
                    "demo::answer"
                ))),
            Some(DeclarationId::Function(FunctionId::from_raw(0)))
        );
    }

    #[test]
    fn lowers_builtin_values_as_encoded_wire_values() {
        let mut function = SourceFunction::new(
            SourceFunctionId::new("demo::echo_duration"),
            SourceName::single("echo_duration"),
        );
        function.parameters = vec![SourceParameter::value(
            SourceName::single("value"),
            SourceType::builtin(BuiltinType::Duration),
        )];
        function.returns = SourceReturn::value(SourceType::builtin(BuiltinType::Duration));

        let mut source = SourceContract::new(SourcePackage::new("demo", None));
        source.functions.push(function);

        let bindings =
            lower::<Native>(&boltffi_testing::compiled(source.clone())).expect("lowered bindings");
        let function = match bindings.decls().first() {
            Some(Decl::Function(function)) => function,
            other => panic!("expected function declaration, got {other:?}"),
        };

        let param = &function.callable().params()[0];
        assert_eq!(param.receive(), crate::Receive::ByValue);
        match param.crossing() {
            Crossing::Encoded(encoded) => {
                assert_eq!(encoded.ty(), &TypeRef::Builtin(BuiltinType::Duration));
                assert_eq!(
                    encoded.write().value(),
                    &ValueRef::named(CanonicalName::single("value"))
                );
                assert_eq!(
                    encoded.write().root(),
                    &CodecNode::Builtin(BuiltinType::Duration)
                );
                assert_eq!(encoded.shape(), native::BufferShape::Span);
            }
            other => panic!("expected an encoded duration param, got {other:?}"),
        }
        match function.callable().returns() {
            Some(Crossing::Encoded(encoded)) => {
                assert_eq!(encoded.ty(), &TypeRef::Builtin(BuiltinType::Duration));
                assert_eq!(
                    encoded.read().root(),
                    &CodecNode::Builtin(BuiltinType::Duration)
                );
                assert_eq!(encoded.shape(), native::BufferShape::Buffer);
            }
            other => panic!("expected an encoded duration return, got {other:?}"),
        }
    }
}
