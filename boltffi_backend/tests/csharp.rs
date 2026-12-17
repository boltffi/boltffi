use std::{fs, path::Path, process::Command, sync::Mutex, time::UNIX_EPOCH};

use boltffi_backend::{
    BackendError, FilePath, GeneratedFile, GeneratedOutput, Target, bridge::c::CBridge,
    target::csharp::CSharpHost,
};

mod support;

use support::{bindings, fixture};

static DOTNET_BUILD_LOCK: Mutex<()> = Mutex::new(());

const MODULE_RECORD: &str = r#"
        #[data]
        pub struct Demo {
            pub value: i32,
        }

        #[export]
        pub fn make_demo() -> Demo {
            Demo { value: 1 }
        }
        "#;

const HANDLER_TRAIT: &str = r#"
        #[export]
        pub trait Handler {
            fn invoke(&self, value: String) -> String;
        }
        "#;

const DIRECT_STREAMS: &str = r#"
        use boltffi::EventSubscription;
        use std::sync::Arc;

        #[repr(C)]
        #[data]
        pub struct Point {
            pub x: f64,
            pub y: f64,
        }

        #[repr(i32)]
        #[data]
        pub enum Phase {
            Idle,
            Running,
        }

        #[export]
        pub struct Engine;

        #[export]
        impl Engine {
            #[ffi_stream(item = i32, mode = "batch")]
            pub fn counts(&self) -> Arc<EventSubscription<i32>> { loop {} }

            #[ffi_stream(item = bool, mode = "batch")]
            pub fn flags(&self) -> Arc<EventSubscription<bool>> { loop {} }

            #[ffi_stream(item = Phase, mode = "batch")]
            pub fn phases(&self) -> Arc<EventSubscription<Phase>> { loop {} }

            #[ffi_stream(item = Point, mode = "batch")]
            pub fn points(&self) -> Arc<EventSubscription<Point>> { loop {} }

            #[ffi_stream(item = String, mode = "batch")]
            pub fn names(&self) -> Arc<EventSubscription<String>> { loop {} }
        }
        "#;

const SWITCH_STREAM: &str = r#"
        use boltffi::EventSubscription;
        use std::sync::Arc;

        #[repr(C)]
        #[data]
        pub struct Switches {
            pub mask: u32,
            pub first: bool,
            pub second: bool,
            pub third: bool,
            pub fourth: bool,
        }

        #[export]
        pub struct Panel;

        #[export]
        impl Panel {
            #[ffi_stream(item = Switches, mode = "batch")]
            pub fn switches(&self) -> Arc<EventSubscription<Switches>> { loop {} }
        }
        "#;

const SWITCH_VECTORS: &str = r#"
        #[repr(C)]
        #[data]
        pub struct Switches {
            pub mask: u32,
            pub first: bool,
            pub second: bool,
            pub third: bool,
            pub fourth: bool,
        }

        #[export]
        pub fn count_on(switches: Vec<Switches>) -> u32 { 0 }

        #[export]
        pub fn all_off() -> Vec<Switches> { Vec::new() }

        #[export]
        pub fn flip_all(switches: &mut [Switches]) {}
        "#;

const HELPER_COLLISIONS: &str = r#"
        #[export]
        pub fn notify(status: i32, boltffi_status: i32) {
            let _ = (status, boltffi_status);
        }

        #[export]
        pub fn notify_single(status: i32) {
            let _ = status;
        }

        #[export]
        pub fn notify_text(status: i32, boltffi_status: i32, value: String) {
            let _ = (status, boltffi_status, value);
        }

        #[export]
        pub async fn fetch(
            cancellation_token: i32,
            boltffi_cancellation_token: i32,
            boltffi_status: i32,
            boltffi_future: i32,
            boltffi_result: i32,
        ) -> i32 {
            cancellation_token + boltffi_cancellation_token + boltffi_status
                + boltffi_future + boltffi_result
        }


        #[export]
        pub async fn fetch_single(cancellation_token: i32) -> i32 {
            cancellation_token
        }
        "#;

const SINGLE_ELEMENT_TUPLES: &str = r#"
        #[export]
        pub const ONLY: (u32,) = (1,);
        #[data]
        pub struct TupleRecord {
            pub number: (u32,),
            pub text: (String,),
        }
        #[export]
        pub fn echo_only(value: (u32,)) -> (u32,) { value }
        #[export]
        pub fn echo_nested(value: ((u32,), String)) -> ((u32,), String) { value }
    "#;

const VEC_U8_FUNCTION: &str = r#"
        #[export]
        pub fn echo_bytes(value: Vec<u8>) -> Vec<u8> { value }
        "#;

const STANDALONE_WIRE_TYPES: &str = r#"
        #[data]
        pub struct Profile {
            pub name: String,
        }

        #[data]
        pub enum Shape {
            Empty,
            Label(String),
        }
        "#;

const SIBLING_SHADOW: &str = r#"
        #[data]
        pub struct ServerInfo {
            pub version: String,
        }

        #[export]
        pub struct ParseClient {
            id: i32,
        }

        #[export]
        impl ParseClient {
            pub fn new(id: i32) -> Self { Self { id } }

            pub fn server_info(&self) -> Result<ServerInfo, String> {
                Ok(ServerInfo { version: "1".to_string() })
            }
        }

        #[export]
        pub fn apply_server_info(
            f: impl Fn(ServerInfo) -> ServerInfo,
            value: ServerInfo,
        ) -> ServerInfo {
            f(value)
        }
        "#;

const FREE_FUNCTION_SHADOW: &str = r#"
        #[data]
        pub struct ServerInfo {
            pub version: String,
        }

        #[export]
        pub fn server_info() -> Result<ServerInfo, String> {
            Ok(ServerInfo { version: "1".to_string() })
        }

        #[export]
        pub fn apply_server_info(
            f: impl Fn(ServerInfo) -> ServerInfo,
            value: ServerInfo,
        ) -> ServerInfo {
            f(value)
        }
        "#;

const NON_TRAILING_DEFAULTS: &str = r#"
        #[export]
        pub fn non_trailing_defaults(
            #[boltffi::default(-1)] signed_byte: i8,
            #[boltffi::default(2)] byte: u8,
            #[boltffi::default(-3)] short: i16,
            #[boltffi::default(7)] limit: Option<u16>,
            #[boltffi::default(0.5)] ratio: Option<f32>,
            #[boltffi::default(DefaultMode::Quiet)] mode: DefaultMode,
            #[boltffi::default(3)] native_signed: isize,
            #[boltffi::default(4)] native_unsigned: usize,
            required: i32,
        ) {}

        #[export]
        pub fn native_boundaries(
            #[boltffi::default(-9223372036854775808)] lower: isize,
            #[boltffi::default(18446744073709551615)] upper: usize,
            required: i32,
        ) {}

        #[export]
        pub fn optional_closure(
            #[boltffi::default(None)] callback: Option<Box<dyn Fn(i32) -> i32>>,
            value: i32,
        ) -> i32 { value }

        #[export]
        pub struct RuntimeDefaults;

        #[export]
        impl RuntimeDefaults {
            pub fn new(#[boltffi::default(5)] amount: AmountRust) -> Self { Self }

            pub fn amount(&self, #[boltffi::default(5)] amount: AmountRust) -> i32 { 0 }

            pub async fn start(#[boltffi::default(5)] amount: AmountRust) -> Self { Self }

            pub async fn async_amount(&self, #[boltffi::default(5)] amount: AmountRust) -> i32 { 0 }
        }

        #[repr(u8)]
        #[data]
        pub enum RuntimeMode { Low, High }

        #[data(impl)]
        impl RuntimeMode {
            pub fn amount(&self, #[boltffi::default(5)] amount: AmountRust) -> i32 { 0 }

            pub async fn async_amount(&self, #[boltffi::default(5)] amount: AmountRust) -> i32 { 0 }
        }

        #[data]
        pub enum Choice { Empty, Value(i32) }

        #[export]
        pub fn mixed_defaults(
            #[boltffi::default(5)] amount: AmountRust,
            #[boltffi::default(Choice::Empty)] choice: Choice,
            #[boltffi::default(7)] limit: Option<u16>,
            required: i32,
        ) {}

        #[export]
        pub fn optional_record_defaults(
            #[boltffi::default(5)] amount: AmountRust,
            #[boltffi::default(6)] optional_amount: Option<AmountRust>,
        ) {}
        "#;

const RUNTIME_DEFAULT_CALLS: &str = r#"
                using Demo;
                using static Demo.Demo;

                public static class RuntimeDefaultCalls
                {
                    public static void Compile()
                    {
                        ManyDefaults(required: 1);
                        ManyDefaults(required: 1, amount7: new Amount7(7));
                        ManyDefaults(required: 1, amount0: new Amount0(5), constant15: 2);
                    }
                }
                "#;

fn target(host: CSharpHost) -> Target<CSharpHost, CBridge> {
    host.into_target().expect("C# target")
}

fn native_host() -> CSharpHost {
    CSharpHost::new().native_library("demo_native")
}

fn company_host() -> CSharpHost {
    CSharpHost::new()
        .namespace("Company.Bindings")
        .expect("valid namespace")
        .native_library("demo_native")
}

fn module_class_host(name: &str) -> CSharpHost {
    CSharpHost::new()
        .module_class(name)
        .expect("valid module class")
}

fn render(host: CSharpHost, source: &str) -> GeneratedOutput {
    target(host)
        .render(&bindings(source))
        .expect("C# target renders")
}

fn file<'output>(output: &'output GeneratedOutput, name: &str) -> &'output str {
    output
        .files()
        .iter()
        .find(|file| file.path().as_path() == Path::new(name))
        .map(|file| file.contents())
        .unwrap_or_else(|| panic!("generated {name}"))
}

fn sources(output: &GeneratedOutput) -> String {
    output.files().iter().map(|file| file.contents()).collect()
}

fn assert_contains_all(source: &str, expected: &[&str]) {
    expected
        .iter()
        .for_each(|line| assert!(source.contains(line), "missing {line} in:\n{source}"));
}

fn many_defaults_source(runtime_default_count: usize) -> String {
    let records = (0..runtime_default_count)
        .map(|index| {
            format!(
                r#"
                #[data]
                pub struct Amount{index} {{ pub value: i32 }}

                custom_type!(
                    pub CustomAmount{index},
                    remote = AmountRust{index},
                    repr = Amount{index},
                    into_ffi = amount_into_ffi{index},
                    try_from_ffi = amount_from_ffi{index}
                );
                "#
            )
        })
        .collect::<String>();
    let parameters = (0..runtime_default_count)
        .map(|index| format!("#[boltffi::default(3)] amount{index}: AmountRust{index}"))
        .chain((0..16).map(|index| format!("#[boltffi::default(7)] constant{index}: i32")))
        .chain(["required: i32".to_owned()])
        .collect::<Vec<_>>()
        .join(",");
    format!("{records} #[export] pub fn many_defaults({parameters}) {{}}")
}

fn non_trailing_defaults_source() -> String {
    format!(
        "{}{NON_TRAILING_DEFAULTS}",
        fixture("exports/parameter_defaults")
    )
}

struct Program {
    name: &'static str,
    host: CSharpHost,
    source: String,
    extras: &'static [(&'static str, &'static str)],
}

impl Program {
    fn new(name: &'static str, host: CSharpHost, source: impl Into<String>) -> Self {
        Self {
            name,
            host,
            source: source.into(),
            extras: &[],
        }
    }

    fn with(mut self, extras: &'static [(&'static str, &'static str)]) -> Self {
        self.extras = extras;
        self
    }

    fn compile(self) {
        let mut output = render(self.host, &self.source);
        self.extras.iter().for_each(|(path, contents)| {
            output.append(GeneratedOutput::new(
                vec![GeneratedFile::new(
                    FilePath::new(*path).expect("call-site path"),
                    *contents,
                )],
                Vec::new(),
            ));
        });
        let directory = std::env::temp_dir().join(format!(
            "csharp-{}-{}",
            self.name,
            UNIX_EPOCH.elapsed().expect("system clock").as_nanos()
        ));
        let src = directory.join("src");
        output
            .files()
            .iter()
            .filter(|file| {
                file.path()
                    .as_path()
                    .extension()
                    .is_some_and(|extension| extension == "cs")
            })
            .for_each(|file| {
                let path = src.join(file.path().as_path());
                fs::create_dir_all(path.parent().expect("generated C# parent"))
                    .expect("create generated C# parent directory");
                fs::write(&path, file.contents()).expect("write generated C# source");
            });
        fs::write(
            directory.join("Smoke.csproj"),
            r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFramework>net10.0</TargetFramework>
    <Nullable>enable</Nullable>
    <AllowUnsafeBlocks>true</AllowUnsafeBlocks>
  </PropertyGroup>
</Project>
"#,
        )
        .expect("write smoke csproj");

        let build = Command::new("dotnet")
            .arg("build")
            .arg(directory.join("Smoke.csproj"))
            .arg("--nologo")
            .env("APPDATA", directory.join("appdata"))
            .output()
            .expect("dotnet build should execute");
        assert!(
            build.status.success(),
            "generated C# for {} failed to build:\nstdout:\n{}\nstderr:\n{}",
            self.name,
            String::from_utf8_lossy(&build.stdout),
            String::from_utf8_lossy(&build.stderr)
        );
        fs::remove_dir_all(&directory).expect("remove dotnet smoke directory");
    }
}

fn programs() -> Vec<Program> {
    vec![
        Program::new(
            "parameter-defaults",
            native_host(),
            fixture("exports/parameter_defaults"),
        ),
        Program::new(
            "runtime-default-limit",
            native_host(),
            many_defaults_source(8),
        )
        .with(&[("RuntimeDefaultCalls.cs", RUNTIME_DEFAULT_CALLS)]),
        Program::new(
            "default-call-sites",
            native_host(),
            non_trailing_defaults_source(),
        )
        .with(&[(
            "DefaultArguments.cs",
            include_str!("fixtures/csharp/default_arguments.cs"),
        )]),
        Program::new(
            "module-record-control",
            native_host(),
            MODULE_RECORD.replace("Demo", "Widget"),
        ),
        Program::new(
            "module-record-collision",
            module_class_host("DemoApi"),
            MODULE_RECORD,
        ),
        Program::new(
            "module-callback-companions",
            module_class_host("handlerProxy"),
            HANDLER_TRAIT,
        ),
        Program::new(
            "module-unused-runtime",
            module_class_host("WireReader"),
            "#[export] pub fn ping() {}",
        ),
        Program::new("direct-stream-batches", CSharpHost::new(), DIRECT_STREAMS),
        Program::new(
            "direct-stream-bool-records",
            CSharpHost::new(),
            SWITCH_STREAM,
        ),
        Program::new(
            "record-vectors-bool-fields",
            CSharpHost::new(),
            SWITCH_VECTORS,
        ),
        Program::new("helper-name-collisions", native_host(), HELPER_COLLISIONS),
        Program::new(
            "single-element-tuples",
            native_host(),
            SINGLE_ELEMENT_TUPLES,
        ),
        Program::new("vec-u8-wire-runtime", company_host(), VEC_U8_FUNCTION),
        Program::new(
            "standalone-wire-types",
            company_host(),
            STANDALONE_WIRE_TYPES,
        ),
        Program::new("sibling-shadow", company_host(), SIBLING_SHADOW),
        Program::new("free-function-shadow", company_host(), FREE_FUNCTION_SHADOW),
        Program::new(
            "custom-type-default",
            company_host(),
            fixture("records/custom_type_default"),
        ),
    ]
}

#[test]
fn generated_csharp_compiles_with_dotnet_when_available() {
    let _dotnet_build_guard = DOTNET_BUILD_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if Command::new("dotnet").arg("--version").output().is_err() {
        return;
    }
    programs().into_iter().for_each(Program::compile);
}

#[test]
fn csharp_parameter_defaults_use_optional_arguments_and_runtime_overloads() {
    let output = render(native_host(), &fixture("exports/parameter_defaults"));
    assert_contains_all(
        &sources(&output),
        &[
            "string greeting = \"world\"",
            "uint times = 3U",
            "long offset = -1L",
            "bool shout = true",
            "float ratio = 0.5F",
            "ushort? limit = (ushort)7",
            "public Server(ushort port = (ushort)8080)",
            "public DefaultCounter(int start = 10)",
            "Offset(int step = 1)",
            "DefaultParameterValue(20)] int start, int offset",
            "AsyncDefault(uint value = 9U, global::System.Threading.CancellationToken",
            "Span(long start = -9223372036854775808L, ulong end = 18446744073709551615UL)",
            "DefaultAmount()\n            => DefaultAmount(new global::Demo.DefaultAmount(5));",
        ],
    );
}

#[test]
fn csharp_rejects_runtime_defaults_with_identical_overload_signatures() {
    [
        r#"
        #[export]
        pub fn ambiguous(
            #[boltffi::default(3)] first: AmountRust,
            #[boltffi::default(4)] second: AmountRust,
        ) {}
        "#,
        r#"
        #[data]
        pub enum Choice { Empty, Value(i32) }

        #[export]
        pub fn ambiguous(
            #[boltffi::default(Choice::Empty)] first: Choice,
            middle: Option<Choice>,
            #[boltffi::default(Choice::Empty)] last: Choice,
        ) {}
        "#,
    ]
    .into_iter()
    .for_each(|declaration| {
        let source = format!("{}{declaration}", fixture("exports/parameter_defaults"));
        let error = target(native_host())
            .render(&bindings(&source))
            .expect_err("identical C# overload signatures must be rejected");
        assert!(
            error.to_string().contains("indistinguishable C# overloads"),
            "{error}"
        );
    });
}

#[test]
fn csharp_bounds_runtime_default_overloads_without_limiting_constant_defaults() {
    [8, 9, 20].into_iter().for_each(|runtime_default_count| {
        let result =
            target(native_host()).render(&bindings(&many_defaults_source(runtime_default_count)));
        if runtime_default_count > 8 {
            let error = result.expect_err("excessive runtime defaults must be rejected");
            assert!(
                error.to_string().contains("more than 8 runtime defaults"),
                "{error}"
            );
            return;
        }

        let output = result.expect("eight runtime defaults should render");
        assert_eq!(
            file(&output, "Demo.cs")
                .matches("public static void ManyDefaults(")
                .count(),
            256
        );
    });
}

#[test]
fn csharp_module_class_collides_with_exported_record() {
    let bindings = bindings(MODULE_RECORD);
    let error = target(CSharpHost::new()).render(&bindings).unwrap_err();
    assert!(
        matches!(error, BackendError::CSharpModuleClassCollision { ref name, .. } if name == "Demo")
    );
    assert!(error.to_string().contains("targets.csharp.module_class"));

    let output = target(module_class_host("DemoApi"))
        .render(&bindings)
        .expect("distinct module class should render");
    assert!(file(&output, "DemoApi.cs").contains("public static class DemoApi"));
    assert!(
        output
            .files()
            .iter()
            .any(|file| file.path().as_path() == Path::new("Demo.cs"))
    );
}

#[test]
fn csharp_module_class_cannot_shadow_generated_types() {
    let enum_constants = fixture("constant/associated");
    let enum_methods = fixture("associated/enum_callables");
    let closure = fixture("exports/closure_parameter");
    let stream = fixture("stream/protocol_functions");
    let exceptions = fixture("enums/error_message");
    let ping = "#[export] pub fn ping() {}";
    let async_text = "#[export] pub async fn text(value: String) -> String { value }";
    let cases: [(&str, &str, &[&str]); 9] = [
        (
            "a callback companion",
            HANDLER_TRAIT,
            &["HandlerProxy", "HandlerBridge", "BoltFFICallbackHandle"],
        ),
        (
            "a stream companion",
            &stream,
            &[
                "EnginePointsStreamRuntime",
                "EnginePointsSubscription",
                "EngineNamesStreamRuntime",
                "EngineTicksStreamRuntime",
                "EngineTicksCancellable",
            ],
        ),
        (
            "an enum constants companion",
            &enum_constants,
            &["ModeConstants"],
        ),
        ("an enum methods companion", &enum_methods, &["ModeMethods"]),
        (
            "an exception type",
            &exceptions,
            &["ServiceErrorException", "RecordErrorException"],
        ),
        (
            "an emitted runtime type",
            async_text,
            &[
                "FfiStatus",
                "FfiBuf",
                "WireReader",
                "WireWriter",
                "BoltException",
                "BoltFFIAsync",
            ],
        ),
        (
            "an emitted closure type",
            &closure,
            &["BoltFFIOwnedClosure"],
        ),
        (
            "a case-insensitive output file",
            "#[data] pub struct Demo { pub value: i32 }",
            &["demo"],
        ),
        ("the native methods class", ping, &["NativeMethods"]),
    ];
    cases.into_iter().for_each(|(shadowed, source, names)| {
        let bindings = bindings(source);
        names.iter().for_each(|name| {
            let output = target(module_class_host(name)).render(&bindings);
            assert!(
                matches!(
                    output,
                    Err(BackendError::CSharpModuleClassCollision { name: ref collision, .. })
                        if collision == name
                ),
                "module class {name} must not shadow {shadowed}"
            );
        });
    });
}

#[test]
fn csharp_direct_stream_batches_lend_a_pinned_span() {
    let output = render(CSharpHost::new(), DIRECT_STREAMS);
    let sources = sources(&output);
    [
        ("Counts", "int", "(nint)pointer"),
        ("Flags", "bool", "(nint)pointer"),
        ("Phases", "Phase", "(nint)pointer"),
        ("Points", "Point", "aligned.Pointer"),
    ]
    .into_iter()
    .for_each(|(stream, item, pointer)| {
        assert_contains_all(
            &sources,
            &[
                &format!(
                    "internal static extern nuint NativeEngine{stream}PopBatch(ulong subscription, FfiSpan output);"
                ),
                &format!("fixed ({item}* pointer = items)"),
                &format!(
                    "count = NativeMethods.NativeEngine{stream}PopBatch(subscription, new FfiSpan {{ ptr = {pointer}, len = maxCount }});"
                ),
            ],
        );
    });
    assert!(sources.contains(
        "internal static extern FfiBuf NativeEngineNamesPopBatch(ulong subscription, nuint maxCount);"
    ));
    assert!(!sources.contains("outputCapacity"));
}

#[test]
fn csharp_direct_stream_batches_use_the_compiled_offsets_for_boolean_fields() {
    let output = render(CSharpHost::new(), SWITCH_STREAM);
    assert_contains_all(
        file(&output, "Switches.cs"),
        &[
            "[StructLayout(LayoutKind.Explicit, Size = 8)]",
            "[field: FieldOffset(0)] uint Mask",
            "[field: FieldOffset(4)] [field: MarshalAs(UnmanagedType.I1)] bool First",
            "[field: FieldOffset(7)] [field: MarshalAs(UnmanagedType.I1)] bool Fourth",
        ],
    );
    assert_contains_all(
        &sources(&output),
        &[
            "fixed (Switches* pointer = items)",
            "NativePanelSwitchesPopBatch(subscription, new FfiSpan { ptr = (nint)pointer, len = maxCount })",
        ],
    );
}

#[test]
fn csharp_record_vectors_with_bool_fields_use_bulk_transfers() {
    let sources = sources(&render(CSharpHost::new(), SWITCH_VECTORS));
    assert_contains_all(
        &sources,
        &[
            "fixed (global::Demo.Switches* pointer0 = buffer0)",
            "ReadRawArray<global::Demo.Switches>()",
            "NativeFlipAll(switchesBytes, ref switchesWriteback)",
        ],
    );
}

#[test]
fn csharp_generated_helpers_do_not_shadow_exported_parameters() {
    let output = render(native_host(), HELPER_COLLISIONS);
    let module = file(&output, "Demo.cs");

    assert_contains_all(
        module,
        &[
            "FfiStatus boltffiStatus2 = NativeMethods.NativeNotify(status, boltffiStatus)",
            "FfiStatus boltffiStatus = NativeMethods.NativeNotifySingle(status)",
            "FfiStatus boltffiStatus2 = NativeMethods.NativeNotifyText(status, boltffiStatus",
            "CancellationToken boltffiCancellationToken2 = default",
            "CancellationToken boltffiCancellationToken = default",
            "boltffiFuture2 =>",
            "out FfiStatus boltffiStatus2",
            "return boltffiResult2;",
        ],
    );
}

#[test]
fn csharp_single_element_tuples_use_item_one() {
    let output = render(native_host(), SINGLE_ELEMENT_TUPLES);
    assert_contains_all(
        file(&output, "Demo.cs"),
        &["global::System.ValueTuple<uint>", "value.Item1.Item1"],
    );
}

#[test]
fn csharp_wire_runtime_exposes_buf_from_bytes_without_exported_calls() {
    [VEC_U8_FUNCTION, STANDALONE_WIRE_TYPES]
        .into_iter()
        .for_each(|source| {
            let output = render(company_host(), source);
            assert!(
                file(&output, "Demo.cs").contains("internal static extern FfiBuf BufFromBytes")
            );
        });
}

#[test]
fn csharp_target_qualifies_decode_calls_inside_methods_named_after_their_return_record() {
    [
        (SIBLING_SHADOW, "ParseClient.cs", Some("return ServerInfo.Decode(resultReader);")),
        (FREE_FUNCTION_SHADOW, "Demo.cs", None),
    ]
    .into_iter()
    .for_each(|(source, name, unqualified)| {
        let output = render(company_host(), source);
        assert!(
            output.diagnostics().is_empty(),
            "unexpected diagnostics: {:?}",
            output.diagnostics()
        );
        let generated = file(&output, name);

        assert!(
            generated
                .contains("return global::Company.Bindings.ServerInfo.Decode(resultReader);"),
            "expected the self-named ServerInfo() member to qualify its own Decode call:\n{generated}"
        );
        assert!(
            unqualified.is_none_or(|call| !generated.contains(call)),
            "an unqualified Decode call inside ServerInfo() would resolve to the method group, not \
             the type (CS0119):\n{generated}"
        );
    });
}

#[test]
fn csharp_target_renders_custom_type_defaults_through_representations() {
    let output = render(company_host(), &fixture("records/custom_type_default"));
    let config = file(&output, "DeviationConfig.cs");

    assert!(
        config.contains("public DeviationConfig()\n            : this(new LengthFfi(1500.0))"),
        "{config}"
    );
}

#[test]
fn csharp_wire_codecs_step_over_direct_record_padding() {
    let source = sources(&render(
        native_host(),
        &fixture("records/padded_direct_record"),
    ));
    for expected in [
        "reader.ReadU16(),",
        "reader.Skip(2).ReadI32(),",
        "reader.ReadU8()",
        "reader.Skip(3);",
        "writer.Pad(2);",
        "writer.Pad(3);",
        "internal WireReader Skip(int count)",
        "internal void Pad(int count)",
    ] {
        assert!(
            source.contains(expected),
            "missing `{expected}` in:\n{source}"
        );
    }
}

#[cfg(unix)]
#[test]
fn csharp_stream_handles_outlive_in_flight_native_calls() {
    let _dotnet_build_guard = DOTNET_BUILD_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if Command::new("dotnet").arg("--version").output().is_err() {
        return;
    }

    let output = target(CSharpHost::new().native_library("stream_probe_native"))
        .render(&bindings(include_str!(
            "fixtures/source/stream/protocol_functions.rs"
        )))
        .expect("streams render");
    let directory = std::env::temp_dir().join(format!(
        "csharp-stream-lifecycle-{}",
        UNIX_EPOCH.elapsed().expect("system clock").as_nanos()
    ));
    let src = directory.join("src");
    fs::create_dir_all(&src).expect("create stream probe src directory");
    output
        .files()
        .iter()
        .filter(|file| {
            file.path()
                .as_path()
                .extension()
                .is_some_and(|ext| ext == "cs")
        })
        .for_each(|file| {
            fs::write(src.join(file.path().as_path()), file.contents())
                .expect("write generated C# source");
        });
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/csharp/stream_lifecycle");
    fs::copy(fixture.join("Program.cs"), src.join("Program.cs")).expect("copy stream probe");
    let library = directory.join(if cfg!(target_os = "macos") {
        "libstream_probe_native.dylib"
    } else {
        "libstream_probe_native.so"
    });
    let native = Command::new("cc")
        .args(["-shared", "-fPIC", "-o"])
        .arg(&library)
        .arg(fixture.join("native.c"))
        .arg("-lpthread")
        .output()
        .expect("cc should execute");
    assert!(
        native.status.success(),
        "stream probe native library failed to build:\n{}",
        String::from_utf8_lossy(&native.stderr)
    );
    fs::write(
        directory.join("StreamProbe.csproj"),
        format!(
            r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <OutputType>Exe</OutputType>
    <TargetFramework>net10.0</TargetFramework>
    <Nullable>enable</Nullable>
    <AllowUnsafeBlocks>true</AllowUnsafeBlocks>
  </PropertyGroup>
  <ItemGroup>
    <None Include="{}" CopyToOutputDirectory="Always" />
  </ItemGroup>
</Project>
"#,
            library.display()
        ),
    )
    .expect("write stream probe csproj");

    let run = Command::new("dotnet")
        .arg("run")
        .arg("--project")
        .arg(directory.join("StreamProbe.csproj"))
        .env("APPDATA", directory.join("appdata"))
        .env("DOTNET_ROLL_FORWARD", "Major")
        .output()
        .expect("dotnet run should execute");
    assert!(
        run.status.success(),
        "C# stream lifecycle probe failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    fs::remove_dir_all(&directory).expect("remove stream probe directory");
}
