#[cfg(target_os = "macos")]
use std::{env, fs, process::Command, time::UNIX_EPOCH};

use boltffi_backend::{
    Error,
    core::{GeneratedFile, GeneratedOutput},
    target::swift::{SwiftCustomMapping, SwiftHost},
};

mod support;

use support::{Case, Target, Trimmed};

const RUNTIME_MARKERS: [&str; 3] = [
    "private final class BoltFFIFutureState",
    "private func boltffiReadDirectStreamBatch",
    "@usableFromInline struct WireReader",
];

const RUNTIME_FIXTURES: &[&str] = &[
    "stream/protocol_functions",
    "callback/async_callback_string_return",
    "exports/async_class_methods",
];

struct Rendered {
    path: String,
    source: Trimmed,
    coverage: String,
}

impl Rendered {
    fn view(&self) -> String {
        format!(
            "===== {} =====\n{}{}",
            self.path, self.source.view, self.coverage
        )
    }

    fn runtime(&self) -> String {
        format!("===== {} =====\n{}", self.path, self.source.runtime())
    }
}

fn host() -> SwiftHost {
    SwiftHost::new("DemoFFI").expect("Swift host")
}

#[cfg(target_os = "macos")]
fn rendered_output(source: &str, host: SwiftHost) -> GeneratedOutput {
    let bindings = support::bindings(source);
    let target = host.into_target().expect("Swift target");
    target.render(&bindings).expect("Swift target renders")
}

fn rendered_with_host(fixtures: &[&str], host: SwiftHost) -> Rendered {
    let bindings = support::bindings(&support::fixtures(fixtures));
    let output = host
        .into_target()
        .expect("Swift target")
        .render_partial(&bindings)
        .expect("Swift target renders partially");
    let coverage = output
        .coverage()
        .unsupported()
        .iter()
        .map(|unsupported| {
            format!(
                "{} {}: {}",
                unsupported.declaration().kind(),
                unsupported.declaration().name(),
                unsupported.reason()
            )
        })
        .collect::<Vec<_>>();
    let file = swift_file(&output);
    Rendered {
        path: file.path().as_path().display().to_string(),
        source: Trimmed::new(file.contents()).cut(
            |contents| {
                RUNTIME_MARKERS
                    .into_iter()
                    .filter_map(|marker| contents.find(marker))
                    .min()
                    .map(|start| start..contents.len())
            },
            None,
        ),
        coverage: match coverage.is_empty() {
            true => String::new(),
            false => format!("\n===== coverage =====\n{}", coverage.join("\n")),
        },
    }
}

fn rendered(fixtures: &[&str]) -> Rendered {
    rendered_with_host(fixtures, host())
}

fn rendered_case(case: &Case) -> String {
    rendered(case.fixtures).view()
}

fn swift_file(output: &GeneratedOutput) -> &GeneratedFile {
    output
        .files()
        .iter()
        .find(|file| {
            file.path()
                .as_path()
                .extension()
                .is_some_and(|extension| extension == "swift")
        })
        .expect("Swift target should render a Swift source file")
}

#[test]
fn swift_target_renders_shared_cases_as_changes_to_the_baseline() {
    support::snapshots(Target::Swift, rendered_case)
        .for_each(|(name, snapshot)| insta::assert_snapshot!(name, snapshot));
}

#[test]
fn swift_target_emits_the_shared_runtime_once() {
    let runtime = rendered(RUNTIME_FIXTURES);

    assert_eq!(
        runtime
            .runtime()
            .matches("@usableFromInline struct WireReader")
            .count(),
        1
    );
    assert!(
        runtime
            .runtime()
            .contains("func boltffiEncodeUnexpectedCallbackError(_ error: Error) -> FfiBuf_u8")
    );
    assert!(runtime.runtime().contains(
        "boltffi_callback_error(message.bindMemory(to: UInt8.self).baseAddress!, UInt(message.count - 1))"
    ));
    insta::assert_snapshot!("runtime", runtime.runtime());
}

#[test]
fn swift_target_renders_custom_type_mappings() {
    let mapped = rendered_with_host(
        &["exports/custom_string_type_functions"],
        host().custom_mapping("Email", SwiftCustomMapping::url_string("URL")),
    );

    insta::assert_snapshot!(
        "custom_type_mappings",
        support::diff(
            &rendered_case(support::case("custom_string_type_functions")),
            &mapped.view()
        )
    );
}

#[test]
fn swift_target_renders_expected_fragments() {
    [
        (
            &["callback/callback_status_result"][..],
            &["(error as? FfiError)?.message ?? String(describing: error)"][..],
            &["boltffiEncodeUnexpectedCallbackError(error)"][..],
        ),
        (
            &["callback/callback_typed_error_result"],
            &[
                "catch let error as LoadError",
                "boltffiEncodeUnexpectedCallbackError(error)",
            ],
            &["(error as? LoadError)!"],
        ),
        (
            &["callback/async_callback_return_shapes"],
            &[
                "catch let error as LoadError",
                "boltffiEncodeUnexpectedCallbackError(error)",
            ],
            &["(error as? LoadError)!"],
        ),
        (
            &["callback/async_callback_unit_result"],
            &[
                "completion?(completionContext, FfiStatus(code: 0), FfiFallible_void.succeeded)",
                "guard handle != 0 else { completion?(completionContext, FfiStatus(code: 0), FfiFallible_void.failed(boltffi_callback_error(nil, 0))); return }",
            ],
            &[],
        ),
        (
            &["callback/foreign_callback_parameter"],
            &[
                "private let boltffiListenerVtable: ___ListenerVTable",
                "vtable.initialize(to: boltffiListenerVtable)",
                "boltffi_register_callback_4demo8Listener(vtable)",
            ],
            &["private var boltffiListenerVtable"],
        ),
        (
            &["exports/fallible_unit_vectors"],
            &[
                "_ = try ids.withUnsafeBufferPointer",
                "_ = try weights.withUnsafeBufferPointer",
                "_ = try boltffiPointsStorage.withUnsafeBufferPointer",
                "_ = try ids.withUnsafeMutableBufferPointer",
            ],
            &[],
        ),
        (
            &["exports/borrowed_direct_record"],
            &[
                "public func pointSum(point: Point) -> Double",
                "var boltffiPointStorage = point.cValue",
                "boltffi_function_4demo9point_sum(&boltffiPointStorage)",
            ],
            &[],
        ),
        (
            &["associated/mutable_record_receiver"],
            &[
                "public mutating func moveBy(dx: Double)",
                "var boltffiPointOut: ___Point = self.cValue",
                "boltffi_method_data_4demo5Point7move_by(&boltffiPointOut, dx)",
                "self = Point(fromC: boltffiPointOut)",
            ],
            &[],
        ),
        (
            &["constant/associated"],
            &[
                "public static var black: Color",
                "public static let channelCount: UInt8 = 4",
                "public static let `default`: Mode = Mode.fast",
                "public static var fallback: Mode",
                "public static let variantCount: UInt8 = 2",
                "public static let initial: State = State.idle",
                "public static let maxColors: UInt8 = 16",
            ],
            &["\npublic var black: Color", "unexportedAssociated"],
        ),
        (
            &["constant/enum_alias_collision"],
            &["case `default` = 1"],
            &["static let `default`"],
        ),
        (
            &["exports/parameter_defaults"],
            &[
                "value: Float = Float(bitPattern: 0x80000000)",
                "value: Double = Double(bitPattern: 0x8000000000000000)",
                "single: Float = Float(bitPattern: 0x80000000)",
                "double: Double = Double(bitPattern: 0x8000000000000000)",
            ],
            &[],
        ),
        (
            &["records/padded_direct_record"],
            &[
                "let boltffiField0 = reader.readU16()\n        reader.skip(2)\n        let boltffiField1 = reader.readI32()",
                "let boltffiField2 = reader.readU8()\n        reader.skip(3)\n        return Padded(tag: boltffiField0, value: boltffiField1, flag: boltffiField2)",
                "writer.writeU16(self.tag)\n        writer.pad(2)\n        writer.writeI32(self.value)",
                "writer.writeU8(self.flag)\n        writer.pad(3)",
            ],
            &[],
        ),
        (
            &["records/padded_direct_record_reader_field"],
            &[
                "let boltffiField0 = reader.readU8()\n        reader.skip(3)\n        let boltffiField1 = reader.readU32()\n        return Shadowing(reader: boltffiField0, value: boltffiField1)",
            ],
            &["let reader ="],
        ),
    ]
    .into_iter()
    .for_each(|(fixtures, present, absent)| {
        let rendered = rendered(fixtures).view().replace("\r\n", "\n");
        present
            .iter()
            .for_each(|expected| assert!(rendered.contains(expected), "missing `{expected}` in:\n{rendered}"));
        absent
            .iter()
            .for_each(|unexpected| assert!(!rendered.contains(unexpected), "unexpected `{unexpected}` in:\n{rendered}"));
    });
}

#[test]
fn swift_defaults_use_mapped_custom_types() {
    let host = host()
        .custom_mapping("Email", SwiftCustomMapping::url_string("URL"))
        .custom_mapping("Identifier", SwiftCustomMapping::uuid_string("UUID"));
    let rendered = rendered_with_host(&["exports/parameter_defaults"], host).view();

    assert!(rendered.contains("email: URL = URL(string: \"mailto:ada@example.com\")!"));
    assert!(rendered.contains("email: URL? = URL(string: \"mailto:ada@example.com\")!"));
    assert!(rendered.contains("optionalEmail: URL? = nil"));
    assert!(rendered.contains(
        "identifier: UUID = UUID(uuidString: \"01234567-89ab-cdef-0123-456789abcdef\")!"
    ));
}

#[test]
fn swift_target_rejects_defaults_on_inout_parameters() {
    let bindings = support::bindings(
        r#"
        #[export]
        pub fn rename(#[boltffi::default("hello")] name: &mut String) {
            name.push_str("!");
        }
        "#,
    );
    let error = host()
        .into_target()
        .expect("Swift target")
        .render(&bindings)
        .expect_err("Swift cannot default an inout parameter");

    assert!(matches!(
        error,
        Error::UnsupportedTarget {
            target: "swift",
            shape: "default value for an inout parameter"
        }
    ));
}

#[cfg(target_os = "macos")]
#[test]
fn swift_parameter_defaults_compile_at_call_sites() {
    let directory = env::temp_dir().join(format!(
        "boltffi-swift-defaults-{}-{}",
        std::process::id(),
        UNIX_EPOCH.elapsed().expect("system clock").as_nanos()
    ));
    fs::create_dir_all(&directory).expect("create Swift compilation directory");
    [
        SwiftHost::new("DemoFFI").expect("Swift host"),
        SwiftHost::new("DemoFFI")
            .expect("Swift host")
            .custom_mapping("Email", SwiftCustomMapping::url_string("URL"))
            .custom_mapping("Identifier", SwiftCustomMapping::uuid_string("UUID")),
    ]
    .into_iter()
    .for_each(|host| {
        let output = rendered_output(&support::fixture("exports/parameter_defaults"), host);
        output.files().iter().for_each(|file| {
            let path = directory.join(file.path().as_path());
            fs::create_dir_all(path.parent().expect("generated file directory"))
                .expect("create generated file directory");
            fs::write(path, file.contents()).expect("write generated file");
        });
        fs::write(
            directory.join("module.modulemap"),
            "module DemoFFI { header \"boltffi.h\" export * }\n",
        )
        .expect("write C module map");
        let compilation = Command::new("swiftc")
            .args(["-typecheck", "-I"])
            .arg(&directory)
            .arg(directory.join(swift_file(&output).path().as_path()))
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/swift/default_arguments.swift"
            ))
            .output()
            .expect("run Swift compiler");
        assert!(
            compilation.status.success(),
            "generated Swift failed to compile:\n{}\n{}",
            String::from_utf8_lossy(&compilation.stdout),
            String::from_utf8_lossy(&compilation.stderr)
        );
    });
    fs::remove_dir_all(directory).expect("remove Swift compilation directory");
}

#[cfg(target_os = "macos")]
#[test]
fn swift_stream_handles_outlive_in_flight_native_calls() {
    let directory = env::temp_dir().join(format!(
        "boltffi-swift-stream-lifecycle-{}-{}",
        std::process::id(),
        UNIX_EPOCH.elapsed().expect("system clock").as_nanos()
    ));
    fs::create_dir_all(&directory).expect("create Swift stream directory");
    let output = rendered_output(&support::fixtures(&["stream/protocol_functions"]), host());
    output.files().iter().for_each(|file| {
        let path = directory.join(file.path().as_path());
        fs::create_dir_all(path.parent().expect("generated file directory"))
            .expect("create generated file directory");
        fs::write(path, file.contents()).expect("write generated file");
    });
    fs::write(
        directory.join("module.modulemap"),
        "module DemoFFI { header \"boltffi.h\" export * }\n",
    )
    .expect("write C module map");
    let executable = directory.join("stream-lifecycle");
    let compilation = Command::new("swiftc")
        .arg("-I")
        .arg(&directory)
        .arg(directory.join(swift_file(&output).path().as_path()))
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/swift/stream_lifecycle/main.swift"
        ))
        .arg("-o")
        .arg(&executable)
        .output()
        .expect("run Swift compiler");
    assert!(
        compilation.status.success(),
        "generated Swift failed to compile in {}:\n{}\n{}",
        directory.display(),
        String::from_utf8_lossy(&compilation.stdout),
        String::from_utf8_lossy(&compilation.stderr)
    );
    let execution = Command::new(&executable)
        .output()
        .expect("run Swift stream probe");
    assert!(
        execution.status.success(),
        "Swift stream lifecycle probe failed:\n{}\n{}",
        String::from_utf8_lossy(&execution.stdout),
        String::from_utf8_lossy(&execution.stderr)
    );
    fs::remove_dir_all(directory).expect("remove Swift stream directory");
}

#[cfg(target_os = "macos")]
#[test]
fn swift_callback_traits_compile_in_swift_6_language_mode() {
    let directory = env::temp_dir().join(format!(
        "boltffi-swift-callbacks-{}-{}",
        std::process::id(),
        UNIX_EPOCH.elapsed().expect("system clock").as_nanos()
    ));
    fs::create_dir_all(&directory).expect("create Swift compilation directory");
    let output = rendered_output(
        &support::fixture("callback/foreign_callback_parameter"),
        host(),
    );
    output.files().iter().for_each(|file| {
        let path = directory.join(file.path().as_path());
        fs::create_dir_all(path.parent().expect("generated file directory"))
            .expect("create generated file directory");
        fs::write(path, file.contents()).expect("write generated file");
    });
    fs::write(
        directory.join("module.modulemap"),
        "module DemoFFI { header \"boltffi.h\" export * }\n",
    )
    .expect("write C module map");
    let compilation = Command::new("swiftc")
        .args(["-typecheck", "-swift-version", "6", "-I"])
        .arg(&directory)
        .arg(directory.join(swift_file(&output).path().as_path()))
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/swift/callback_traits.swift"
        ))
        .output()
        .expect("run Swift compiler");
    assert!(
        compilation.status.success(),
        "generated Swift failed to compile in Swift 6 language mode:\n{}\n{}",
        String::from_utf8_lossy(&compilation.stdout),
        String::from_utf8_lossy(&compilation.stderr)
    );
    fs::remove_dir_all(directory).expect("remove Swift compilation directory");
}

#[cfg(target_os = "macos")]
#[test]
fn swift_wire_reader_and_writer_round_trip() {
    let directory = env::temp_dir().join(format!(
        "boltffi-swift-wire-{}-{}",
        std::process::id(),
        UNIX_EPOCH.elapsed().expect("system clock").as_nanos()
    ));
    fs::create_dir_all(&directory).expect("create Swift wire directory");
    let output = rendered_output(&support::fixture("exports/string_functions"), host());
    output.files().iter().for_each(|file| {
        let path = directory.join(file.path().as_path());
        fs::create_dir_all(path.parent().expect("generated file directory"))
            .expect("create generated file directory");
        fs::write(path, file.contents()).expect("write generated file");
    });
    fs::write(
        directory.join("module.modulemap"),
        "module DemoFFI { header \"boltffi.h\" export * }\n",
    )
    .expect("write C module map");
    let executable = directory.join("wire-round-trip");
    let compilation = Command::new("swiftc")
        .arg("-I")
        .arg(&directory)
        .arg(directory.join(swift_file(&output).path().as_path()))
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/swift/wire_round_trip/main.swift"
        ))
        .arg("-o")
        .arg(&executable)
        .output()
        .expect("run Swift compiler");
    assert!(
        compilation.status.success(),
        "generated Swift failed to compile in {}:\n{}\n{}",
        directory.display(),
        String::from_utf8_lossy(&compilation.stdout),
        String::from_utf8_lossy(&compilation.stderr)
    );
    let execution = Command::new(&executable)
        .output()
        .expect("run Swift wire round-trip probe");
    assert!(
        execution.status.success(),
        "Swift wire round-trip probe failed:\n{}\n{}",
        String::from_utf8_lossy(&execution.stdout),
        String::from_utf8_lossy(&execution.stderr)
    );
    fs::remove_dir_all(directory).expect("remove Swift wire directory");
}
