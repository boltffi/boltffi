use std::collections::{BTreeMap, BTreeSet};

use boltffi_binding::{Bindings, Decl, DeclarationId, DeclarationRef, Surface};

use crate::core::capabilities::BindingCapabilityAnalysis;
use crate::core::{
    BridgeContract, CoverageMode, CoverageReport, DeclarationLabel, Error, GeneratedOutput,
    HostCapabilities, RenderContext, RenderedDeclaration, Result, UnsupportedDeclaration, bridge,
    contract::sealed, host,
};

/// A bridge layer stacked above another bridge stack.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub struct BridgeLayer<Lower, Upper> {
    lower: Lower,
    upper: Upper,
}

impl<Lower, Upper> BridgeLayer<Lower, Upper> {
    /// Creates a layered bridge stack.
    pub const fn new(lower: Lower, upper: Upper) -> Self {
        Self { lower, upper }
    }

    /// Returns the lower bridge stack.
    pub const fn lower(&self) -> &Lower {
        &self.lower
    }

    /// Returns the upper bridge layer.
    pub const fn upper(&self) -> &Upper {
        &self.upper
    }
}

impl<B, S> sealed::BridgeStack for B
where
    B: bridge::BridgeBackend<Input = Bindings<S>, Surface = S>,
    S: Surface,
{
}

impl<B, S> bridge::BridgeStack for B
where
    B: bridge::BridgeBackend<Input = Bindings<S>, Surface = S>,
    S: Surface,
{
    type Surface = S;
    type Contract = B::Contract;

    fn build(
        &self,
        bindings: &Bindings<Self::Surface>,
    ) -> Result<bridge::BridgeOutput<Self::Contract>> {
        let contract = self.build_contract(bindings)?;
        let output = self.render_bridge(bindings, &contract)?;
        Ok(bridge::BridgeOutput::new(contract, output))
    }
}

impl<Lower, Upper> sealed::BridgeStack for BridgeLayer<Lower, Upper>
where
    Lower: bridge::BridgeStack,
    Upper: bridge::BridgeBackend<Input = Lower::Contract, Surface = Lower::Surface>,
{
}

impl<Lower, Upper> bridge::BridgeStack for BridgeLayer<Lower, Upper>
where
    Lower: bridge::BridgeStack,
    Upper: bridge::BridgeBackend<Input = Lower::Contract, Surface = Lower::Surface>,
{
    type Surface = Lower::Surface;
    type Contract = Upper::Contract;

    fn build(
        &self,
        bindings: &Bindings<Self::Surface>,
    ) -> Result<bridge::BridgeOutput<Self::Contract>> {
        let lower = self.lower.build(bindings)?;
        let (lower_contract, mut output) = lower.into_parts();
        let contract = self.upper.build_contract(&lower_contract)?;
        output.append(self.upper.render_bridge(&lower_contract, &contract)?);
        Ok(bridge::BridgeOutput::new(contract, output))
    }
}

/// A host renderer paired with the bridge stack it requires.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub struct Target<H, S> {
    host: H,
    stack: S,
}

/// One pass over a contract: what rendered, what to report about it, and
/// what to report about the declarations left out so far.
struct Rendering<'decl, S: Surface> {
    declarations: Vec<RenderedDeclaration<'decl, S>>,
    coverage: CoverageReport,
    reported: CoverageReport,
}

impl<H, S> Target<H, S>
where
    H: host::HostBackend<Bridge = S::Contract, Surface = S::Surface>,
    S: bridge::BridgeStack,
{
    /// Creates a target from a host renderer and bridge stack.
    pub const fn new(host: H, stack: S) -> Self {
        Self { host, stack }
    }

    /// Returns the host renderer.
    pub const fn host(&self) -> &H {
        &self.host
    }

    /// Returns the bridge stack.
    pub const fn stack(&self) -> &S {
        &self.stack
    }

    /// Renders a binding contract through the paired bridge and host.
    pub fn render(&self, bindings: &Bindings<S::Surface>) -> Result<GeneratedOutput> {
        self.render_with_coverage(bindings, CoverageMode::Complete)
    }

    /// Renders supported declarations and reports unsupported declarations.
    pub fn render_partial(&self, bindings: &Bindings<S::Surface>) -> Result<GeneratedOutput> {
        self.render_with_coverage(bindings, CoverageMode::Partial)
    }

    /// Renders a binding contract with the requested coverage policy.
    pub fn render_with_coverage(
        &self,
        bindings: &Bindings<S::Surface>,
        mode: CoverageMode,
    ) -> Result<GeneratedOutput> {
        let bridge = self.stack.build(bindings)?;
        let (contract, mut output) = bridge.into_parts();
        let host_emitted = self.render_host(
            bindings,
            &contract,
            mode,
            BTreeSet::new(),
            CoverageReport::new(),
        )?;
        output.append(host_emitted);
        Ok(output)
    }

    /// Renders the host output, and renders it again without the declarations
    /// that were skipped or that name a skipped one until the rest all render.
    fn render_host(
        &self,
        bindings: &Bindings<S::Surface>,
        contract: &S::Contract,
        mode: CoverageMode,
        left_out: BTreeSet<DeclarationId>,
        reported: CoverageReport,
    ) -> Result<GeneratedOutput> {
        let host_capabilities = self.host.binding_capabilities();
        let capability_analysis = BindingCapabilityAnalysis::new(bindings);
        if matches!(mode, CoverageMode::Complete) {
            host_capabilities.require_binding(
                self.host.name(),
                capability_analysis.contract_requirements(),
            )?;
        }
        contract
            .capabilities()
            .require_bridge(self.host.name(), &self.host.bridge_capabilities())?;
        let context = RenderContext::new(bindings, self.host.name(), mode)
            .with_custom_type_mappings(self.host.custom_type_mappings(bindings)?)
            .with_capability_analysis(capability_analysis)
            .with_left_out(left_out);
        let preflight_coverage = self.host.preflight_coverage(bindings, contract, &context)?;
        let rendering = bindings
            .decls()
            .iter()
            .filter(|decl| !context.left_out().contains(&decl.id()))
            .try_fold(
                Rendering {
                    declarations: Vec::new(),
                    coverage: preflight_coverage,
                    reported,
                },
                |rendering, decl| {
                    self.render_declaration_with_coverage(
                        decl,
                        contract,
                        &context,
                        &host_capabilities,
                        mode,
                        rendering,
                    )
                },
            )?;
        if matches!(mode, CoverageMode::Complete) && !rendering.coverage.is_complete() {
            return Err(Self::coverage_error(self.host.name(), &rendering.coverage));
        }
        if rendering.declarations.len() + context.left_out().len() < bindings.decls().len() {
            let (left_out, reported) = self.left_out(bindings, rendering)?;
            return self.render_host(bindings, contract, mode, left_out, reported);
        }
        let Rendering {
            declarations,
            coverage,
            mut reported,
        } = rendering;
        reported.append(coverage);
        Ok(self
            .host
            .assemble(bindings, contract, &context, declarations)?
            .with_coverage(reported))
    }

    fn render_declaration_with_coverage<'decl>(
        &self,
        decl: &'decl Decl<S::Surface>,
        bridge: &S::Contract,
        context: &RenderContext<S::Surface>,
        host_capabilities: &HostCapabilities,
        mode: CoverageMode,
        mut rendering: Rendering<'decl, S::Surface>,
    ) -> Result<Rendering<'decl, S::Surface>> {
        let declaration = DeclarationRef::from(decl);
        let label = DeclarationLabel::from_ref(declaration);
        let decl_requirements = context
            .capability_requirements(decl.id())
            .expect("render context must analyze every binding declaration");
        // Check all per-declaration requirements before renderer invocation.
        // In complete mode every missing capability is a hard error; in partial
        // mode a declaration that cannot be rendered is silently skipped and
        // added to the coverage report. Keep a renderable non-stable status so
        // supplemental requirements (such as InternedString) still mark
        // partial coverage incomplete after their declaration renders.
        let mut partial_status = None;
        for capability in decl_requirements.iter() {
            let status = host_capabilities.status(capability);
            if !status.is_stable() {
                if matches!(mode, CoverageMode::Complete) {
                    return Err(Error::BindingCapability {
                        target: self.host.name(),
                        capability,
                        status,
                    });
                }
                if !status.renderable_in_partial() {
                    rendering
                        .reported
                        .push(UnsupportedDeclaration::new(label, status.reason()));
                    return Ok(rendering);
                }
                partial_status.get_or_insert(status);
            }
        }

        match self.render_declaration(decl, bridge, context) {
            Ok(rendered) => {
                if let Some(status) = partial_status {
                    rendering
                        .coverage
                        .push(UnsupportedDeclaration::new(label.clone(), status.reason()));
                }
                rendered
                    .emitted()
                    .diagnostics()
                    .iter()
                    .for_each(|diagnostic| {
                        rendering.coverage.push(UnsupportedDeclaration::new(
                            label.clone(),
                            diagnostic.message(),
                        ));
                    });
                rendering.declarations.push(rendered);
                Ok(rendering)
            }
            Err(error) if matches!(mode, CoverageMode::Partial) => match error {
                Error::UnsupportedTarget { shape, .. } | Error::UnsupportedCAbi { shape } => {
                    rendering
                        .reported
                        .push(UnsupportedDeclaration::new(label, shape));
                    Ok(rendering)
                }
                other => Err(other),
            },
            Err(error) => Err(error),
        }
    }

    /// Returns every declaration that was skipped or that names a skipped
    /// one, and the report with the latter added.
    fn left_out(
        &self,
        bindings: &Bindings<S::Surface>,
        rendering: Rendering<'_, S::Surface>,
    ) -> Result<(BTreeSet<DeclarationId>, CoverageReport)> {
        let rendered = rendering
            .declarations
            .iter()
            .map(|rendered| rendered.declaration().id())
            .collect::<BTreeSet<_>>();
        let closed =
            bindings
                .dependency_closed(&rendered)
                .map_err(|_| Error::BrokenBridgeContract {
                    bridge: self.host.name(),
                    invariant: "rendered declarations come from the binding contract",
                })?;
        let retained = closed.decls().iter().map(Decl::id).collect::<BTreeSet<_>>();
        let label = |decl| DeclarationLabel::from_ref(DeclarationRef::from(decl));
        let labels = bindings
            .decls()
            .iter()
            .map(|decl| (decl.id(), label(decl)))
            .collect::<BTreeMap<_, _>>();
        let mut reported = rendering.reported;
        bindings
            .decls()
            .iter()
            .filter(|decl| rendered.contains(&decl.id()) && !retained.contains(&decl.id()))
            .filter_map(|decl| {
                let dependency = decl
                    .referenced_declarations()
                    .into_iter()
                    .filter(|referenced| *referenced != decl.id() && !retained.contains(referenced))
                    .min_by_key(|referenced| rendered.contains(referenced))?;
                Some((label(decl), labels.get(&dependency)?))
            })
            .for_each(|(dependent, dependency)| {
                reported.push(UnsupportedDeclaration::new(
                    dependent,
                    format!("depends on {} {}", dependency.kind(), dependency.name()),
                ));
            });
        let left_out = labels
            .into_keys()
            .filter(|declaration| !retained.contains(declaration))
            .collect();
        Ok((left_out, reported))
    }

    fn coverage_error(target: &'static str, coverage: &CoverageReport) -> Error {
        coverage
            .unsupported()
            .first()
            .map(|unsupported| {
                unsupported
                    .declaration()
                    .coverage_error(target, unsupported.reason())
            })
            .unwrap_or_else(|| Error::IncompleteCoverage {
                target,
                reason: "unknown unsupported declaration".to_owned(),
            })
    }

    fn render_declaration<'decl>(
        &self,
        decl: &'decl Decl<S::Surface>,
        bridge: &S::Contract,
        context: &RenderContext<S::Surface>,
    ) -> Result<RenderedDeclaration<'decl, S::Surface>> {
        let declaration = DeclarationRef::from(decl);
        let emitted = match declaration {
            DeclarationRef::Record(record) => self.host.record(record, bridge, context),
            DeclarationRef::Enum(enumeration) => {
                self.host.enumeration(enumeration, bridge, context)
            }
            DeclarationRef::Function(function) => self.host.function(function, bridge, context),
            DeclarationRef::Class(class) => self.host.class(class, bridge, context),
            DeclarationRef::Callback(callback) => self.host.callback(callback, bridge, context),
            DeclarationRef::Stream(stream) => self.host.stream(stream, bridge, context),
            DeclarationRef::Constant(constant) => self.host.constant(constant, bridge, context),
            DeclarationRef::CustomType(custom_type) => {
                self.host.custom_type(custom_type, bridge, context)
            }
        }?;
        Ok(RenderedDeclaration::new(declaration, emitted))
    }
}

#[cfg(test)]
mod tests {
    use std::fmt;

    use boltffi_ast::PackageInfo;
    use boltffi_binding::{Bindings, Native, lower};

    use crate::core::{
        BindingCapability, BridgeCapabilities, BridgeCapability, BridgeContract,
        CapabilityRequirements, CapabilityStatus, DeclarationLabel, Emitted, Error,
        GeneratedOutput, HostCapabilities, LanguageSyntax, RenderContext, RenderedDeclaration,
        Result, bridge, contract::sealed, host, syntax::sealed as syntax_sealed,
    };

    #[derive(Clone)]
    struct TestFragment;

    impl fmt::Display for TestFragment {
        fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("test")
        }
    }

    impl syntax_sealed::SyntaxFragment for TestFragment {}

    #[derive(Clone, Copy)]
    struct TestSyntax;

    impl LanguageSyntax for TestSyntax {
        const KEYWORDS: &'static [&'static str] = &[];

        type Identifier = TestFragment;
        type Type = TestFragment;
        type Expr = TestFragment;
        type Stmt = TestFragment;
        type Literal = TestFragment;
        type Arguments = TestFragment;
    }

    impl syntax_sealed::LanguageSyntax for TestSyntax {}

    fn function_bindings() -> Bindings<Native> {
        let source = boltffi_test_source::scan_file(
            syn::parse_str(
                r#"
                #[export]
                pub fn add(left: i32, right: i32) -> i32 {
                    left + right
                }
                "#,
            )
            .expect("valid source"),
            PackageInfo::new("demo", None),
        )
        .expect("source scans");
        lower::<Native>(&source).expect("source lowers")
    }

    #[derive(Clone)]
    struct NativeContract {
        capabilities: BridgeCapabilities,
    }

    impl BridgeContract for NativeContract {
        type Surface = Native;

        fn capabilities(&self) -> &BridgeCapabilities {
            &self.capabilities
        }
    }

    impl sealed::BridgeContract for NativeContract {}

    #[derive(Clone, Copy)]
    struct NativeBridge;

    impl bridge::BridgeBackend for NativeBridge {
        type Surface = Native;
        type Input = Bindings<Native>;
        type Contract = NativeContract;

        fn build_contract(&self, _input: &Self::Input) -> Result<Self::Contract> {
            Ok(NativeContract {
                capabilities: BridgeCapabilities::new().stable(BridgeCapability::CAbi),
            })
        }

        fn render_bridge(
            &self,
            _input: &Self::Input,
            _contract: &Self::Contract,
        ) -> Result<GeneratedOutput> {
            Ok(GeneratedOutput::empty())
        }
    }

    impl sealed::BridgeBackend for NativeBridge {}

    #[derive(Clone, Copy)]
    struct SwiftHost;

    impl Emitted {
        fn placeholder() -> Self {
            Self::primary("placeholder\n")
        }
    }

    impl host::HostBackend for SwiftHost {
        type Surface = Native;
        type Bridge = NativeContract;
        type Syntax = TestSyntax;

        fn name(&self) -> &'static str {
            "swift"
        }

        fn binding_capabilities(&self) -> HostCapabilities {
            HostCapabilities::new()
        }

        fn bridge_capabilities(&self) -> CapabilityRequirements<BridgeCapability> {
            CapabilityRequirements::new().require(BridgeCapability::CAbi)
        }

        fn record(
            &self,
            _decl: &boltffi_binding::RecordDecl<Self::Surface>,
            _bridge: &Self::Bridge,
            _context: &RenderContext<Self::Surface>,
        ) -> Result<Emitted> {
            Ok(Emitted::placeholder())
        }

        fn enumeration(
            &self,
            _decl: &boltffi_binding::EnumDecl<Self::Surface>,
            _bridge: &Self::Bridge,
            _context: &RenderContext<Self::Surface>,
        ) -> Result<Emitted> {
            Ok(Emitted::placeholder())
        }

        fn function(
            &self,
            _decl: &boltffi_binding::FunctionDecl<Self::Surface>,
            _bridge: &Self::Bridge,
            _context: &RenderContext<Self::Surface>,
        ) -> Result<Emitted> {
            Ok(Emitted::placeholder())
        }

        fn class(
            &self,
            _decl: &boltffi_binding::ClassDecl<Self::Surface>,
            _bridge: &Self::Bridge,
            _context: &RenderContext<Self::Surface>,
        ) -> Result<Emitted> {
            Ok(Emitted::placeholder())
        }

        fn callback(
            &self,
            _decl: &boltffi_binding::CallbackDecl<Self::Surface>,
            _bridge: &Self::Bridge,
            _context: &RenderContext<Self::Surface>,
        ) -> Result<Emitted> {
            Ok(Emitted::placeholder())
        }

        fn stream(
            &self,
            _decl: &boltffi_binding::StreamDecl<Self::Surface>,
            _bridge: &Self::Bridge,
            _context: &RenderContext<Self::Surface>,
        ) -> Result<Emitted> {
            Ok(Emitted::placeholder())
        }

        fn constant(
            &self,
            _decl: &boltffi_binding::ConstantDecl<Self::Surface>,
            _bridge: &Self::Bridge,
            _context: &RenderContext<Self::Surface>,
        ) -> Result<Emitted> {
            Ok(Emitted::placeholder())
        }

        fn custom_type(
            &self,
            _decl: &boltffi_binding::CustomTypeDecl,
            _bridge: &Self::Bridge,
            _context: &RenderContext<Self::Surface>,
        ) -> Result<Emitted> {
            Ok(Emitted::placeholder())
        }

        fn assemble<'decl>(
            &self,
            _bindings: &Bindings<Self::Surface>,
            _bridge: &Self::Bridge,
            _context: &RenderContext<Self::Surface>,
            _declarations: Vec<RenderedDeclaration<'decl, Self::Surface>>,
        ) -> Result<GeneratedOutput> {
            Ok(GeneratedOutput::empty())
        }
    }

    impl sealed::HostBackend for SwiftHost {}

    #[test]
    fn target_accepts_host_with_matching_bridge_contract() {
        let _target = super::Target::new(SwiftHost, NativeBridge);
    }

    #[test]
    fn complete_render_rejects_missing_binding_capability() {
        let target = super::Target::new(SwiftHost, NativeBridge);
        let error = target
            .render(&function_bindings())
            .expect_err("complete render should reject unsupported function capability");

        assert!(matches!(
            error,
            Error::BindingCapability {
                target: "swift",
                capability: BindingCapability::Functions,
                ..
            }
        ));
    }

    #[test]
    fn partial_render_reports_unsupported_declarations() {
        let target = super::Target::new(SwiftHost, NativeBridge);
        let output = target
            .render_partial(&function_bindings())
            .expect("partial render should report unsupported functions");
        let unsupported = output.coverage().unsupported();

        assert_eq!(unsupported.len(), 1);
        assert_eq!(unsupported[0].declaration().kind(), "function");
        assert_eq!(unsupported[0].declaration().name(), "add");
        assert_eq!(unsupported[0].reason(), "capability was not advertised");
    }

    fn interned_function_bindings() -> Bindings<Native> {
        let source = boltffi_test_source::scan_file(
            syn::parse_str(
                r#"
                use boltffi::InternedString;

                boltffi::interned_string_pool! {
                    pub BrowserName {
                        Chrome = "Chrome",
                    }
                }

                #[export]
                pub fn browser() -> InternedString<BrowserName> {
                    BrowserName::CHROME
                }
                "#,
            )
            .expect("valid source"),
            PackageInfo::new("demo", None),
        )
        .expect("source scans");
        lower::<Native>(&source).expect("source lowers")
    }

    fn interned_named_type_bindings() -> Bindings<Native> {
        let source = boltffi_test_source::scan_file(
            syn::parse_str(
                r#"
                use boltffi::InternedString;

                boltffi::interned_string_pool! {
                    pub BrowserName {
                        Chrome = "Chrome",
                    }
                }

                #[data]
                pub struct InternedRecord {
                    name: InternedString<BrowserName>,
                }

                #[data]
                pub enum InternedEnum {
                    Name(InternedString<BrowserName>),
                }

                #[data]
                pub struct RecordEnvelope {
                    value: InternedRecord,
                }

                #[export]
                pub fn record_parameter(value: InternedRecord) {
                    let _ = value;
                }

                #[export]
                pub fn record_return() -> InternedRecord {
                    unimplemented!()
                }

                #[export]
                pub fn enum_parameter(value: InternedEnum) {
                    let _ = value;
                }

                #[export]
                pub fn enum_return() -> InternedEnum {
                    unimplemented!()
                }

                #[export]
                pub fn record_envelope_return() -> RecordEnvelope {
                    unimplemented!()
                }
                "#,
            )
            .expect("valid source"),
            PackageInfo::new("demo", None),
        )
        .expect("source scans");
        lower::<Native>(&source).expect("source lowers")
    }

    /// A host that advertises declaration kinds but not `InternedString`.
    #[derive(Clone, Copy)]
    struct FunctionsOnlyHost {
        interned_status: Option<CapabilityStatus>,
        require_pruning: bool,
    }

    impl FunctionsOnlyHost {
        fn without_interned_string() -> Self {
            Self {
                interned_status: None,
                require_pruning: true,
            }
        }

        fn with_renderable_interned_string(status: CapabilityStatus) -> Self {
            Self {
                interned_status: Some(status),
                require_pruning: false,
            }
        }
    }

    impl host::HostBackend for FunctionsOnlyHost {
        type Surface = Native;
        type Bridge = NativeContract;
        type Syntax = TestSyntax;

        fn name(&self) -> &'static str {
            "functions-only"
        }

        fn binding_capabilities(&self) -> HostCapabilities {
            let capabilities = HostCapabilities::new()
                .stable(BindingCapability::Records)
                .stable(BindingCapability::Enums)
                .stable(BindingCapability::Functions);
            match self.interned_status {
                None => capabilities,
                Some(CapabilityStatus::Stable) => {
                    capabilities.stable(BindingCapability::InternedString)
                }
                Some(CapabilityStatus::Experimental { reason }) => {
                    capabilities.experimental(BindingCapability::InternedString, reason)
                }
                Some(CapabilityStatus::InProgress { reason }) => {
                    capabilities.in_progress(BindingCapability::InternedString, reason)
                }
                Some(CapabilityStatus::Unsupported { reason }) => {
                    capabilities.unsupported(BindingCapability::InternedString, reason)
                }
            }
        }

        fn bridge_capabilities(&self) -> CapabilityRequirements<BridgeCapability> {
            CapabilityRequirements::new().require(BridgeCapability::CAbi)
        }

        fn record(
            &self,
            _decl: &boltffi_binding::RecordDecl<Self::Surface>,
            _bridge: &Self::Bridge,
            _context: &RenderContext<Self::Surface>,
        ) -> Result<Emitted> {
            if self.require_pruning {
                panic!("unsupported declaration must be pruned before renderer invocation");
            }
            Ok(Emitted::placeholder())
        }

        fn enumeration(
            &self,
            _decl: &boltffi_binding::EnumDecl<Self::Surface>,
            _bridge: &Self::Bridge,
            _context: &RenderContext<Self::Surface>,
        ) -> Result<Emitted> {
            if self.require_pruning {
                panic!("unsupported declaration must be pruned before renderer invocation");
            }
            Ok(Emitted::placeholder())
        }

        fn function(
            &self,
            _decl: &boltffi_binding::FunctionDecl<Self::Surface>,
            _bridge: &Self::Bridge,
            _context: &RenderContext<Self::Surface>,
        ) -> Result<Emitted> {
            if self.require_pruning {
                panic!("unsupported declaration must be pruned before renderer invocation");
            }
            Ok(Emitted::placeholder())
        }

        fn class(
            &self,
            _decl: &boltffi_binding::ClassDecl<Self::Surface>,
            _bridge: &Self::Bridge,
            _context: &RenderContext<Self::Surface>,
        ) -> Result<Emitted> {
            Ok(Emitted::placeholder())
        }

        fn callback(
            &self,
            _decl: &boltffi_binding::CallbackDecl<Self::Surface>,
            _bridge: &Self::Bridge,
            _context: &RenderContext<Self::Surface>,
        ) -> Result<Emitted> {
            Ok(Emitted::placeholder())
        }

        fn stream(
            &self,
            _decl: &boltffi_binding::StreamDecl<Self::Surface>,
            _bridge: &Self::Bridge,
            _context: &RenderContext<Self::Surface>,
        ) -> Result<Emitted> {
            Ok(Emitted::placeholder())
        }

        fn constant(
            &self,
            _decl: &boltffi_binding::ConstantDecl<Self::Surface>,
            _bridge: &Self::Bridge,
            _context: &RenderContext<Self::Surface>,
        ) -> Result<Emitted> {
            Ok(Emitted::placeholder())
        }

        fn custom_type(
            &self,
            _decl: &boltffi_binding::CustomTypeDecl,
            _bridge: &Self::Bridge,
            _context: &RenderContext<Self::Surface>,
        ) -> Result<Emitted> {
            Ok(Emitted::placeholder())
        }

        fn assemble<'decl>(
            &self,
            _bindings: &Bindings<Self::Surface>,
            _bridge: &Self::Bridge,
            _context: &RenderContext<Self::Surface>,
            declarations: Vec<RenderedDeclaration<'decl, Self::Surface>>,
        ) -> Result<GeneratedOutput> {
            if self.require_pruning {
                assert!(
                    declarations.is_empty(),
                    "unsupported declarations must be excluded from assembly"
                );
            } else {
                assert_eq!(
                    declarations.len(),
                    1,
                    "renderable declarations must reach assembly"
                );
            }
            Ok(GeneratedOutput::empty())
        }
    }

    impl sealed::HostBackend for FunctionsOnlyHost {}

    fn shape_bindings() -> Bindings<Native> {
        let source = boltffi_test_source::scan_file(
            syn::parse_str(
                r#"
                #[data]
                pub struct Plain {
                    value: i32,
                }

                #[data]
                pub enum Shape {
                    Dot,
                    Line { length: f64 },
                }

                #[data]
                pub struct Drawing {
                    shape: Shape,
                }

                #[data(impl)]
                impl Plain {
                    pub const ORIGIN: i32 = 0;
                    pub const DEFAULT_SHAPE: Shape = Shape::Dot;
                }

                #[data(impl)]
                impl Shape {
                    pub const SIDES: u32 = 4;
                }

                #[export]
                pub fn plain_value(plain: Plain) -> i32 {
                    plain.value
                }

                #[export]
                pub fn shape_length(shape: Shape) -> f64 {
                    unimplemented!()
                }

                #[export]
                pub fn drawing_length(drawing: Drawing) -> f64 {
                    unimplemented!()
                }
                "#,
            )
            .expect("valid source"),
            PackageInfo::new("demo", None),
        )
        .expect("source scans");
        lower::<Native>(&source).expect("source lowers")
    }

    #[derive(Clone, Copy)]
    struct EnumGapHost;

    impl host::HostBackend for EnumGapHost {
        type Surface = Native;
        type Bridge = NativeContract;
        type Syntax = TestSyntax;

        fn name(&self) -> &'static str {
            "test"
        }

        fn binding_capabilities(&self) -> HostCapabilities {
            HostCapabilities::new()
                .stable(BindingCapability::Records)
                .stable(BindingCapability::Enums)
                .stable(BindingCapability::Functions)
                .stable(BindingCapability::Constants)
        }

        fn bridge_capabilities(&self) -> CapabilityRequirements<BridgeCapability> {
            SwiftHost.bridge_capabilities()
        }

        fn enumeration(
            &self,
            _decl: &boltffi_binding::EnumDecl<Self::Surface>,
            _bridge: &Self::Bridge,
            _context: &RenderContext<Self::Surface>,
        ) -> Result<Emitted> {
            Err(Error::UnsupportedTarget {
                target: "test",
                shape: "enum",
            })
        }

        fn record(
            &self,
            decl: &boltffi_binding::RecordDecl<Self::Surface>,
            bridge: &Self::Bridge,
            context: &RenderContext<Self::Surface>,
        ) -> Result<Emitted> {
            SwiftHost.record(decl, bridge, context)
        }

        fn function(
            &self,
            decl: &boltffi_binding::FunctionDecl<Self::Surface>,
            bridge: &Self::Bridge,
            context: &RenderContext<Self::Surface>,
        ) -> Result<Emitted> {
            SwiftHost.function(decl, bridge, context)
        }

        fn class(
            &self,
            decl: &boltffi_binding::ClassDecl<Self::Surface>,
            bridge: &Self::Bridge,
            context: &RenderContext<Self::Surface>,
        ) -> Result<Emitted> {
            SwiftHost.class(decl, bridge, context)
        }

        fn callback(
            &self,
            decl: &boltffi_binding::CallbackDecl<Self::Surface>,
            bridge: &Self::Bridge,
            context: &RenderContext<Self::Surface>,
        ) -> Result<Emitted> {
            SwiftHost.callback(decl, bridge, context)
        }

        fn stream(
            &self,
            decl: &boltffi_binding::StreamDecl<Self::Surface>,
            bridge: &Self::Bridge,
            context: &RenderContext<Self::Surface>,
        ) -> Result<Emitted> {
            SwiftHost.stream(decl, bridge, context)
        }

        fn constant(
            &self,
            decl: &boltffi_binding::ConstantDecl<Self::Surface>,
            bridge: &Self::Bridge,
            context: &RenderContext<Self::Surface>,
        ) -> Result<Emitted> {
            SwiftHost.constant(decl, bridge, context)
        }

        fn custom_type(
            &self,
            decl: &boltffi_binding::CustomTypeDecl,
            bridge: &Self::Bridge,
            context: &RenderContext<Self::Surface>,
        ) -> Result<Emitted> {
            SwiftHost.custom_type(decl, bridge, context)
        }

        fn assemble<'decl>(
            &self,
            bindings: &Bindings<Self::Surface>,
            _bridge: &Self::Bridge,
            context: &RenderContext<Self::Surface>,
            declarations: Vec<RenderedDeclaration<'decl, Self::Surface>>,
        ) -> Result<GeneratedOutput> {
            let assembled = declarations
                .iter()
                .map(|rendered| DeclarationLabel::from_ref(rendered.declaration()))
                .map(|label| label.name().to_owned())
                .collect::<Vec<_>>();
            assert_eq!(
                assembled,
                ["plain", "plain::value", "origin"],
                "a declaration that names a skipped one must not reach assembly"
            );
            let owned = bindings
                .decls()
                .iter()
                .filter_map(|decl| match decl {
                    boltffi_binding::Decl::Record(record) => {
                        Some(boltffi_binding::ConstantOwner::Record(record.id()))
                    }
                    _ => None,
                })
                .flat_map(|owner| context.associated_constants(owner))
                .map(|constant| constant.name().as_path_string())
                .collect::<Vec<_>>();
            assert_eq!(
                owned,
                ["origin"],
                "a rendered owner must not find a constant that was left out"
            );
            Ok(GeneratedOutput::empty())
        }
    }

    impl sealed::HostBackend for EnumGapHost {}

    #[test]
    fn partial_render_leaves_out_declarations_that_name_a_skipped_one() {
        let output = super::Target::new(EnumGapHost, NativeBridge)
            .render_partial(&shape_bindings())
            .expect("partial render should skip the enum and what names it");

        let mut skipped = output
            .coverage()
            .unsupported()
            .iter()
            .map(|skipped| (skipped.declaration().name(), skipped.reason()))
            .collect::<Vec<_>>();
        skipped.sort_unstable();
        assert_eq!(
            skipped,
            [
                ("default::shape", "depends on enum shape"),
                ("drawing", "depends on enum shape"),
                ("drawing::length", "depends on record drawing"),
                ("shape", "enum"),
                ("shape::length", "depends on enum shape"),
                ("sides", "depends on enum shape"),
            ]
        );
    }

    #[test]
    fn partial_render_skips_interned_function_when_host_lacks_interned_string_capability() {
        // A host with Functions but no InternedString should skip an interned
        // function in partial mode and add it to the coverage report.
        let target = super::Target::new(FunctionsOnlyHost::without_interned_string(), NativeBridge);
        let output = target
            .render_partial(&interned_function_bindings())
            .expect("partial render should succeed, skipping the interned function");
        let unsupported = output.coverage().unsupported();

        assert_eq!(
            unsupported.len(),
            1,
            "expected exactly one skipped declaration"
        );
        assert_eq!(unsupported[0].declaration().kind(), "function");
        assert_eq!(unsupported[0].declaration().name(), "browser");
        assert_eq!(unsupported[0].reason(), "capability was not advertised");
    }

    #[test]
    fn partial_render_prunes_named_types_and_transitive_callers_before_renderer_invocation() {
        let target = super::Target::new(FunctionsOnlyHost::without_interned_string(), NativeBridge);
        let output = target
            .render_partial(&interned_named_type_bindings())
            .expect("partial render should prune named interned-string dependencies");
        let unsupported = output.coverage().unsupported();

        let names: Vec<_> = unsupported
            .iter()
            .map(|declaration| declaration.declaration().name())
            .collect();
        assert_eq!(
            names,
            [
                "interned::record",
                "record::envelope",
                "interned::enum",
                "enum::parameter",
                "enum::return",
                "record::envelope::return",
                "record::parameter",
                "record::return",
            ]
        );
        assert!(
            unsupported
                .iter()
                .all(|declaration| declaration.reason() == "capability was not advertised"),
            "all declarations should be pruned by the InternedString capability gate"
        );
    }

    fn assert_renderable_supplemental_status_is_reported(status: CapabilityStatus, reason: &str) {
        let target = super::Target::new(
            FunctionsOnlyHost::with_renderable_interned_string(status),
            NativeBridge,
        );
        let output = target
            .render_partial(&interned_function_bindings())
            .expect("partial render should render a supported declaration");
        let unsupported = output.coverage().unsupported();

        assert_eq!(unsupported.len(), 1);
        assert_eq!(unsupported[0].declaration().kind(), "function");
        assert_eq!(unsupported[0].declaration().name(), "browser");
        assert_eq!(unsupported[0].reason(), reason);
        assert!(!output.coverage().is_complete());
    }

    #[test]
    fn partial_render_reports_experimental_supplemental_capability() {
        assert_renderable_supplemental_status_is_reported(
            CapabilityStatus::Experimental {
                reason: "InternedString is experimental",
            },
            "InternedString is experimental",
        );
    }

    #[test]
    fn partial_render_reports_in_progress_supplemental_capability() {
        assert_renderable_supplemental_status_is_reported(
            CapabilityStatus::InProgress {
                reason: "InternedString is in progress",
            },
            "InternedString is in progress",
        );
    }

    #[test]
    fn complete_render_rejects_interned_function_when_host_lacks_interned_string_capability() {
        let target = super::Target::new(FunctionsOnlyHost::without_interned_string(), NativeBridge);
        let error = target
            .render(&interned_function_bindings())
            .expect_err("complete render should reject InternedString usage");

        assert!(matches!(
            error,
            Error::BindingCapability {
                target: "functions-only",
                capability: BindingCapability::InternedString,
                ..
            }
        ));
    }
}
