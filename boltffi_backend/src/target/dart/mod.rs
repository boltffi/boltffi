#![allow(missing_docs)]

mod codec;
pub(crate) mod default_value;
pub(crate) mod name_style;
mod native;
mod render;
pub(crate) mod syntax;
mod type_name;
pub(crate) mod value_semantics;

use boltffi_binding::{
    Bindings, CallbackDecl, ClassDecl, ConstantDecl, CustomTypeDecl, EnumDecl, FunctionDecl,
    Native, RecordDecl, StreamDecl,
};

use crate::{
    bridge::c::{CBridge, CBridgeContract},
    core::{
        BindingCapability, BridgeCapability, CapabilityRequirements, Emitted, Error,
        GeneratedOutput, HostCapabilities, RenderContext, RenderedDeclaration,
        ResolvedCustomTypeMappings, Result, Target, contract::sealed, host,
    },
};

use name_style::Name;
use syntax::Syntax;

#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub struct DartHost {
    package: Option<String>,
    artifact: Option<String>,
    standalone_pubspec: bool,
}

impl DartHost {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn package(mut self, package: impl Into<String>) -> Self {
        self.package = Some(package.into());
        self
    }

    pub fn native_artifact(mut self, artifact: impl Into<String>) -> Self {
        self.artifact = Some(artifact.into());
        self
    }

    /// Emits a pubspec without `resolution: workspace`, for packages consumed
    /// through a bare path/git dependency outside any pub workspace.
    pub fn standalone_pubspec(mut self) -> Self {
        self.standalone_pubspec = true;
        self
    }

    fn is_standalone_pubspec(&self) -> bool {
        self.standalone_pubspec
    }

    pub fn into_target(self) -> Result<Target<Self, CBridge>> {
        Ok(Target::new(self, CBridge::default_header()?))
    }

    fn package_for(&self, bindings: &Bindings<Native>) -> Result<String> {
        self.package
            .clone()
            .map(Ok)
            .unwrap_or_else(|| Ok(Name::new(bindings.package().name()).snake()))
    }

    fn artifact_for(&self, bindings: &Bindings<Native>) -> String {
        self.artifact
            .clone()
            .unwrap_or_else(|| Name::new(bindings.package().name()).snake())
    }
}

impl host::HostBackend for DartHost {
    type Surface = Native;
    type Bridge = CBridgeContract;
    type Syntax = Syntax;

    fn name(&self) -> &'static str {
        "dart"
    }

    fn binding_capabilities(&self) -> HostCapabilities {
        HostCapabilities::new()
            .stable(BindingCapability::Records)
            .stable(BindingCapability::Enums)
            .stable(BindingCapability::Functions)
            .stable(BindingCapability::Classes)
            .stable(BindingCapability::Callbacks)
            .stable(BindingCapability::Streams)
            .stable(BindingCapability::Constants)
            .stable(BindingCapability::CustomTypes)
    }

    fn bridge_capabilities(&self) -> CapabilityRequirements<BridgeCapability> {
        CapabilityRequirements::new().require(BridgeCapability::CAbi)
    }

    fn custom_type_mappings(
        &self,
        _: &Bindings<Self::Surface>,
    ) -> Result<ResolvedCustomTypeMappings> {
        Ok(ResolvedCustomTypeMappings::default())
    }

    fn record(
        &self,
        declaration: &RecordDecl<Native>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Emitted> {
        render::Record::from_declaration(declaration, bridge, context).map(render::Record::render)
    }

    fn enumeration(
        &self,
        declaration: &EnumDecl<Native>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Emitted> {
        render::Enumeration::from_declaration(declaration, bridge, context)
            .map(render::Enumeration::render)
    }

    fn function(
        &self,
        declaration: &FunctionDecl<Native>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Emitted> {
        render::Function::from_callable(
            declaration.name(),
            declaration.symbol(),
            declaration.callable(),
            render::function::Placement::TopLevel,
            bridge,
            context,
            declaration.meta().doc(),
        )
        .map(render::Function::render)
    }

    fn class(
        &self,
        declaration: &ClassDecl<Native>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Emitted> {
        render::Class::from_declaration(declaration, bridge, context).map(render::Class::render)
    }

    fn callback(
        &self,
        declaration: &CallbackDecl<Native>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Emitted> {
        render::Callback::from_declaration(declaration, bridge, context)
            .map(render::Callback::render)
    }

    fn stream(
        &self,
        declaration: &StreamDecl<Native>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Emitted> {
        render::Stream::from_declaration(declaration, bridge, context).map(render::Stream::render)
    }

    fn constant(
        &self,
        declaration: &ConstantDecl<Native>,
        bridge: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Emitted> {
        if declaration.owner().is_some() {
            return Ok(Emitted::primary(""));
        }
        render::Constant::from_declaration(declaration, false, bridge, context)
            .map(render::Constant::render)
    }

    fn custom_type(
        &self,
        declaration: &CustomTypeDecl,
        _: &CBridgeContract,
        context: &RenderContext<Native>,
    ) -> Result<Emitted> {
        render::CustomType::from_declaration(declaration, context).map(render::CustomType::render)
    }

    fn assemble<'decl>(
        &self,
        bindings: &Bindings<Native>,
        bridge: &CBridgeContract,
        _: &RenderContext<Native>,
        declarations: Vec<RenderedDeclaration<'decl, Native>>,
    ) -> Result<GeneratedOutput> {
        render::Module::new(self, bridge, declarations).render(bindings)
    }
}

impl sealed::HostBackend for DartHost {}

fn unsupported<T>(shape: &'static str) -> Result<T> {
    Err(Error::UnsupportedTarget {
        target: "dart",
        shape,
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use boltffi_ast::PackageInfo;
    use boltffi_binding::{Bindings, Native, lower};

    use crate::{GeneratedOutput, Target, bridge::c::CBridge, core::Error};

    use super::DartHost;

    fn bindings(source: &str) -> Bindings<Native> {
        let scanned = boltffi_test_source::scan_file(
            syn::parse_str(source).expect("valid Rust source"),
            PackageInfo::new("demo_api", None),
        )
        .expect("source should scan");
        lower::<Native>(&boltffi_testing::compiled(scanned))
            .expect("source should lower to native Binding IR")
    }

    fn target(host: DartHost) -> Target<DartHost, CBridge> {
        host.into_target().expect("Dart target")
    }

    fn file(output: &GeneratedOutput, path: impl AsRef<Path>) -> &str {
        output
            .files()
            .iter()
            .find(|file| file.path().as_path() == path.as_ref())
            .map(|file| file.contents())
            .expect("generated Dart file")
    }

    #[test]
    fn dart_target_renders_primitive_functions_from_native_bindings() {
        let bindings = bindings(
            r#"
            #[export]
            pub fn add(left: i32, right: i32) -> i32 { left + right }

            #[export]
            pub fn notify(value: u64) {}
            "#,
        );
        let output = target(
            DartHost::new()
                .package("demo")
                .native_artifact("demo_native"),
        )
        .render(&bindings)
        .expect("primitive functions should render");

        let source = file(&output, "demo/lib/demo.dart");
        assert!(source.contains("int add(int left, int right)"));
        assert!(source.contains("external int _f$boltffi_function_8demo_api3add"));
        assert!(source.contains("void notify(int value)"));
        assert!(source.contains("_$$BoltFFIStatus"));
        assert_eq!(source.matches("symbol: 'boltffi_free_buf'").count(), 1);
        assert!(file(&output, "demo/hook/build.dart").contains("demo_native"));
        assert!(output.diagnostics().is_empty());
    }

    #[test]
    fn dart_target_passes_mutable_direct_records_by_pointer() {
        let bindings = bindings(
            r#"
            #[data]
            pub struct Point { pub x: f64, pub y: f64 }
            #[export]
            pub fn update(value: &mut Point) {}
            #[export]
            pub fn update_then_fail(value: &mut Point) -> Result<(), String> { Ok(()) }
            "#,
        );
        let output = target(DartHost::new().package("demo"))
            .render(&bindings)
            .expect("mutable direct records should render");
        let source = file(&output, "demo/lib/demo.dart");
        assert!(source.contains("value._m$writeStruct(_l$valueStorage.ptr);"));
        assert_eq!(
            source
                .matches("value._m$updateFromStruct(_l$valueStorage.ptr.ref);")
                .count(),
            2
        );
        let fallible = source
            .split("void updateThenFail(Point value)")
            .nth(1)
            .unwrap();
        assert!(fallible.contains("finally {\n    value._m$updateFromStruct"));
    }

    #[test]
    fn dart_target_rejects_async_mutable_direct_record_parameters() {
        let bindings = bindings(
            r#"
            #[data]
            pub struct Point { pub x: f64, pub y: f64 }
            #[export]
            pub async fn update(value: &mut Point) {}
            "#,
        );
        let result = target(DartHost::new().package("demo")).render(&bindings);
        assert!(matches!(
            result,
            Err(crate::Error::UnsupportedTarget {
                target: "dart",
                shape: "asynchronous mutable direct record parameter",
            })
        ));
    }

    #[test]
    fn dart_target_expands_shared_runtime_fragments() {
        let bindings = bindings("");
        let output = target(DartHost::new().package("demo"))
            .render(&bindings)
            .expect("runtime should render");
        let source = file(&output, "demo/lib/demo.dart");

        assert!(!source.contains("{%"));
        assert!(source.contains("class $$BoltBoolList"));
        assert!(source.contains("class $$BoltResult"));
        assert!(source.contains("static bool listCompare<T>"));
        assert!(source.contains("static int listHash<T>"));
        assert!(source.contains("static bool nullableCompare<T>"));
    }

    #[test]
    fn dart_target_renders_custom_type_defaults_through_representations() {
        let bindings = bindings(include_str!(
            "../../../tests/fixtures/source/records/custom_type_default.rs"
        ));
        let output = target(DartHost::new().package("demo"))
            .render(&bindings)
            .expect("custom type defaults should render");
        let source = file(&output, "demo/lib/demo.dart");

        assert!(source.contains("Length? maxRejoinDistance,"), "{source}");
        assert!(
            source.contains("maxRejoinDistance = maxRejoinDistance ?? LengthFfi(meters: 1500.0)"),
            "{source}"
        );
    }

    #[test]
    fn dart_target_renders_parameter_defaults_from_the_shared_fixture() {
        let bindings = bindings(include_str!(
            "../../../tests/fixtures/source/exports/parameter_defaults.rs"
        ));
        let output = target(DartHost::new().package("demo"))
            .render(&bindings)
            .expect("parameter defaults should render");
        let source = file(&output, "demo/lib/demo.dart");

        assert!(source.contains("String greet(String name, {String greeting = \"world\", int times = 3, int offset = -1, bool shout = true, double ratio = 0.5, Mode mode = Mode.slow, String? suffix = null, int? limit = 7})"));
        assert!(source.contains("factory DefaultCounter({int start = 10})"));
        assert!(source.contains("factory DefaultCounter.fromText({String value = \"40\"})"));
        assert!(
            source.contains(
                "factory DefaultCounter.withOffset({int start = 20, required int offset})"
            )
        );
        assert!(source.contains("int offset({int step = 1})"));
        assert!(source.contains(
            "Future<int> asyncOffset({int step = 3, $$BoltCancellationToken? cancellationToken})"
        ));
        assert!(source.contains(
            "Future<int> asyncDefault({int value = 9, $$BoltCancellationToken? cancellationToken})"
        ));
        assert!(
            source.contains(
                "int applyOptionalClosure(int value, {int Function(int)? callback = null})"
            )
        );
        assert!(source.contains("DefaultAmount({\n    this.value = 3,"));
        assert!(source.contains("static DefaultAmount withScaledValue({int value = 2})"));
        assert!(source.contains("static DefaultAmount? tryScaledValue({int value = 2})"));
        assert!(source.contains("Amount defaultAmount({Amount? amount = null}) {\n  amount ??= DefaultAmount(value: 5);\n"));
        assert!(source.contains("Limit throttle({Limit limit = null})"));
        assert!(
            source.contains(
                "Email? defaultOptionalEmail({Email? email = \"mailto:ada@example.com\"})"
            )
        );
        assert!(source.contains("int defaultFloatBits({double value = -0.0})"));
        assert!(source.contains("int defaultDoubleBits({double value = -0.0})"));
        assert!(source.contains(
            "int span({int start = -9223372036854775808, int end = 0xffffffffffffffff})"
        ));
        assert!(source.contains("const int ceiling = 0xffffffffffffffff;"));
        assert!(output.diagnostics().is_empty());
    }

    #[test]
    fn dart_target_preserves_string_contents_and_uuid_types_in_defaults() {
        let bindings = bindings(
            r#"
            #[export]
            pub fn echo_text(#[boltffi::default("$name ${greeting} \"quote\" \\ newline\n\0")] value: String) -> String { value }

            #[export]
            pub fn echo_uuid(#[boltffi::default("fedcba98-7654-3210-ffff-ffffffffffff")] value: uuid::Uuid) -> uuid::Uuid { value }

            #[export]
            pub fn echo_optional_uuid(#[boltffi::default("01234567-89ab-cdef-0123-456789abcdef")] value: Option<uuid::Uuid>) -> Option<uuid::Uuid> { value }

            #[export]
            pub fn echo_compact_uuid(#[boltffi::default("FEDCBA9876543210FFFFFFFFFFFFFFFF")] value: uuid::Uuid) -> uuid::Uuid { value }

            #[export]
            pub fn echo_large_float(#[boltffi::default(974192668992941184.0)] value: f64) -> f64 { value }

            #[data]
            pub enum Choice { Empty, Value(i32) }

            #[export]
            pub fn choose(#[boltffi::default(Choice::Empty)] choice: Choice) -> Choice { choice }
            "#,
        );
        let output = target(DartHost::new().package("demo"))
            .render(&bindings)
            .expect("string and UUID defaults should render");
        let source = file(&output, "demo/lib/demo.dart");

        assert!(source.contains(
            r#"String echoText({String value = "\$name \${greeting} \"quote\" \\ newline\n\u{0}"})"#
        ));
        assert!(source.contains("$$BoltUUIDValue echoUuid({$$BoltUUIDValue value = const $$BoltUUIDValue(0xfedcba9876543210, 0xffffffffffffffff)})"));
        assert!(source.contains("$$BoltUUIDValue? echoOptionalUuid({$$BoltUUIDValue? value = const $$BoltUUIDValue(0x0123456789abcdef, 0x0123456789abcdef)})"));
        assert!(source.contains("$$BoltUUIDValue echoCompactUuid({$$BoltUUIDValue value = const $$BoltUUIDValue(0xfedcba9876543210, 0xffffffffffffffff)})"));
        assert!(source.contains("double echoLargeFloat({double value = 9.741926689929412e17})"));
        assert!(source.contains("Choice choose({Choice choice = const Choice$Empty()})"));
        assert!(output.diagnostics().is_empty());
    }

    #[test]
    fn dart_target_keeps_interleaved_required_parameters_required() {
        let bindings = bindings(
            r#"
            #[export]
            pub fn combine(
                head: i32,
                #[boltffi::default(1)] left: i32,
                middle: i32,
                #[boltffi::default(2)] right: i32,
                tail: i32,
            ) -> i32 { head + left + middle + right + tail }

            #[export]
            pub async fn collision(#[boltffi::default(3)] cancellation_token: u32) -> u32 { cancellation_token }
            "#,
        );
        let output = target(DartHost::new().package("demo"))
            .render(&bindings)
            .expect("interleaved parameters should render");
        let source = file(&output, "demo/lib/demo.dart");

        assert!(source.contains("int combine(int head, {int left = 1, required int middle, int right = 2, required int tail})"));
        assert!(source.contains("Future<int> collision({int cancellationToken = 3, $$BoltCancellationToken? boltCancellationToken})"));
        assert!(output.diagnostics().is_empty());
    }

    #[test]
    fn dart_target_rejects_nullable_constructed_defaults_that_would_replace_null() {
        let bindings = bindings(
            r#"
            #[data]
            pub struct AmountFfi { pub value: i32 }

            custom_type!(
                pub Amount,
                remote = AmountRust,
                repr = AmountFfi,
                into_ffi = into_ffi,
                try_from_ffi = from_ffi
            );

            #[export]
            pub fn amount(#[boltffi::default(3)] amount: Option<AmountRust>) -> Option<AmountRust> { amount }
            "#,
        );
        let error = target(DartHost::new().package("demo"))
            .render(&bindings)
            .expect_err("nullable constructed defaults must preserve explicit null");

        assert!(matches!(
            error,
            Error::UnsupportedTarget {
                target: "dart",
                shape: "optional custom-record default",
            }
        ));
    }

    #[test]
    fn dart_target_rejects_invalid_uuid_defaults_before_emitting_bindings() {
        [
            "fedc-ba987654-3210-ffff-ffffffffffff",
            "+edcba9876543210ffffffffffffffff",
            "fedcba9876543210+fffffffffffffff",
            "+edcba98-7654-3210-ffff-ffffffffffff",
            "fedcba98-7654-3210-+fff-ffffffffffff",
        ]
        .into_iter()
        .for_each(|value| {
            let bindings = bindings(&format!(
                r#"
                #[export]
                pub fn identifier(#[boltffi::default("{value}")] value: uuid::Uuid) -> uuid::Uuid {{ value }}
                "#,
            ));
            let error = target(DartHost::new().package("demo"))
                .render(&bindings)
                .expect_err("invalid UUID defaults must fail generation");

            assert!(
                matches!(
                    error,
                    Error::UnsupportedTarget {
                        target: "dart",
                        shape: "invalid UUID default",
                    }
                ),
                "UUID default {value:?} must be rejected"
            );
        });
    }

    #[test]
    fn dart_target_uses_binding_ir_record_classification() {
        let bindings = bindings(
            r#"
            #[repr(C)]
            #[data]
            pub struct Point {
                pub x: i32,
                pub y: i32,
            }

            #[data]
            pub struct Profile {
                pub name: String,
                pub location: Point,
            }

            #[export]
            pub fn move_point(point: Point) -> Point { point }

            #[export]
            pub fn echo_profile(profile: Profile) -> Profile { profile }
            "#,
        );
        let output = target(DartHost::new().package("demo"))
            .render(&bindings)
            .expect("classified records should render");

        let source = file(&output, "demo/lib/demo.dart");
        assert!(source.contains("final class Point"));
        assert!(source.contains("extends $$ffi.Struct"));
        assert!(source.contains("factory Point._m$fromStruct"));
        assert!(source.contains("final class Profile"));
        assert!(source.contains("Profile._m$wireDecode"));
        assert!(source.contains("profile._m$wireEncode"));
        assert!(output.diagnostics().is_empty());
    }

    #[test]
    fn dart_target_writes_back_encoded_records_and_releases_the_buffer_on_error() {
        let bindings = bindings(
            r#"
            #[data]
            pub struct Profile {
                pub name: String,
                pub history: Vec<String>,
            }

            #[data(impl)]
            impl Profile {
                pub fn rename(&mut self, name: String) -> u32 {
                    self.history.push(self.name.clone());
                    self.name = name;
                    self.history.len() as u32
                }

                pub fn try_rename(&mut self, name: String) -> Result<u32, String> {
                    if name.is_empty() {
                        Err("name is empty".to_owned())
                    } else {
                        Ok(self.rename(name))
                    }
                }
            }
            "#,
        );
        let output = target(DartHost::new().package("demo"))
            .render(&bindings)
            .expect("mutable encoded records should render");
        let source = file(&output, "demo/lib/demo.dart");
        let record_start = source
            .find("final class Profile {")
            .expect("Profile record");

        insta::assert_snapshot!(&source[record_start..]);
    }

    #[test]
    fn dart_target_rejects_async_encoded_record_writeback() {
        let bindings = bindings(
            r#"
            #[data]
            pub struct Profile {
                pub name: String,
            }

            #[data(impl)]
            impl Profile {
                pub async fn rename(&mut self, name: String) {
                    self.name = name;
                }
            }
            "#,
        );
        let result = target(DartHost::new().package("demo")).render(&bindings);

        assert!(matches!(
            result,
            Err(crate::Error::UnsupportedTarget {
                target: "dart",
                shape: "asynchronous mutable encoded record receiver",
            })
        ));
    }

    #[test]
    fn dart_target_preserves_async_api_shape() {
        let bindings = bindings(
            r#"
            #[export]
            pub async fn fetch_count(seed: i32) -> i32 { seed + 1 }
            "#,
        );
        let output = target(DartHost::new().package("demo"))
            .render(&bindings)
            .expect("async functions should render");

        let source = file(&output, "demo/lib/demo.dart");
        assert!(source.contains(
            "Future<int> fetchCount(int seed, {$$BoltCancellationToken? cancellationToken})"
        ));
        assert!(source.contains("_$$BoltFFIAsync.create"));
        assert!(source.contains("pollFuture:"));
        assert!(source.contains("completeFuture:"));
        assert!(source.contains("cancelFuture:"));
        assert!(source.contains("cancellationToken: cancellationToken,"));
        assert!(
            source.contains("_pending"),
            "async polls must share one process-lifetime listener"
        );
        assert!(
            source.contains("poll_continuation_noop"),
            "runtime still exports a thread-safe no-op poll continuation"
        );
    }

    #[test]
    fn dart_target_appends_cancellation_token_to_every_async_call_shape() {
        let bindings = bindings(
            r#"
            #[export]
            pub async fn ping() {}

            #[export]
            pub struct Counter(i32);

            #[export]
            impl Counter {
                pub async fn connect() -> Self { Self(0) }

                pub async fn add(&self, amount: i32) -> i32 { amount }

                pub fn get(&self) -> i32 { self.0 }
            }
            "#,
        );
        let output = target(DartHost::new().package("demo"))
            .render(&bindings)
            .expect("async calls should render");

        let source = file(&output, "demo/lib/demo.dart");
        assert!(source.contains("Future<void> ping({$$BoltCancellationToken? cancellationToken})"));
        assert!(source.contains(
            "static Future<Counter> connect({$$BoltCancellationToken? cancellationToken})"
        ));
        assert!(
            source.contains(
                "Future<int> add(int amount, {$$BoltCancellationToken? cancellationToken})"
            )
        );
        assert!(source.contains("int $get()"));
        assert!(!source.contains("int $get({"));
    }

    #[test]
    fn dart_target_avoids_cancellation_token_name_collision() {
        let bindings = bindings(
            r#"
            #[export]
            pub async fn run(cancellation_token: i32) {}
            "#,
        );
        let output = target(DartHost::new().package("demo"))
            .render(&bindings)
            .expect("colliding async parameter should render");
        let source = file(&output, "demo/lib/demo.dart");
        assert!(source.contains(
            "Future<void> run(int cancellationToken, {$$BoltCancellationToken? boltCancellationToken})"
        ));
        assert!(source.contains("cancellationToken: boltCancellationToken,"));
        assert!(!source.contains(
            "Future<void> run(int cancellationToken, {$$BoltCancellationToken? cancellationToken})"
        ));
    }

    #[test]
    fn dart_target_completes_async_fallible_callbacks_with_outcomes() {
        let bindings = bindings(
            r#"
            #[error]
            pub enum LoadError {
                Missing,
            }

            #[export]
            #[allow(async_fn_in_trait)]
            pub trait Loader {
                async fn load(&self, key: i32) -> Result<i32, LoadError>;
            }

            #[export]
            pub fn make_loader() -> Box<dyn Loader> {
                loop {}
            }
            "#,
        );
        let output = target(DartHost::new().package("demo"))
            .render(&bindings)
            .expect("async fallible callbacks should render");
        let source = file(&output, "demo/lib/demo.dart");

        assert!(source.contains("_$$BoltFFIStatus, _$$FfiFallible_int32_t)"));
        assert!(source.contains("_l$fallible.success = _l$payload;"));
        assert!(source.contains(
            "_l$complete(complete_context, $$ffi.Struct.create<_$$BoltFFIStatus>()..code = 0, _l$fallible);"
        ));
        assert!(source.contains(
            "_l$complete(complete_context, $$ffi.Struct.create<_$$BoltFFIStatus>()..code = 0, _l$failed);"
        ));
        assert!(!source.contains("..code = 1, "));
        assert!(source.contains("if (_p$value2.outcome == 0) {"));
        assert!(source.contains("_l$completer.complete(_p$value2.success);"));
        assert!(
            source.contains("_$$BoltBufReader.fromSpan(_p$value2.error.ptr, _p$value2.error.len)")
        );
    }

    #[test]
    fn dart_target_renders_callbacks_from_the_typed_c_protocol() {
        let bindings = bindings(
            r#"
            #[export]
            pub trait Transformer {
                fn transform(&self, value: i32) -> i32;
                async fn load(&self, key: String) -> Option<i64>;
            }

            #[export]
            pub fn invoke(transformer: impl Transformer, value: i32) -> i32 {
                transformer.transform(value)
            }
            "#,
        );
        let output = target(DartHost::new().package("demo"))
            .render(&bindings)
            .expect("callbacks should render from the typed C callback protocol");

        let source = file(&output, "demo/lib/demo.dart");
        assert!(source.contains("abstract interface class Transformer"));
        assert!(source.contains("Future<int?> load(String key)"));
        assert!(source.contains("TransformerVTable extends $$ffi.Struct"));
        assert!(source.contains("_TransformerBridge.create(transformer)"));
        assert!(
            source.contains("_$$boltTrackListener($$ffi.NativeCallable.listener(_m$load))"),
            "async callback slots must use listener, not isolateLocal"
        );
        assert!(source.contains("void shutdownBoltffi()"));
        assert!(source.contains("_$$boltTrackListener"));
        assert!(
            source.contains("if (c > 127)"),
            "ASCII writeString fast path must stay in the prelude"
        );
        assert!(source.contains("BoltFFIDartShim_8demo_api11Transformer_register"));
        assert!(
            source.contains("_l$out.value = _m$transform("),
            "scalar listener write-back must use Pointer.value"
        );
        assert!(
            source.contains("BoltFFIDartShim_8demo_api11Transformer_transform"),
            "sync methods stay on the dual-path shim"
        );
        assert!(
            !source.contains("BoltFFIDartShim_8demo_api11Transformer_load"),
            "async methods must not be shimmed (wait-on-isolate deadlocks)"
        );
        assert!(output.diagnostics().is_empty());
    }

    #[test]
    fn dart_fallible_async_void_callback_invokes_the_implementation() {
        // G-01 regression: a `Future<Result<(), E>>` callback completes with
        // an empty payload buffer, so the success arm used to emit only the
        // buffer and silently discard the `await implementation.<m>(...)`.
        let bindings = bindings(
            r#"
            #[error]
            pub enum IoError {
                Failed { reason: String },
            }

            #[export]
            pub trait ByteSink {
                async fn write_all(&self, data: Vec<u8>) -> Result<(), IoError>;
            }

            #[export]
            pub fn flush(sink: impl ByteSink) {}
            "#,
        );
        let output = target(DartHost::new().package("demo"))
            .render(&bindings)
            .expect("fallible async void callback should render");

        let source = file(&output, "demo/lib/demo.dart");
        assert!(
            source.contains("await implementation.writeAll("),
            "the implementation call must be emitted before the empty \
             success payload — dropped calls silently complete without I/O"
        );
    }

    #[test]
    fn dart_shim_symbols_use_callback_register_path() {
        let bindings = bindings(
            r#"
            #[export]
            pub trait HTTPClient {
                fn ping(&self) -> i32;
            }

            #[export]
            pub fn call(client: impl HTTPClient) -> i32 {
                client.ping()
            }
            "#,
        );
        let output = target(DartHost::new().package("demo"))
            .render(&bindings)
            .expect("acronym callback should render");
        let source = file(&output, "demo/lib/demo.dart");
        assert!(
            source.contains("abstract interface class HttpClient"),
            "Dart type name still UpperCamel-of-parts"
        );
        assert!(
            source.contains("BoltFFIDartShim_8demo_api10HTTPClient_register"),
            "shim symbols must include the full callback identity"
        );
        assert!(!source.contains("BoltFFIDartShim_HTTPClient_register"));
        assert!(!source.contains("BoltFFIDartShim_HttpClient_register"));
        assert!(output.diagnostics().is_empty());
    }

    #[test]
    fn dart_target_listener_writeback_uses_ref_for_structs_and_buffers() {
        let bindings = bindings(
            r#"
            #[data]
            pub struct Point {
                pub x: f64,
                pub y: f64,
            }

            #[export]
            pub trait Mapper {
                fn n(&self, v: i32) -> i32;
                fn p(&self, point: Point) -> Point;
                fn s(&self, label: &str) -> String;
            }
            "#,
        );
        let output = target(DartHost::new().package("demo"))
            .render(&bindings)
            .expect("mapper callbacks should render");

        let source = file(&output, "demo/lib/demo.dart");
        assert!(
            source.contains("_l$out.value = _m$n("),
            "i32 out is a scalar pointer"
        );
        assert!(
            source.contains("_l$out.ref = _m$p("),
            "Point out is a struct pointer"
        );
        assert!(
            source.contains("_l$out.ref = _m$s("),
            "String out is an FfiBuf struct pointer"
        );
        assert!(output.diagnostics().is_empty());
    }

    #[test]
    fn dart_target_renders_closure_registration_from_the_typed_c_protocol() {
        let bindings = bindings(
            r#"
            #[export]
            pub fn apply(callback: impl Fn(i32) -> i32, value: i32) -> i32 {
                callback(value)
            }

            #[export]
            pub fn map_label(callback: impl Fn(String) -> String, value: String) -> String {
                callback(value)
            }

            #[export]
            pub fn maybe_apply(
                callback: Option<Box<dyn Fn(i32) -> i32>>,
                value: i32,
            ) -> i32 {
                callback.map_or(value, |callback| callback(value))
            }

            #[error]
            pub enum MathError { InvalidInput }

            #[export]
            pub fn try_apply(
                callback: impl Fn(i32) -> Result<i32, MathError>,
                value: i32,
            ) -> Result<i32, MathError> {
                callback(value)
            }
            "#,
        );
        let output = target(DartHost::new().package("demo"))
            .render(&bindings)
            .expect("closure parameters should render from the typed C closure protocol");

        let source = file(&output, "demo/lib/demo.dart");
        assert!(source.contains("int apply(int Function(int) callback, int value)"));
        assert!(source.contains("Pointer.fromFunction"));
        assert!(source.contains(".callPtr"));
        assert!(source.contains(".releasePtr"));
        assert!(source.contains(".insert("));
        assert!(source.contains("int maybeApply(int Function(int)? callback, int value)"));
        assert!(!source.contains("(int Function(int))"));
        assert!(source.contains("int tryApply(int Function(int) callback, int value)"));
        assert!(source.contains("on MathError catch"));
        assert!(output.diagnostics().is_empty());
    }

    #[test]
    fn dart_target_renders_returned_closure_ownership_from_binding_ir() {
        let bindings = bindings(
            r#"
            #[export]
            pub fn make_adder(base: i32) -> impl Fn(i32) -> i32 {
                move |value| base + value
            }

            #[export]
            pub fn make_labeler(prefix: String) -> Box<dyn Fn(String) -> String> {
                Box::new(move |value| format!("{prefix}{value}"))
            }

            #[export]
            pub fn make_optional_adder(base: i32) -> Option<Box<dyn Fn(i32) -> i32>> {
                Some(Box::new(move |value| base + value))
            }

            #[export]
            pub async fn make_async_adder(base: i32) -> Box<dyn Fn(i32) -> i32> {
                Box::new(move |value| base + value)
            }

            #[export]
            pub fn try_make_adder(
                base: i32,
            ) -> Result<Box<dyn Fn(i32) -> i32>, String> {
                Ok(Box::new(move |value| base + value))
            }

            #[export]
            pub fn make_checker() -> impl Fn(i32) -> Result<i32, String> {
                |value| Ok(value)
            }
            "#,
        );
        let output = target(DartHost::new().package("demo"))
            .render(&bindings)
            .expect("returned closures should render from the typed closure protocol");

        let source = file(&output, "demo/lib/demo.dart");
        assert!(source.contains("int Function(int) makeAdder(int $base)"));
        assert!(source.contains("String Function(String) makeLabeler(String prefix)"));
        assert!(source.contains("int Function(int)? makeOptionalAdder(int $base)"));
        assert!(source.contains(
            "Future<int Function(int)> makeAsyncAdder(int $base, {$$BoltCancellationToken? cancellationToken})"
        ));
        assert!(source.contains("int Function(int) tryMakeAdder(int $base)"));
        assert!(source.contains("int Function(int) makeChecker()"));
        assert!(source.contains("_$$BoltFFIClosure"));
        assert!(source.contains("_$$BoltReturnedClosureOwner"));
        assert!(source.contains("returnedClosureOwner.invoke.cast<$$ffi.NativeFunction"));
        assert!(source.contains("returnedClosureOwner.context"));
        assert!(output.diagnostics().is_empty());
    }

    #[test]
    fn dart_target_renders_scalar_options_and_direct_vectors() {
        let bindings = bindings(
            r#"
            #[repr(C)]
            #[data]
            pub struct Point { pub x: i32, pub y: i32 }

            #[export]
            pub fn maybe(value: Option<i64>) -> Option<i64> { value }

            #[export]
            pub fn points(values: Vec<Point>) -> Vec<Point> { values }

            #[export]
            pub fn offsets(values: Vec<isize>) -> Vec<isize> { values }
            "#,
        );
        let output = target(DartHost::new().package("demo"))
            .render(&bindings)
            .expect("classified option and direct-vector crossings should render");

        let source = file(&output, "demo/lib/demo.dart");
        assert!(source.contains("int? maybe(int? value)"));
        assert!(source.contains("List<Point> points(List<Point> values)"));
        assert!(source.contains("$$typed_data.Int64List offsets($$typed_data.Int64List values)"));
        assert!(source.contains("ptr.cast<$$ffi.IntPtr>() + _l$index).value = values[_l$index]"));
        assert!(source.contains("List<int>.generate"));
        assert!(!source.contains("cast<$$ffi.IntPtr>().asTypedList"));
        assert!(source.contains("_m$writeStruct"));
        assert!(
            source.contains("_$$BoltStoragePool.acquireStorage"),
            "direct vec params must use the byte pool, not a fresh calloc"
        );
        assert!(output.diagnostics().is_empty());
    }

    #[test]
    fn dart_target_wire_codecs_step_over_direct_record_padding() {
        let bindings = bindings(include_str!(
            "../../../tests/fixtures/source/records/padded_direct_record.rs"
        ));
        let output = target(DartHost::new().package("demo"))
            .render(&bindings)
            .expect("padded direct record should render");
        let source = file(&output, "demo/lib/demo.dart");
        for expected in [
            "tag: _p$reader.readU16(),",
            "value: _p$reader.skip(2).readI32(),",
            "flag: _p$reader.readU8(),",
            "_p$reader.skip(3);",
            "_p$writer.pad(2);",
            "_p$writer.pad(3);",
            "int _m$wireEncodedSize() => 2 + 2 + 4 + 1 + 3;",
            "_$$BoltWireDecoder skip(int size)",
            "void pad(int size)",
        ] {
            assert!(source.contains(expected), "missing `{expected}`");
        }
    }

    #[test]
    fn dart_target_preserves_builtin_and_map_api_types() {
        let bindings = bindings(
            r#"
            use std::collections::HashMap;
            use uuid::Uuid;

            #[export]
            pub fn echo_uuid(value: Uuid) -> Uuid { value }

            #[export]
            pub fn echo_scores(
                values: HashMap<String, i32>,
            ) -> HashMap<String, i32> {
                values
            }
            "#,
        );
        let output = target(DartHost::new().package("demo"))
            .render(&bindings)
            .expect("builtins and maps should retain their classified wire contracts");

        let source = file(&output, "demo/lib/demo.dart");
        assert!(source.contains("$$BoltUUIDValue echoUuid($$BoltUUIDValue value)"));
        assert!(source.contains("Map<String, int> echoScores(Map<String, int> values)"));
        assert!(source.contains("readMap"));
        assert!(source.contains("writeUUID"));
        assert!(output.diagnostics().is_empty());
    }

    #[test]
    fn dart_target_preserves_nested_wire_representations() {
        let bindings = bindings(
            r#"
            use url::Url;

            #[repr(u8)]
            #[data]
            pub enum Mode { Fast = 1, Slow = 2 }

            #[repr(u64)]
            #[data]
            pub enum WideMode { Fast = 1, Slow = 2 }

            #[data]
            pub struct Request {
                pub mode: Mode,
                pub wide_mode: WideMode,
                pub endpoint: Url,
                pub result: Result<i32, String>,
            }

            #[export]
            pub fn echo_request(request: Request) -> Request { request }
            "#,
        );
        let output = target(DartHost::new().package("demo"))
            .render(&bindings)
            .expect("nested wire values should render");

        let source = file(&output, "demo/lib/demo.dart");
        assert!(source.contains("$$BoltResult<int, $$BoltException> result;"));
        assert!(source.contains("Mode._m$fromDiscriminant(_p$reader.readU8())"));
        assert!(source.contains("_p$writer.writeU8((mode).value);"));
        assert!(source.contains("WideMode._m$fromDiscriminant(_p$reader.readU64())"));
        assert!(source.contains("_p$writer.writeU64((wideMode).value);"));
        assert!(source.contains("((endpoint).toString().length * 3)"));
        assert!(source.contains("$$BoltResult.err($$BoltException(_p$reader.readString()))"));
        assert!(source.contains(".writeString(_l$boltffiValue0.message);"));
        assert!(source.contains("utf8.encode(_l$boltffiValue0.message).length"));
        assert!(output.diagnostics().is_empty());
    }

    #[test]
    fn dart_target_preserves_model_api_and_value_semantics() {
        let bindings = bindings(
            r#"
            #[repr(C)]
            #[data]
            pub struct Point { pub x: i32, pub y: i32 }

            #[data(impl)]
            impl Point {
                pub fn new(x: i32, y: i32) -> Self { Self { x, y } }
            }

            #[data]
            pub enum Message {
                Ping,
                Values { items: Vec<i32> },
            }

            #[export]
            pub struct Counter;

            #[export]
            impl Counter {
                pub fn create() -> Self { Self }
                pub fn get(&self) -> i32 { 0 }
                pub fn dispose(&self) {}
            }

            #[export]
            pub fn echo_message(message: Message) -> Message { message }
            "#,
        );
        let output = target(DartHost::new().package("demo"))
            .render(&bindings)
            .expect("established Dart model APIs should render");

        let source = file(&output, "demo/lib/demo.dart");
        assert!(source.contains("Point $new(int x, int y)"));
        assert!(source.contains("const factory Message.ping() = Message$Ping;"));
        assert!(source.contains("const factory Message.values({"));
        assert!(source.contains("void dispose$()"));
        assert!(source.contains("void dispose()"));
        assert!(source.contains("int $get()"));
        assert!(source.contains("bool operator ==(Object other)"));
        assert!(source.contains("_$$BoltUtil.listCompare(items, other.items"));
        assert!(source.contains("_$$BoltUtil.listHash(items"));
        assert!(output.diagnostics().is_empty());
    }

    #[test]
    fn dart_target_preserves_single_element_record_syntax() {
        let bindings = bindings(
            r#"
            #[export]
            pub fn echo_single(value: (i32,)) -> (i32,) { value }
            "#,
        );
        let output = target(DartHost::new().package("demo"))
            .render(&bindings)
            .expect("single-element tuples should render as Dart records");

        let source = file(&output, "demo/lib/demo.dart");
        assert!(source.contains("(int,) echoSingle((int,) value)"));
        assert!(source.contains("_l$decodedResult = (_l$resultReader.readI32(),);"));
        assert!(source.contains("writeI32(value.$1);"));
        assert!(output.diagnostics().is_empty());
    }

    #[test]
    fn dart_target_rejects_unadvertised_interned_strings_before_rendering() {
        let bindings = bindings(
            r#"
            use boltffi::InternedString;

            boltffi::interned_string_pool! {
                pub BrowserName { Chrome = "Chrome" }
            }

            #[export]
            pub fn browser() -> InternedString<BrowserName> {
                BrowserName::CHROME
            }
            "#,
        );
        let output = target(DartHost::new().package("demo"))
            .render_partial(&bindings)
            .expect("partial Dart generation should report unsupported interned strings");

        let source = file(&output, "demo/lib/demo.dart");
        assert!(!source.contains("String browser()"));
        assert_eq!(output.coverage().unsupported().len(), 1);
        assert_eq!(
            output.coverage().unsupported()[0].reason(),
            "capability was not advertised"
        );
    }

    #[test]
    fn dart_target_renders_stream_delivery_modes_from_binding_ir() {
        let bindings = bindings(
            r#"
            use boltffi::EventSubscription;
            use std::sync::Arc;

            #[data]
            pub struct Message { pub text: String }

            #[export]
            pub struct Engine;

            #[export]
            impl Engine {
                #[ffi_stream(item = i32)]
                pub fn values(&self) -> Arc<EventSubscription<i32>> { loop {} }

                #[ffi_stream(item = Message, mode = "batch")]
                pub fn messages(&self) -> Arc<EventSubscription<Message>> { loop {} }

                #[ffi_stream(item = i32, mode = "callback")]
                pub fn ticks(&self) -> Arc<EventSubscription<i32>> { loop {} }
            }
            "#,
        );
        let output = target(DartHost::new().package("demo"))
            .render(&bindings)
            .expect("stream delivery modes should render from Binding IR");

        let source = file(&output, "demo/lib/demo.dart");
        assert!(source.contains("$$async.Stream<int> values()"));
        assert!(source.contains("$$BoltStreamPopBatchHandle<Message> messages()"));
        assert!(
            source.contains("$$async.StreamSubscription<int> ticks(void Function(int) callback)")
        );
        assert!(source.contains("$$ffi.NativeCallable.listener(streamCallback)"));
        assert!(source.contains("$$ffi.UintPtr Function($$ffi.Uint64, _$$BoltFFISpan)"));
        assert!(source.contains(
            "final _l$output = $$ffi.Struct.create<_$$BoltFFISpan>()..ptr = _l$storage.ptr..len = batchSize;"
        ));
        assert!(source.contains("_pop_batch(handle, _l$output);"));
        assert!(source.contains("_pop_batch(handle, batchSize);"));
        assert!(source.contains(
            "} finally {\n          _l$storage.dispose();\n        }\n        _l$items.forEach(controller.add);"
        ));
        assert!(
            source.contains("} finally {\n          _f$boltffi_free_buf(_l$buffer);\n        }")
        );
        assert!(source.contains("unsubscribeFn(handle);"));
        assert!(source.contains("if (!pollPending) release();"));
        assert!(output.diagnostics().is_empty());
    }

    #[test]
    fn dart_target_drops_dead_catch_after_object_error_binding() {
        let bindings = bindings(
            r#"
            #[export]
            pub trait MessageSink {
                fn render(&self, key: i32) -> Result<String, String>;
            }

            #[export]
            pub fn render_with(sink: impl MessageSink, key: i32) -> Result<String, String> {
                sink.render(key)
            }
            "#,
        );
        let output = target(DartHost::new().package("demo"))
            .render(&bindings)
            .expect("string-error callback should render");

        let source = file(&output, "demo/lib/demo.dart");
        assert!(
            source.contains("on Object catch"),
            "string payloads bind `Object`, {source}"
        );
        assert!(
            !source.contains("} catch (_l$unexpectedError)"),
            "a `catch` after `on Object catch` is unreachable, {source}"
        );
        assert!(output.diagnostics().is_empty());
    }

    #[test]
    fn dart_target_skips_dead_binders_in_optional_codecs() {
        let bindings = bindings(
            r#"
            #[data]
            pub enum Shade { Light, Dark }

            #[data]
            pub struct Config {
                pub endpoint: Option<String>,
            }

            #[export]
            pub fn paint(
                shade: Option<Shade>,
                tags: Option<Vec<i32>>,
                pairs: Vec<(i32, i32)>,
                config: Config,
            ) {}
            "#,
        );
        let output = target(DartHost::new().package("demo"))
            .render(&bindings)
            .expect("optional parameters should render");

        let source = file(&output, "demo/lib/demo.dart");
        assert!(
            source.contains("((shade) == null ? 0 : 4)"),
            "constant-size optionals need no unwrap local, {source}"
        );
        assert!(
            !source.contains("shade!"),
            "null-checked values promote without `!`, {source}"
        );
        assert!(
            source.contains("(_l$boltffiValue0).length * (4)"),
            "constant element sizes collapse the fold, {source}"
        );
        assert!(!source.contains("= tags!;"), "{source}");
        assert!(
            source.contains("(pairs).length * (4 + 4)"),
            "additive element sizes stay parenthesized, {source}"
        );
        assert!(
            source.contains("if (endpoint case final _l$boltffiValue0?)"),
            "nullable fields bind via a scoped null-check pattern, {source}"
        );
        assert!(
            source.contains(
                "final _l$boltffiValue0 = endpoint; return _l$boltffiValue0 == null ? 0 :"
            ),
            "size expressions null-check the bound local, {source}"
        );
        assert!(output.diagnostics().is_empty());
    }
}
