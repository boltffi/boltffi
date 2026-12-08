#[cfg(target_os = "macos")]
use std::{env, fs, process::Command, time::UNIX_EPOCH};

use boltffi_ast::PackageInfo;
use boltffi_backend::{
    Error,
    core::{GeneratedFile, GeneratedOutput},
    target::swift::{SwiftCustomMapping, SwiftHost},
};
use boltffi_binding::{Native, lower};

mod source;

use source::SourceFixture;

fn bindings(source: &str) -> boltffi_binding::Bindings<Native> {
    let file = syn::parse_str(source).expect("valid source fixture");
    let source = boltffi_test_source::scan_file(file, PackageInfo::new("demo", None))
        .expect("fixture should scan");
    lower::<Native>(&source).expect("fixture should lower")
}

fn rendered_fixture(name: &str) -> String {
    rendered_source(SourceFixture::one(name))
}

fn rendered_fixture_with_host(name: &str, host: SwiftHost) -> String {
    rendered_source_with_host(SourceFixture::one(name), host)
}

fn rendered_partial_fixture(name: &str) -> String {
    rendered_partial_source(SourceFixture::one(name))
}

fn rendered_source(fixture: SourceFixture) -> String {
    let host = SwiftHost::new("DemoFFI").expect("Swift host");
    rendered_source_with_host(fixture, host)
}

fn rendered_source_with_host(fixture: SourceFixture, host: SwiftHost) -> String {
    rendered_swift_file(&rendered_output_with_host(fixture, host))
}

fn rendered_output(fixture: SourceFixture) -> GeneratedOutput {
    let host = SwiftHost::new("DemoFFI").expect("Swift host");
    rendered_output_with_host(fixture, host)
}

fn rendered_output_with_host(fixture: SourceFixture, host: SwiftHost) -> GeneratedOutput {
    let bindings = bindings(&fixture.read());
    let target = host.into_target().expect("Swift target");
    target.render(&bindings).expect("Swift target renders")
}

fn rendered_partial_source(fixture: SourceFixture) -> String {
    let host = SwiftHost::new("DemoFFI").expect("Swift host");
    let bindings = bindings(&fixture.read());
    let target = host.into_target().expect("Swift target");
    let output = target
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
    match coverage.is_empty() {
        true => rendered_swift_file(&output),
        false => format!(
            "{}\n===== coverage =====\n{}",
            rendered_swift_file(&output),
            coverage.join("\n")
        ),
    }
}

fn rendered_swift_file(output: &GeneratedOutput) -> String {
    let swift_file = swift_file(output);
    rendered_snapshot(swift_file, declaration_source(swift_file.contents()))
}

fn rendered_swift_runtime(fixture: SourceFixture) -> String {
    let output = rendered_output(fixture);
    let swift_file = swift_file(&output);
    assert_eq!(
        swift_file
            .contents()
            .matches("@usableFromInline struct WireReader")
            .count(),
        1
    );
    rendered_snapshot(
        swift_file,
        runtime_source(swift_file.contents()).expect("Swift runtime helper"),
    )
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

fn rendered_snapshot(swift_file: &GeneratedFile, contents: &str) -> String {
    format!(
        "===== {} =====\n{}",
        swift_file.path().as_path().display(),
        contents
    )
}

fn declaration_source(contents: &str) -> &str {
    runtime_start(contents).map_or(contents, |start| contents[..start].trim_end())
}

fn runtime_source(contents: &str) -> Option<&str> {
    runtime_start(contents).map(|start| contents[start..].trim_start())
}

fn runtime_start(contents: &str) -> Option<usize> {
    [
        "private final class BoltFFIFutureState",
        "private func boltffiReadDirectStreamBatch",
        "@usableFromInline struct WireReader",
    ]
    .into_iter()
    .filter_map(|marker| contents.find(marker))
    .min()
}

#[test]
fn swift_target_renders_primitive_function_stack() {
    insta::assert_snapshot!(rendered_fixture("exports/single_function"));
}

#[test]
fn swift_target_emits_wire_runtime_once() {
    insta::assert_snapshot!(rendered_swift_runtime(SourceFixture::one(
        "exports/string_functions"
    )));
}

#[test]
fn swift_target_splits_long_parameter_lists() {
    insta::assert_snapshot!(rendered_source(SourceFixture::many([
        "exports/unsigned_functions",
        "exports/long_parameter_class_methods",
    ])));
}

#[test]
fn swift_target_renders_string_function_stack() {
    insta::assert_snapshot!(rendered_fixture("exports/string_functions"));
}

#[test]
fn swift_target_renders_encoded_function_stack() {
    insta::assert_snapshot!(rendered_source(SourceFixture::many([
        "records/person",
        "enums/shape",
        "enums/message",
        "exports/encoded_functions",
    ])));
}

#[test]
fn swift_target_renders_encoded_record_stack() {
    insta::assert_snapshot!(rendered_source(SourceFixture::many([
        "enums/role",
        "records/encoded_user",
        "exports/encoded_record_functions",
    ])));
}

#[test]
fn swift_target_renders_nullable_primitive_function_stack() {
    insta::assert_snapshot!(rendered_fixture("exports/nullable_primitive_functions"));
}

#[test]
fn swift_target_renders_builtin_values_through_shared_codec() {
    insta::assert_snapshot!(rendered_fixture("exports/builtin_functions"));
}

#[test]
fn swift_target_renders_maps_through_shared_codec() {
    insta::assert_snapshot!(rendered_fixture("exports/map_functions"));
}

#[test]
fn swift_target_renders_result_values_through_shared_codec() {
    insta::assert_snapshot!(rendered_fixture("exports/result_values"));
}

#[test]
fn swift_target_renders_async_complete_return_shapes() {
    insta::assert_snapshot!(rendered_source(SourceFixture::many([
        "records/person",
        "exports/async_complete_return_shapes",
    ])));
}

#[test]
fn swift_target_renders_async_class_methods() {
    insta::assert_snapshot!(rendered_fixture("exports/async_class_methods"));
}

#[test]
fn swift_target_renders_stream_protocols() {
    insta::assert_snapshot!(rendered_fixture("stream/protocol_functions"));
}

#[test]
fn swift_target_renders_stream_runtime() {
    insta::assert_snapshot!(rendered_swift_runtime(SourceFixture::one(
        "stream/protocol_functions"
    )));
}

#[test]
fn swift_target_renders_callback_handle_parameters() {
    insta::assert_snapshot!(rendered_partial_fixture(
        "callback/foreign_callback_parameter"
    ));
}

#[test]
fn swift_target_renders_callback_enum_parameters() {
    insta::assert_snapshot!(rendered_partial_fixture("callback/callback_enum_parameter"));
}

#[test]
fn swift_target_renders_callback_record_parameters() {
    insta::assert_snapshot!(rendered_partial_fixture(
        "callback/callback_record_parameter"
    ));
}

#[test]
fn swift_target_renders_callback_record_returns() {
    insta::assert_snapshot!(rendered_partial_fixture("callback/callback_record_return"));
}

#[test]
fn swift_target_renders_callback_encoded_parameters() {
    insta::assert_snapshot!(rendered_partial_fixture(
        "callback/callback_byte_slice_parameter"
    ));
}

#[test]
fn swift_target_renders_callback_encoded_returns() {
    insta::assert_snapshot!(rendered_partial_fixture("callback/callback_encoded_return"));
}

#[test]
fn swift_target_renders_callback_encoded_result_returns() {
    insta::assert_snapshot!(rendered_partial_fixture(
        "callback/callback_encoded_status_result"
    ));
}

#[test]
fn swift_target_renders_callback_direct_result_returns() {
    let rendered = rendered_partial_fixture("callback/callback_status_result");

    assert!(rendered.contains("(error as? FfiError)?.message ?? String(describing: error)"));
    assert!(!rendered.contains("boltffiEncodeUnexpectedCallbackError(error)"));

    insta::assert_snapshot!(rendered);
}

#[test]
fn swift_target_handles_unexpected_typed_callback_errors_without_forced_casts() {
    let rendered = rendered_partial_fixture("callback/callback_typed_error_result");

    assert!(rendered.contains("catch let error as LoadError"));
    assert!(rendered.contains("boltffiEncodeUnexpectedCallbackError(error)"));
    assert!(!rendered.contains("(error as? LoadError)!"));
}

#[test]
fn swift_target_renders_callback_optional_scalar_returns() {
    insta::assert_snapshot!(rendered_partial_fixture(
        "callback/callback_optional_scalar_return"
    ));
}

#[test]
fn swift_target_renders_callback_optional_scalar_parameters() {
    insta::assert_snapshot!(rendered_partial_fixture(
        "callback/callback_optional_scalar_parameter"
    ));
}

#[test]
fn swift_target_renders_callback_direct_vectors() {
    insta::assert_snapshot!(rendered_partial_fixture(
        "callback/callback_direct_vector_parameter"
    ));
}

#[test]
fn swift_target_renders_closure_parameters() {
    insta::assert_snapshot!(rendered_fixture("exports/closure_parameter"));
}

#[test]
fn swift_target_renders_direct_vector_closure_parameters() {
    insta::assert_snapshot!(rendered_fixture("exports/direct_vector_closure_parameter"));
}

#[test]
fn swift_target_renders_encoded_closure_return_shapes() {
    insta::assert_snapshot!(rendered_fixture("exports/encoded_closure_return_shapes"));
}

#[test]
fn swift_target_renders_callback_handle_closure_returns() {
    insta::assert_snapshot!(rendered_fixture("exports/closure_callback_handle_return"));
}

#[test]
fn swift_target_renders_returned_closure_functions() {
    insta::assert_snapshot!(rendered_fixture("exports/returned_closure_function"));
}

#[test]
fn swift_target_renders_returned_callback_handles() {
    insta::assert_snapshot!(rendered_partial_fixture("callback/callback_handle_return"));
}

#[test]
fn swift_target_renders_returned_callback_direct_vector_parameters() {
    insta::assert_snapshot!(rendered_partial_fixture(
        "callback/callback_handle_direct_vector_parameter"
    ));
}

#[test]
fn swift_target_renders_returned_callback_direct_vector_returns() {
    insta::assert_snapshot!(rendered_partial_fixture(
        "callback/callback_handle_direct_vector_return"
    ));
}

#[test]
fn swift_target_renders_nullable_returned_callback_handles() {
    insta::assert_snapshot!(rendered_partial_fixture(
        "callback/nullable_callback_handle_return"
    ));
}

#[test]
fn swift_target_renders_callback_method_callback_handle_parameters() {
    insta::assert_snapshot!(rendered_partial_fixture(
        "callback/callback_method_callback_handle_parameter"
    ));
}

#[test]
fn swift_target_renders_callback_method_callback_handle_returns() {
    insta::assert_snapshot!(rendered_partial_fixture(
        "callback/callback_method_callback_handle_return"
    ));
}

#[test]
fn swift_target_renders_async_callback_return_shapes() {
    let rendered = rendered_fixture("callback/async_callback_return_shapes");

    assert!(rendered.contains("catch let error as LoadError"));
    assert!(rendered.contains("boltffiEncodeUnexpectedCallbackError(error)"));
    assert!(!rendered.contains("(error as? LoadError)!"));

    insta::assert_snapshot!(rendered);
}

#[test]
fn swift_target_uses_the_native_unexpected_callback_error_encoder() {
    let rendered =
        rendered_swift_runtime(SourceFixture::one("callback/async_callback_return_shapes"));

    assert!(
        rendered.contains("func boltffiEncodeUnexpectedCallbackError(_ error: Error) -> FfiBuf_u8")
    );
    assert!(rendered.contains(
        "boltffi_callback_error(message.bindMemory(to: UInt8.self).baseAddress!, UInt(message.count - 1))"
    ));
}

#[test]
fn swift_target_renders_async_callback_unit_results() {
    let rendered = rendered_fixture("callback/async_callback_unit_result");

    assert!(rendered.contains("completion?(completionContext, FfiStatus(code: 0), FfiBuf_u8())"));

    insta::assert_snapshot!(rendered);
}

#[test]
fn swift_target_renders_async_callback_handle_returns() {
    insta::assert_snapshot!(rendered_fixture(
        "callback/async_callback_returning_callback_handle"
    ));
}

#[test]
fn swift_target_renders_fallible_functions_as_throwing_functions() {
    insta::assert_snapshot!(rendered_fixture("exports/fallible_returns"));
}

#[test]
fn swift_target_propagates_errors_through_unit_vector_calls() {
    let rendered = rendered_fixture("exports/fallible_unit_vectors");

    [
        "_ = try ids.withUnsafeBufferPointer",
        "_ = try weights.withUnsafeBufferPointer",
        "_ = try boltffiPointsStorage.withUnsafeBytes",
        "_ = try ids.withUnsafeMutableBufferPointer",
    ]
    .into_iter()
    .for_each(|expected| assert!(rendered.contains(expected), "missing `{expected}`"));

    insta::assert_snapshot!(rendered);
}

#[test]
fn swift_target_renders_direct_records_and_c_style_enums() {
    insta::assert_snapshot!(rendered_fixture("exports/direct_records_and_c_style_enums"));
}

#[test]
fn swift_target_passes_borrowed_direct_records_by_pointer() {
    let rendered = rendered_fixture("exports/borrowed_direct_record");

    assert!(rendered.contains("public func pointSum(point: Point) -> Double"));
    assert!(rendered.contains("var boltffiPointStorage = point.cValue"));
    assert!(rendered.contains("boltffi_function_4demo9point_sum(&boltffiPointStorage)"));
}

#[test]
fn swift_target_renders_documented_record_and_enum_methods() {
    insta::assert_snapshot!(rendered_fixture(
        "associated/direct_record_and_enum_callables"
    ));
}

#[test]
fn swift_target_writes_mutable_direct_record_receivers_back() {
    let rendered = rendered_fixture("associated/mutable_record_receiver");

    assert!(rendered.contains("public mutating func moveBy(dx: Double)"));
    assert!(rendered.contains("var boltffiPointOut: ___Point = self.cValue"));
    assert!(
        rendered.contains(
            "boltffi_method_record_4demo5Point7move_by(self.cValue, &boltffiPointOut, dx)"
        )
    );
    assert!(rendered.contains("self = Point(fromC: boltffiPointOut)"));
}

#[test]
fn swift_target_allocates_scoped_optional_initializer_locals() {
    insta::assert_snapshot!(rendered_fixture(
        "associated/scoped_optional_enum_initializer"
    ));
}

#[test]
fn swift_target_renders_class_handles_and_methods() {
    insta::assert_snapshot!(rendered_fixture("exports/kotlin_class_handles"));
}

#[test]
fn swift_target_preserves_rust_pascal_type_spelling() {
    insta::assert_snapshot!(rendered_fixture("exports/acronym_class"));
}

#[test]
fn swift_target_renders_constants() {
    insta::assert_snapshot!(rendered_fixture("constant/literals_and_accessors"));
}

#[test]
fn swift_target_renders_associated_constants_on_the_owner() {
    let source = rendered_fixture("constant/associated");

    assert!(source.contains("public static var black: Color"));
    assert!(source.contains("public static let channelCount: UInt8 = 4"));
    assert!(source.contains("public static let `default`: Mode = Mode.fast"));
    assert!(source.contains("public static var fallback: Mode"));
    assert!(source.contains("public static let variantCount: UInt8 = 2"));
    assert!(source.contains("public static let initial: State = State.idle"));
    assert!(source.contains("public static let maxColors: UInt8 = 16"));
    assert!(!source.contains("\npublic var black: Color"));
    assert!(!source.contains("unexportedAssociated"));
}

#[test]
fn swift_target_omits_redundant_enum_aliases_after_name_normalization() {
    let source = rendered_fixture("constant/enum_alias_collision");

    assert!(source.contains("case `default` = 1"));
    assert!(!source.contains("static let `default`"));
}

#[test]
fn swift_target_passes_primitive_direct_vectors() {
    insta::assert_snapshot!(rendered_fixture("direct_vector/primitive_vector_parameter"));
}

#[test]
fn swift_target_passes_mutable_primitive_slices_inout() {
    insta::assert_snapshot!(rendered_fixture(
        "direct_vector/mutable_primitive_slice_parameter"
    ));
}

#[test]
fn swift_target_returns_primitive_direct_vectors() {
    insta::assert_snapshot!(rendered_fixture("direct_vector/primitive_vector_return"));
}

#[test]
fn swift_target_passes_record_direct_vectors() {
    insta::assert_snapshot!(rendered_fixture("direct_vector/record_vector_parameter"));
}

#[test]
fn swift_target_returns_record_direct_vectors() {
    insta::assert_snapshot!(rendered_fixture("direct_vector/record_vector_return"));
}

#[test]
fn swift_target_renders_custom_types_through_representations() {
    insta::assert_snapshot!(rendered_fixture("exports/custom_type_functions"));
}

#[test]
fn swift_target_renders_custom_type_defaults_through_representations() {
    insta::assert_snapshot!(rendered_fixture("records/custom_type_default"));
}

#[test]
fn swift_target_renders_parameter_defaults() {
    insta::assert_snapshot!(rendered_fixture("exports/parameter_defaults"));
}

#[test]
fn swift_defaults_preserve_negative_zero_bits() {
    let rendered = rendered_fixture("exports/parameter_defaults");

    assert!(rendered.contains("value: Float = Float(bitPattern: 0x80000000)"));
    assert!(rendered.contains("value: Double = Double(bitPattern: 0x8000000000000000)"));
    assert!(rendered.contains("single: Float = Float(bitPattern: 0x80000000)"));
    assert!(rendered.contains("double: Double = Double(bitPattern: 0x8000000000000000)"));
}

#[test]
fn swift_defaults_use_mapped_custom_types() {
    let host = SwiftHost::new("DemoFFI")
        .expect("Swift host")
        .custom_mapping("Email", SwiftCustomMapping::url_string("URL"))
        .custom_mapping("Identifier", SwiftCustomMapping::uuid_string("UUID"));
    let rendered = rendered_fixture_with_host("exports/parameter_defaults", host);

    assert!(rendered.contains("email: URL = URL(string: \"mailto:ada@example.com\")!"));
    assert!(rendered.contains("email: URL? = URL(string: \"mailto:ada@example.com\")!"));
    assert!(rendered.contains("optionalEmail: URL? = nil"));
    assert!(rendered.contains(
        "identifier: UUID = UUID(uuidString: \"01234567-89ab-cdef-0123-456789abcdef\")!"
    ));
}

#[test]
fn swift_target_rejects_defaults_on_inout_parameters() {
    let bindings = bindings(
        r#"
        #[export]
        pub fn rename(#[boltffi::default("hello")] name: &mut String) {
            name.push_str("!");
        }
        "#,
    );
    let error = SwiftHost::new("DemoFFI")
        .expect("Swift host")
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
        let output =
            rendered_output_with_host(SourceFixture::one("exports/parameter_defaults"), host);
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

#[test]
fn swift_target_renders_string_custom_types_through_representations() {
    insta::assert_snapshot!(rendered_fixture("exports/custom_string_type_functions"));
}

#[test]
fn swift_target_renders_custom_type_mappings() {
    let host = SwiftHost::new("DemoFFI")
        .expect("Swift host")
        .custom_mapping("Email", SwiftCustomMapping::url_string("URL"));

    insta::assert_snapshot!(rendered_fixture_with_host(
        "exports/custom_string_type_functions",
        host
    ));
}

#[test]
fn swift_wire_codecs_step_over_direct_record_padding() {
    let rendered = rendered_fixture("records/padded_direct_record").replace("\r\n", "\n");
    for expected in [
        "let boltffiField0 = reader.readU16()\n        reader.skip(2)\n        let boltffiField1 = reader.readI32()",
        "let boltffiField2 = reader.readU8()\n        reader.skip(3)\n        return Padded(tag: boltffiField0, value: boltffiField1, flag: boltffiField2)",
        "writer.writeU16(self.tag)\n        writer.pad(2)\n        writer.writeI32(self.value)",
        "writer.writeU8(self.flag)\n        writer.pad(3)",
    ] {
        assert!(
            rendered.contains(expected),
            "missing `{expected}` in:\n{rendered}"
        );
    }
}

#[test]
fn swift_padded_decode_locals_do_not_shadow_the_reader() {
    let rendered =
        rendered_fixture("records/padded_direct_record_reader_field").replace("\r\n", "\n");
    let expected = "let boltffiField0 = reader.readU8()\n        reader.skip(3)\n        let boltffiField1 = reader.readU32()\n        return Shadowing(reader: boltffiField0, value: boltffiField1)";
    assert!(
        rendered.contains(expected),
        "missing `{expected}` in:\n{rendered}"
    );
    assert!(!rendered.contains("let reader ="));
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
    let output = rendered_output(SourceFixture::one("stream/protocol_functions"));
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
