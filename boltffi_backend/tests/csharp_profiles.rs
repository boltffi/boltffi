//! C# output for the runtime profiles selected by `target_framework`.

use std::{fs, path::Path, process::Command, sync::Mutex, time::UNIX_EPOCH};

use boltffi_ast::PackageInfo;
use boltffi_backend::{
    GeneratedOutput, Target,
    bridge::c::CBridge,
    target::csharp::{CSharpHost, CSharpProfile, POLYFILLS_FILE},
};
use boltffi_binding::{Native, lower};

mod support;

use support::{bindings, fixture};

// NuGet first-run setup uses a process-global migration mutex.
static DOTNET_BUILD_LOCK: Mutex<()> = Mutex::new(());

fn target(host: CSharpHost) -> Target<CSharpHost, CBridge> {
    host.into_target().expect("C# target")
}

fn legacy_runtime_values() -> String {
    fixture("exports/legacy_runtime_values")
}

const NET_FRAMEWORK_MISSING_APIS: &[&str] = &[
    "PtrToStringUTF8",
    "DateTime.UnixEpoch",
    "bigEndian",
    "SingleToInt32Bits",
    "Int32BitsToSingle",
    "stackalloc",
    "[..",
    "..]",
    "[^",
];

const NET_FRAMEWORK_45_MISSING_APIS: &[&str] = &[
    "Array.Empty",
    "Marshal.SizeOf<",
    "Marshal.PtrToStructure<",
    "GetDelegateForFunctionPointer<",
    "RunContinuationsAsynchronously",
    "IAsyncEnumerable",
    "EnumeratorCancellation",
    "System.Memory",
    "MemoryExtensions",
    "MemoryMarshal",
    "BinaryPrimitives",
    "Unsafe.",
    "Span<",
    "ValueTask",
    "Task.CompletedTask",
    "Task.FromException",
    "Task.FromCanceled",
];

fn profile_host(framework: &str) -> CSharpHost {
    CSharpHost::new()
        .native_library("demo_native")
        .target_framework(framework)
        .expect("supported target framework")
}

fn all_sources(output: &GeneratedOutput) -> String {
    output
        .files()
        .iter()
        .map(|file| file.contents())
        .collect::<String>()
}

fn file<'output>(output: &'output GeneratedOutput, name: &str) -> Option<&'output str> {
    output
        .files()
        .iter()
        .find(|file| file.path().as_path() == Path::new(name))
        .map(|file| file.contents())
}

#[test]
fn csharp_net_framework_runtime_avoids_apis_missing_from_net_framework() {
    let output = target(profile_host("net48"))
        .render(&bindings(&legacy_runtime_values()))
        .expect("legacy runtime values render");
    let sources = all_sources(&output);
    for api in NET_FRAMEWORK_MISSING_APIS {
        assert!(!sources.contains(api), "net48 output uses {api}");
    }
    insta::assert_snapshot!(
        "csharp_net_framework_runtime",
        file(&output, "Demo.cs").expect("module file")
    );
    compile_csharp_for_net_framework_when_enabled(&output, "csharp-net48-runtime", "net48");
    compile_csharp_for_net_framework_when_enabled(&output, "csharp-net461-runtime", "net461");
}

const STATUS_FUNCTION: &str = "\n#[export]\npub fn report_progress(value: u64) {}\n";

const CARRIER_VALUES: &str = r#"
        #[repr(C)]
        #[data]
        pub struct Switches {
            pub mask: u32,
            pub first: bool,
            pub second: bool,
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
            pub fn open() -> Result<Self, String> { Ok(Self) }
        }

        #[export]
        pub trait Sink {
            fn limit(&self, value: Option<i64>) -> Option<u8>;
            fn accept(&self, value: i32) -> Result<i32, String>;
        }

        #[export]
        pub fn half(value: Option<i32>) -> Option<f64> { None }
        #[export]
        pub fn negate(value: Option<bool>) -> Option<bool> { value }
        #[export]
        pub fn check(value: i32) -> Result<(), String> { Ok(()) }
        #[export]
        pub fn divide(left: i32, right: i32) -> Result<i32, String> { Ok(left) }
        #[export]
        pub fn is_even(value: i32) -> Result<bool, String> { Ok(true) }
        #[export]
        pub fn phase(value: i32) -> Result<Phase, String> { Ok(Phase::Idle) }
        #[export]
        pub fn switches(mask: u32) -> Result<Switches, String> { loop {} }
        #[export]
        pub fn find(value: i32) -> Result<Option<i32>, String> { Ok(None) }
        #[export]
        pub fn name(value: i32) -> Result<String, String> { loop {} }
        #[export]
        pub fn flip_all(switches: &mut [Switches]) {}
        #[export]
        pub fn all_off(switches: Vec<Switches>) -> Vec<Switches> { switches }
        #[export]
        pub fn drive(sink: Box<dyn Sink>) -> i32 { 0 }
        #[export]
        pub async fn divide_later(left: i32, right: i32) -> Result<i32, String> { Ok(left) }
        "#;

const WIDE_VALUES: &str = r#"
        use boltffi::EventSubscription;
        use std::sync::Arc;

        #[repr(C)]
        #[data]
        pub struct Sample {
            pub time: i64,
            pub value: f64,
        }

        #[data(impl)]
        impl Sample {
            pub fn shift(&mut self, by: f64) {}
        }

        #[export]
        pub struct Meter;

        #[export]
        impl Meter {
            #[ffi_stream(item = f64, mode = "batch")]
            pub fn levels(&self) -> Arc<EventSubscription<f64>> { loop {} }
        }

        #[export]
        pub trait Summer {
            fn sum(&self, values: Vec<i64>) -> i64;
            fn count(&self, values: Vec<i32>) -> i32;
        }

        #[export]
        pub fn make_summer() -> Box<dyn Summer> { loop {} }
        #[export]
        pub fn total(values: Vec<f64>) -> f64 { 0.0 }
        #[export]
        pub fn increment(values: &mut [u64]) {}
        #[export]
        pub fn narrow(values: Vec<i32>) -> i32 { 0 }
        #[export]
        pub fn read_sample(sample: &Sample) -> f64 { sample.value }
        "#;

fn net_framework_fixtures() -> Vec<(&'static str, String)> {
    let with_status = |name: &str| format!("{}{STATUS_FUNCTION}", fixture(name));
    vec![
        ("carriers", CARRIER_VALUES.to_owned()),
        ("wide-values", WIDE_VALUES.to_owned()),
        ("async", fixture("exports/async_handles_and_callbacks")),
        ("async-class", fixture("exports/async_class_methods")),
        ("tuple", fixture("exports/tuple_functions")),
        ("map", fixture("exports/map_functions")),
        ("result", fixture("exports/result_values")),
        ("fallible", fixture("exports/fallible_returns")),
        ("closure", fixture("exports/closure_parameter")),
        ("defaults", fixture("exports/parameter_defaults")),
        (
            "direct-record",
            fixture("exports/direct_records_and_c_style_enums"),
        ),
        ("builtin-values", legacy_runtime_values()),
        (
            "callback-vector",
            fixture("callback/callback_direct_vector_parameter"),
        ),
        (
            "callback-record",
            fixture("callback/callback_record_return"),
        ),
        (
            "callback-encoded",
            fixture("callback/callback_encoded_return"),
        ),
        (
            "callback-handle",
            fixture("callback/callback_handle_return"),
        ),
        (
            "callback-status",
            fixture("callback/callback_status_result"),
        ),
        (
            "callback-async-string",
            with_status("callback/async_callback_string_return"),
        ),
        (
            "callback-async-unit",
            with_status("callback/async_callback_unit_result"),
        ),
        (
            "callback-async-shapes",
            with_status("callback/async_callback_return_shapes"),
        ),
        ("stream", fixture("stream/protocol_functions")),
    ]
}

#[test]
fn csharp_legacy_profiles_marshal_no_generic_structs() {
    for framework in ["net45", "net48", "netstandard2.1", "net6.0", "net8.0"] {
        let output = target(profile_host(framework))
            .render(&bindings(CARRIER_VALUES))
            .expect("carriers render");
        let sources = all_sources(&output);
        for generic in ["FfiOption<", "FfiFallible<"] {
            assert!(
                !sources.contains(generic),
                "{framework} output uses {generic}"
            );
        }
        for carrier in [
            "FfiOption_int",
            "FfiOption_long",
            "FfiOption_byte",
            "FfiOption_double",
            "FfiFallible_int",
            "FfiFallible_byte",
            "FfiFallible_Phase",
            "FfiFallible_Switches",
            "FfiFallible_FfiBuf",
        ] {
            assert_eq!(
                sources
                    .matches(&format!("internal struct {carrier}\n"))
                    .count(),
                1,
                "{framework} declares {carrier} once"
            );
        }
    }
    let modern = all_sources(
        &target(profile_host("net10.0"))
            .render(&bindings(CARRIER_VALUES))
            .expect("carriers render"),
    );
    assert!(modern.contains("internal struct FfiOption<T> where T : unmanaged"));
    assert!(modern.contains("internal struct FfiFallible<T> where T : unmanaged"));
    for concrete in ["struct FfiOption_", "struct FfiFallible_"] {
        assert!(
            !modern.contains(concrete),
            "modern output declares {concrete}"
        );
    }
}

#[test]
fn csharp_legacy_profiles_keep_records_with_bool_fields_blittable() {
    for framework in ["net45", "net48", "netstandard2.1", "net8.0"] {
        let output = target(profile_host(framework))
            .render(&bindings(CARRIER_VALUES))
            .expect("records render");
        let record = file(&output, "Switches.cs").expect("record file");
        assert!(!record.contains("MarshalAs"), "{framework}:\n{record}");
        for expected in [
            "[StructLayout(LayoutKind.Explicit, Size = 8)]",
            "        bool First,\n",
            "        [FieldOffset(4)]\n        private readonly byte boltffiFirst = First ? (byte)1 : (byte)0;",
            "        [FieldOffset(5)]\n        private readonly byte boltffiSecond",
            "get => boltffiFirst != 0;",
        ] {
            assert!(
                record.contains(expected),
                "{framework} lacks {expected}:\n{record}"
            );
        }
    }
    let modern = target(profile_host("net10.0"))
        .render(&bindings(CARRIER_VALUES))
        .expect("records render");
    let record = file(&modern, "Switches.cs").expect("record file");
    assert!(record.contains("[field: MarshalAs(UnmanagedType.I1)] bool First"));
    assert!(!record.contains("boltffiFirst"));
}

#[test]
fn csharp_lends_wide_values_to_rust_through_aligned_memory() {
    for framework in ["net48", "net10.0"] {
        let output = target(profile_host(framework))
            .render(&bindings(WIDE_VALUES))
            .expect("wide values render");
        let sources = all_sources(&output);
        for expected in [
            "internal readonly unsafe struct FfiAlignedElements",
            "(nint)buffer0.Length * sizeof(double), false)",
            "(nint)buffer0.Length * sizeof(ulong), true)",
            "sizeof(global::Demo.Sample), false)",
            "sizeof(Sample), true)",
            "checked((nint)maxCount * sizeof(double)), true)",
            "FfiAlignedElements boltffivaluesAligned",
            "boltffivaluesAligned.Dispose();",
            "fixed (int* pointer0 = buffer0)\n            {",
        ] {
            assert!(sources.contains(expected), "{framework} lacks {expected}");
        }
        assert_eq!(
            sources.matches("boltffivaluesAligned.Dispose();").count(),
            1
        );
    }
    let narrow = all_sources(
        &target(profile_host("net48"))
            .render(&bindings(
                "#[export] pub fn narrow(values: Vec<i32>) -> i32 { 0 }",
            ))
            .expect("narrow values render"),
    );
    assert!(!narrow.contains("FfiAlignedElements"));
}

#[test]
fn csharp_skipped_declarations_leave_no_carriers_behind() {
    let source = r#"
        use boltffi::EventSubscription;
        use std::sync::Arc;

        #[export]
        pub struct Engine;

        #[export]
        impl Engine {
            pub fn open() -> Result<Self, String> { Ok(Self) }

            #[ffi_stream(item = i32, mode = "batch")]
            pub fn counts(&self) -> Arc<EventSubscription<i32>> { loop {} }
        }
        "#;
    let output = target(profile_host("net45"))
        .render_partial(&bindings(source))
        .expect("class renders without its stream");
    let sources = all_sources(&output);
    for (index, _) in sources.match_indices("internal struct FfiFallible_") {
        let name = sources[index + "internal struct ".len()..]
            .split_whitespace()
            .next()
            .expect("carrier name");
        assert!(sources.matches(name).count() > 1, "{name} is never used");
    }
}

#[test]
fn csharp_outcome_carriers_bring_the_buffer_they_embed() {
    let source = fixture("callback/callback_status_result");
    for framework in ["net45", "net48", "net10.0"] {
        let output = target(profile_host(framework))
            .render(&bindings(&source))
            .expect("fallible callback renders");
        assert!(
            all_sources(&output).contains("internal struct FfiBuf"),
            "{framework}"
        );
    }
}

#[test]
fn csharp_net_framework_compiles_generated_bindings() {
    for (name, source) in net_framework_fixtures() {
        let output = target(profile_host("net461"))
            .render(&bindings(&source))
            .unwrap_or_else(|error| panic!("{name} renders: {error}"));
        let sources = all_sources(&output);
        for api in NET_FRAMEWORK_MISSING_APIS {
            assert!(!sources.contains(api), "{name} output uses {api}");
        }
        compile_csharp_for_net_framework_when_enabled(
            &output,
            &format!("csharp-net461-{name}"),
            "net461",
        );
    }
}

#[test]
fn csharp_net_framework_output_also_compiles_for_modern_dotnet() {
    for (name, source) in net_framework_fixtures() {
        let output = target(profile_host("net461"))
            .render(&bindings(&source))
            .unwrap_or_else(|error| panic!("{name} renders: {error}"));
        compile_csharp_for_net_framework_when_enabled(
            &output,
            &format!("csharp-multi-target-{name}"),
            "net461;net8.0",
        );
    }
}

#[test]
fn csharp_net_standard_21_compiles_generated_bindings() {
    for (name, source) in net_framework_fixtures() {
        let output = target(profile_host("netstandard2.1"))
            .render(&bindings(&source))
            .unwrap_or_else(|error| panic!("{name} renders: {error}"));
        assert!(!all_sources(&output).contains("CompilerServices.Unsafe"));
        compile_csharp_for_net_framework_when_enabled(
            &output,
            &format!("csharp-netstandard21-{name}"),
            "netstandard2.1",
        );
    }
}

#[test]
fn csharp_net_framework_45_compiles_generated_bindings() {
    for (name, source) in net_framework_fixtures() {
        let output = target(profile_host("net45"))
            .render_partial(&bindings(&source))
            .unwrap_or_else(|error| panic!("{name} renders: {error}"));
        let sources = all_sources(&output);
        for api in NET_FRAMEWORK_MISSING_APIS
            .iter()
            .chain(NET_FRAMEWORK_45_MISSING_APIS)
        {
            assert!(!sources.contains(api), "{name} output uses {api}");
        }
        compile_csharp_for_net_framework_when_enabled(
            &output,
            &format!("csharp-net45-{name}"),
            "net45",
        );
    }
}

#[test]
fn csharp_net_framework_45_runtime_avoids_apis_missing_from_net_framework_45() {
    let output = target(profile_host("net45"))
        .render(&bindings(&legacy_runtime_values()))
        .expect("legacy runtime values render");
    let sources = all_sources(&output);
    for api in NET_FRAMEWORK_MISSING_APIS
        .iter()
        .chain(NET_FRAMEWORK_45_MISSING_APIS)
    {
        assert!(!sources.contains(api), "net45 output uses {api}");
    }
    insta::assert_snapshot!(
        "csharp_net_framework_45_runtime",
        file(&output, "Demo.cs").expect("module file")
    );
}

#[test]
fn csharp_net_framework_45_completes_async_callbacks_off_the_native_thread() {
    let source = fixture("callback/async_callback_string_return");
    let bindings = bindings(&format!("{source}{STATUS_FUNCTION}"));
    let output = target(profile_host("net45"))
        .render(&bindings)
        .expect("async callback renders");
    let sources = all_sources(&output);
    assert!(sources.contains("new BoltFFICompletionSource<string>()"));
    assert!(sources.contains("internal sealed class BoltFFICompletionSource<T>"));
    assert!(sources.contains("ThreadPool.QueueUserWorkItem"));
    assert!(sources.contains("source.TrySetCanceled()"));
    insta::assert_snapshot!(
        "csharp_net_framework_45_async_callback",
        ["Demo.cs", "Listener.cs"]
            .map(|name| format!(
                "===== {name} =====\n{}",
                file(&output, name).expect("generated file")
            ))
            .join("\n")
    );

    let modern = target(CSharpHost::new().native_library("demo_native"))
        .render(&bindings)
        .expect("async callback renders for modern profiles");
    let modern_sources = all_sources(&modern);
    assert!(modern_sources.contains("TaskCreationOptions.RunContinuationsAsynchronously"));
    assert!(!modern_sources.contains("BoltFFICompletionSource"));
}

#[test]
fn csharp_net_framework_45_reports_streams_as_skipped() {
    let bindings = bindings(&fixture("stream/protocol_functions"));
    let output = target(profile_host("net45"))
        .render_partial(&bindings)
        .expect("streams are skipped in partial mode");
    let sources = all_sources(&output);
    assert!(!sources.contains("IAsyncEnumerable"));
    assert!(!sources.contains("StreamRuntime"));
    assert!(file(&output, "Engine.cs").is_some());
    let unsupported = output.coverage().unsupported();
    assert_eq!(unsupported.len(), 3);
    for entry in unsupported {
        assert!(entry.reason().contains("IAsyncEnumerable"), "{entry:?}");
    }

    let error = target(profile_host("net45")).render(&bindings).unwrap_err();
    assert!(
        matches!(
            error,
            boltffi_backend::BackendError::BindingCapability { .. }
        ),
        "{error}"
    );

    let supported = target(profile_host("net461"))
        .render(&bindings)
        .expect("streams render for the net461 profile");
    assert!(supported.coverage().is_complete());
    assert!(all_sources(&supported).contains("IAsyncEnumerable"));
}

#[test]
fn csharp_native_entry_points_use_the_cdecl_calling_convention() {
    let fixtures = [
        fixture("exports/async_handles_and_callbacks"),
        fixture("exports/async_class_methods"),
        fixture("exports/class_handles_and_methods"),
        fixture("exports/closure_parameter"),
        fixture("exports/result_values"),
        fixture("callback/async_callback_return_shapes"),
        fixture("callback/callback_direct_vector_parameter"),
        fixture("callback/callback_record_return"),
        fixture("stream/protocol_functions"),
        legacy_runtime_values(),
    ];
    let mut imports = 0;
    let mut delegates = 0;
    for host in [CSharpHost::new(), profile_host("net48")] {
        for source in &fixtures {
            let output = target(host.clone().native_library("demo_native"))
                .render(&bindings(source))
                .expect("fixture renders");
            for file in output.files() {
                let lines = file.contents().lines().collect::<Vec<_>>();
                for (index, line) in lines.iter().enumerate() {
                    if line.contains("DllImport(") {
                        imports += 1;
                        assert!(
                            line.contains("CallingConvention = global::System.Runtime.InteropServices.CallingConvention.Cdecl"),
                            "{line}"
                        );
                    }
                    if line.trim_start().starts_with("internal delegate ") {
                        delegates += 1;
                        let attribute = lines[..index]
                            .iter()
                            .rev()
                            .find(|line| !line.trim_start().starts_with("[return:"))
                            .expect("delegate attribute");
                        assert!(
                            attribute.contains("UnmanagedFunctionPointer(")
                                && attribute.contains("CallingConvention.Cdecl"),
                            "{line}"
                        );
                    }
                }
            }
        }
    }
    assert!(imports > 0 && delegates > 0);
}

#[test]
fn csharp_direct_records_have_one_layout_on_every_runtime_identifier() {
    let bindings = bindings(
        r#"
        #[data]
        pub struct Narrow {
            pub tag: u16,
            pub value: i32,
            pub flag: u8,
        }

        #[data]
        pub struct Wide {
            pub first: u64,
            pub second: f64,
        }

        #[data]
        pub struct Misaligned {
            pub tag: u8,
            pub wide: u64,
        }

        #[data]
        pub struct PointerSized {
            pub count: usize,
        }

        #[export]
        pub fn echo_narrow(value: Narrow) -> Narrow { value }

        #[export]
        pub fn echo_wide(value: Wide) -> Wide { value }

        #[export]
        pub fn echo_misaligned(value: Misaligned) -> Misaligned { value }

        #[export]
        pub fn echo_pointer_sized(value: PointerSized) -> PointerSized { value }
        "#,
    );
    let output = target(CSharpHost::new().native_library("demo_native"))
        .render(&bindings)
        .expect("records render");
    let direct = |name: &str| {
        file(&output, name)
            .expect("record file")
            .contains("[StructLayout(LayoutKind.Sequential)]")
    };
    assert!(direct("Narrow.cs"));
    assert!(direct("Wide.cs"));
    assert!(!direct("Misaligned.cs"));
    assert!(!direct("PointerSized.cs"));
}

#[test]
fn csharp_modern_profile_keeps_modern_runtime_apis() {
    let modern = target(CSharpHost::new().native_library("demo_native"))
        .render(&bindings(&legacy_runtime_values()))
        .expect("modern runtime values render");
    let explicit = target(
        CSharpHost::new()
            .native_library("demo_native")
            .profile(CSharpProfile::Modern),
    )
    .render(&bindings(&legacy_runtime_values()))
    .expect("explicit modern profile renders");
    let sources = all_sources(&modern);
    assert_eq!(sources, all_sources(&explicit));
    for api in [
        "Marshal.PtrToStringUTF8",
        "BitConverter.Int32BitsToSingle",
        "BitConverter.SingleToInt32Bits",
        "DateTime.UnixEpoch",
        "TryWriteBytes(bytes, bigEndian: true",
    ] {
        assert!(sources.contains(api), "modern output lost {api}");
    }
    assert!(file(&modern, POLYFILLS_FILE).is_none());
    compile_csharp_with_dotnet_when_available(&modern, "csharp-modern-runtime");
}

#[test]
fn csharp_intermediate_modern_frameworks_match_their_api_surface() {
    let bindings = bindings(&legacy_runtime_values());

    let netstandard21 = target(profile_host("netstandard2.1"))
        .render(&bindings)
        .expect("netstandard2.1 renders");
    let ns21_sources = all_sources(&netstandard21);
    assert!(ns21_sources.contains("Marshal.PtrToStringUTF8"));
    assert!(ns21_sources.contains("BitConverter.SingleToInt32Bits"));
    assert!(ns21_sources.contains("DateTime.UnixEpoch"));
    assert!(!ns21_sources.contains("bigEndian: true"));
    let ns21_polyfills = file(&netstandard21, POLYFILLS_FILE).expect("netstandard2.1 polyfills");
    assert!(ns21_polyfills.contains("internal static class IsExternalInit { }"));
    assert!(ns21_polyfills.contains("internal sealed class OverloadResolutionPriorityAttribute"));

    let net6 = target(profile_host("net6.0"))
        .render(&bindings)
        .expect("net6.0 renders");
    assert!(!all_sources(&net6).contains("bigEndian: true"));
    let net6_polyfills = file(&net6, POLYFILLS_FILE).expect("net6.0 polyfills");
    assert!(!net6_polyfills.contains("IsExternalInit"));
    assert!(net6_polyfills.contains("internal sealed class OverloadResolutionPriorityAttribute"));

    let net8 = target(profile_host("net8.0"))
        .render(&bindings)
        .expect("net8.0 renders");
    assert!(all_sources(&net8).contains("TryWriteBytes(bytes, bigEndian: true"));
    let net8_polyfills = file(&net8, POLYFILLS_FILE).expect("net8.0 polyfills");
    assert!(!net8_polyfills.contains("IsExternalInit"));
    assert!(net8_polyfills.contains("internal sealed class OverloadResolutionPriorityAttribute"));
}

#[test]
fn csharp_polyfills_file_does_not_collide_with_crate_or_type_named_polyfills() {
    let source = boltffi_test_source::scan_file(
        syn::parse_str(
            r#"
            #[data]
            pub struct Item {
                pub value: i32,
            }

            #[export]
            pub fn echo(item: Item) -> Item { item }
            "#,
        )
        .expect("valid source"),
        PackageInfo::new("polyfills", None),
    )
    .expect("source should scan");
    let bindings =
        lower::<Native>(&boltffi_testing::compiled(source)).expect("source should lower");
    let output = target(
        CSharpHost::new()
            .native_library("polyfills_native")
            .target_framework("net48")
            .expect("net48 profile"),
    )
    .render(&bindings)
    .expect("polyfills crate renders");

    let module = file(&output, "Polyfills.cs").expect("module file preserved");
    assert!(module.contains("public static class Polyfills"));
    let polyfills = file(&output, POLYFILLS_FILE).expect("support polyfills emitted");
    assert!(polyfills.contains("namespace System.Runtime.CompilerServices"));
    assert_eq!(
        output
            .files()
            .iter()
            .filter(|file| file.path().as_path() == Path::new("Polyfills.cs"))
            .count(),
        1
    );
}

#[test]
fn csharp_polyfills_are_emitted_when_the_framework_needs_them() {
    let bindings = bindings(&legacy_runtime_values());
    for framework in ["net9.0", "net10.0"] {
        let output = target(profile_host(framework))
            .render(&bindings)
            .expect("modern profile renders");
        assert!(file(&output, POLYFILLS_FILE).is_none(), "{framework}");
    }
    for framework in ["net5.0", "net8.0"] {
        let output = target(profile_host(framework))
            .render(&bindings)
            .expect("intermediate modern profile renders");
        let polyfills = file(&output, POLYFILLS_FILE).expect("overload resolution polyfill");
        assert!(polyfills.contains("namespace System.Runtime.CompilerServices"));
        assert!(!polyfills.contains("IsExternalInit"), "{framework}");
        assert!(
            polyfills.contains("OverloadResolutionPriorityAttribute"),
            "{framework}"
        );
    }
    for framework in [
        "net45",
        "net452",
        "net461",
        "net48",
        "netstandard2.0",
        "netstandard2.1",
        "netcoreapp3.1",
    ] {
        let output = target(profile_host(framework))
            .render(&bindings)
            .expect("legacy or pre-net5 profile renders");
        let polyfills = file(&output, POLYFILLS_FILE).expect("polyfills");
        assert!(polyfills.contains("namespace System.Runtime.CompilerServices"));
        assert!(polyfills.contains("internal static class IsExternalInit { }"));
        assert!(polyfills.contains("OverloadResolutionPriorityAttribute"));
    }
}

#[test]
fn csharp_rejects_unsupported_target_frameworks() {
    for framework in [
        "net40",
        "net453",
        "net8.1",
        "net10.1",
        "netcoreapp2.1",
        "monoandroid13.0",
    ] {
        let error = CSharpHost::new().target_framework(framework).unwrap_err();
        assert!(
            matches!(error, boltffi_backend::BackendError::CSharpTargetFramework { framework: ref name, .. } if name == framework)
        );
        assert!(
            error
                .to_string()
                .contains("targets.csharp.target_framework")
        );
    }
}

#[test]
fn csharp_reserves_conditional_runtime_helpers_only_when_emitted() {
    let bindings = bindings(
        r#"
        #[export]
        pub async fn fetch(value: i32) -> i32 { value }
        "#,
    );
    let modern = target(
        CSharpHost::new()
            .module_class("BoltFFICompletionSource")
            .expect("valid module class")
            .native_library("demo_native"),
    )
    .render(&bindings);
    assert!(modern.is_ok());

    let legacy = target(
        CSharpHost::new()
            .module_class("BoltFFICompletionSource")
            .expect("valid module class")
            .target_framework("net45")
            .expect("net45 profile")
            .native_library("demo_native"),
    )
    .render(&bindings);
    assert!(matches!(
        legacy,
        Err(boltffi_backend::BackendError::CSharpModuleClassCollision { .. })
    ));
}

fn compile_csharp_with_dotnet_when_available(output: &GeneratedOutput, prefix: &str) {
    compile_csharp_with_dotnet(output, prefix, "net10.0", &[]);
}

// Restoring the .NET Framework reference assemblies and compatibility packages needs NuGet access.
fn compile_csharp_for_net_framework_when_enabled(
    output: &GeneratedOutput,
    prefix: &str,
    framework: &str,
) {
    if std::env::var_os("BOLTFFI_TEST_NET_FRAMEWORK").is_none() {
        return;
    }
    let packages: &[(&str, &str)] = match framework {
        "net45" => &[("System.ValueTuple", "4.5.0")],
        "netstandard2.1" => &[],
        _ => &[
            ("Microsoft.Bcl.AsyncInterfaces", "6.0.0"),
            ("System.Memory", "4.5.5"),
            ("System.Threading.Tasks.Extensions", "4.5.4"),
            ("System.ValueTuple", "4.5.0"),
        ],
    };
    compile_csharp_with_dotnet(output, prefix, framework, packages);
}

fn compile_csharp_with_dotnet(
    output: &GeneratedOutput,
    prefix: &str,
    framework: &str,
    packages: &[(&str, &str)],
) {
    let _dotnet_build_guard = DOTNET_BUILD_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    if Command::new("dotnet").arg("--version").output().is_err() {
        return;
    }

    let directory = std::env::temp_dir().join(format!(
        "{prefix}-{}",
        UNIX_EPOCH.elapsed().expect("system clock").as_nanos()
    ));
    let src = directory.join("src");
    fs::create_dir_all(&src).expect("create dotnet smoke src directory");
    for file in output.files().iter().filter(|file| {
        file.path()
            .as_path()
            .extension()
            .is_some_and(|ext| ext == "cs")
    }) {
        let path = src.join(file.path().as_path());
        fs::create_dir_all(path.parent().expect("generated C# parent"))
            .expect("create generated C# parent directory");
        fs::write(&path, file.contents()).expect("write generated C# source");
    }
    let references = packages
        .iter()
        .map(|(name, version)| {
            format!("    <PackageReference Include=\"{name}\" Version=\"{version}\" />\n")
        })
        .collect::<String>();
    let (framework_property, references_condition) = match framework.contains(';') {
        true => (
            "TargetFrameworks",
            r#" Condition="'$(TargetFrameworkIdentifier)' == '.NETFramework'""#,
        ),
        false => ("TargetFramework", ""),
    };
    fs::write(
        directory.join("Smoke.csproj"),
        format!(
            r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <{framework_property}>{framework}</{framework_property}>
    <Nullable>enable</Nullable>
    <AllowUnsafeBlocks>true</AllowUnsafeBlocks>
    <LangVersion>latest</LangVersion>
  </PropertyGroup>
  <ItemGroup{references_condition}>
{references}  </ItemGroup>
</Project>
"#
        ),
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
        "generated C# failed to build:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    fs::remove_dir_all(&directory).expect("remove dotnet smoke directory");
}
