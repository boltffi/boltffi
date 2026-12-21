use boltffi_backend::{
    bridge::{
        c::CBridge,
        jni::{JniBridge, JniBridgeContract},
    },
    core::{BridgeLayer, BridgeOutput, BridgeStack},
};
use boltffi_binding::DeclarationRef;

mod support;

use support::{Case, Target, Trimmed};

const SOURCE_BLOCKS: [(&str, &str, &str); 7] = [
    (
        "static JavaVM *boltffi_jni_vm",
        "static inline void boltffi_jni_exit",
        "<jni thread runtime>",
    ),
    (
        "static void boltffi_jni_throw_runtime",
        "static void boltffi_jni_throw_illegal_argument",
        "<jni exception helpers>",
    ),
    (
        "static void boltffi_jni_throw_status",
        "static void boltffi_jni_throw_status",
        "<jni status helper>",
    ),
    (
        "static void boltffi_jni_throw_error_buffer",
        "static void boltffi_jni_throw_error_buffer",
        "<jni error-buffer helper>",
    ),
    (
        "static jbyteArray boltffi_jni_buffer_to_byte_array",
        "static inline FfiBuf_u8 boltffi_jni_byte_array_to_buffer",
        "<jni byte-array helpers>",
    ),
    (
        "static bool boltffi_jni_read_record",
        "static jbyteArray boltffi_jni_record_to_byte_array",
        "<jni record helpers>",
    ),
    (
        "static jmethodID boltffi_jni_continuation_method",
        "static void boltffi_jni_continuation_callback",
        "<jni continuation helper>",
    ),
];

const RUNTIME_FIXTURES: &[&str] = &[
    "exports/async_complete_return_shapes",
    "exports/closure_result_return",
    "callback/async_callback_string_return",
];

fn bridge_with_owner(source: &str, package: &str, class: &str) -> BridgeOutput<JniBridgeContract> {
    BridgeLayer::new(
        CBridge::new("jni/demo.h").expect("C header bridge"),
        JniBridge::new(package, class, "jni/jni_glue.c").expect("JNI bridge"),
    )
    .build(&support::bindings(source))
    .expect("JNI bridge stack")
}

fn bridge(source: &str) -> BridgeOutput<JniBridgeContract> {
    bridge_with_owner(source, "com.boltffi.demo", "Native")
}

#[test]
fn java_worker_scopes_are_opt_in_and_only_change_jni_glue() {
    use boltffi_backend::target::java::JavaHost;

    let bindings = support::bindings(&support::fixtures(RUNTIME_FIXTURES));
    let host = JavaHost::new("com.boltffi.demo", "Demo").unwrap();
    let render = |host: JavaHost| {
        host.render_with_coverage(&bindings, boltffi_backend::core::CoverageMode::Partial)
            .unwrap()
            .files()
            .iter()
            .map(|file| (file.path().as_path().to_owned(), file.contents().to_owned()))
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let mut default = render(host.clone());
    assert_eq!(default, render(host.clone().worker_scopes(false)));
    let mut enabled = render(host.worker_scopes(true));
    let path = std::path::Path::new("jni/jni_glue.c");
    let flag = "#define BOLTFFI_JNI_WORKER_SCOPES 1";
    assert!(!default.remove(path).unwrap().contains(flag));
    assert!(enabled.remove(path).unwrap().contains(flag));
    assert_eq!(default, enabled);
}

fn raw_files(source: &str, class: &str) -> Vec<(String, String)> {
    bridge_with_owner(source, "com.boltffi.demo", class)
        .output()
        .files()
        .iter()
        .map(|file| {
            (
                file.path().as_path().display().to_string(),
                file.contents().to_owned(),
            )
        })
        .collect()
}

fn raw_view(source: &str, class: &str) -> String {
    raw_files(source, class)
        .into_iter()
        .map(|(path, contents)| format!("===== {path} =====\n{contents}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn trimmed(path: &str, contents: &str) -> Trimmed {
    match path.ends_with(".h") {
        true => Trimmed::new(contents)
            .cut(
                |view| {
                    support::through_line(view, "void boltffi_clear_last_error(void);")
                        .map(|end| 0..end)
                },
                Some("<c abi support declarations>"),
            )
            .cut(
                |view| {
                    let footer = "\n#ifdef __cplusplus\n}\n#endif";
                    view.find(footer).map(|start| start..start + footer.len())
                },
                None,
            ),
        false => SOURCE_BLOCKS.into_iter().fold(
            Trimmed::new(contents).cut(
                |view| support::through_line(view, "#include \"demo.h\"").map(|end| 0..end),
                Some("<jni source includes>"),
            ),
            |source, (start, end, marker)| {
                source.cut(
                    |view| {
                        let from = view.find(start)?;
                        let item = support::item(&view[from..], end)?;
                        Some(from..from + item.end)
                    },
                    Some(marker),
                )
            },
        ),
    }
}

fn rendered_files(fixtures: &[&str]) -> Vec<(String, Trimmed)> {
    raw_files(&support::fixtures(fixtures), "Native")
        .into_iter()
        .map(|(path, contents)| {
            let source = trimmed(&path, &contents);
            (path, source)
        })
        .collect()
}

fn rendered(fixtures: &[&str]) -> String {
    rendered_files(fixtures)
        .into_iter()
        .map(|(path, source)| format!("===== {path} =====\n{}\n", source.view))
        .collect::<Vec<_>>()
        .join("\n")
}

fn rendered_case(case: &Case) -> String {
    rendered(case.fixtures)
}

#[test]
fn jni_bridge_renders_shared_cases_as_changes_to_the_baseline() {
    support::snapshots(Target::Jni, rendered_case)
        .for_each(|(name, snapshot)| insta::assert_snapshot!(name, snapshot));
}

#[test]
fn jni_bridge_emits_the_shared_support_fragments() {
    let runtime = rendered_files(RUNTIME_FIXTURES)
        .into_iter()
        .map(|(path, source)| format!("===== {path} =====\n{}", source.runtime()))
        .collect::<Vec<_>>()
        .join("\n");

    SOURCE_BLOCKS
        .into_iter()
        .for_each(|(_, _, marker)| assert!(runtime.contains(marker), "missing {marker}"));
    insta::assert_snapshot!("runtime", runtime);
}

#[test]
fn jni_bridge_shares_one_output_between_box_and_arc_callback_handle_returns() {
    assert_eq!(
        rendered(&["callback/callback_method_callback_handle_return"]),
        rendered(&["callback_return/shared_callback_handle_return"])
    );
}

#[test]
fn jni_bridge_renders_expected_fragments() {
    [
        (
            &["callback/foreign_callback_parameter"][..],
            &["static BoltFFICallbackHandle boltffi_jni_callback_parameter"][..],
        ),
        (
            &["callback/constructor_callback_parameter"],
            &[
                "boltffi_jni_callback_parameter((uint64_t)notifier",
                "static BoltFFICallbackHandle boltffi_jni_callback_parameter",
            ],
        ),
        (
            &["exports/parameter_defaults"],
            &[
                "(callback == 0 ? NULL : boltffi_jni____closure__i32_to_i32_call)",
                "(callback == 0 ? NULL : boltffi_jni____closure__i32_to_i32_release)",
            ],
        ),
    ]
    .into_iter()
    .for_each(|(fixtures, present)| {
        let rendered = rendered(fixtures);
        present
            .iter()
            .for_each(|fragment| assert!(rendered.contains(fragment), "missing `{fragment}`"));
    });
}

#[test]
fn jni_bridge_cleans_up_failed_direct_record_closure_arguments() {
    let rendered = rendered(&["exports/closure_direct_record_parameter"]);

    assert!(rendered.contains(
        "__boltffi_arg0_array = boltffi_jni_record_to_byte_array(env, &arg0, (uintptr_t)sizeof(arg0));"
    ));
    assert!(rendered.contains("if (__boltffi_arg0_array == NULL) {\n        goto __boltffi_fail;"));
    let cleanup = rendered
        .split("__boltffi_fail:;")
        .nth(1)
        .expect("failure cleanup");

    assert!(cleanup.contains("DeleteLocalRef(env, __boltffi_arg0_array)"));
    assert!(cleanup.contains("boltffi_jni_exit(env, attached);"));
    assert!(cleanup.contains("return (___Point){0};"));
}

#[test]
fn jni_bridge_reports_lifecycle_lookup_failures() {
    let rendered = raw_view(
        &support::fixture("callback/foreign_callback_parameter"),
        "Native",
    );

    [
        "boltffi_jni_lookup_global_class_with_diagnostic(env, \"com/boltffi/demo/Native\", \"com/boltffi/demo/Native\", &boltffi_jni_native_class)",
        "boltffi_jni_lookup_global_class_with_diagnostic(env, \"com/boltffi/demo/ListenerCallbacks\", \"com/boltffi/demo/ListenerCallbacks\", &g____ListenerVTable_class)",
        "boltffi_jni_lookup_static_method_with_diagnostic(env, g____ListenerVTable_class, \"com/boltffi/demo/ListenerCallbacks\", \"on_value\", \"on_value\", \"(JI)I\", \"(JI)I\", &g____ListenerVTable_on_value_method)",
    ]
    .into_iter()
    .for_each(|fragment| assert!(rendered.contains(fragment), "missing `{fragment}`"));
}

#[test]
fn jni_bridge_reports_custom_continuation_owner_class() {
    let rendered = raw_view(&support::fixture("exports/async_class_methods"), "Bindings");

    assert!(rendered.contains(
        "boltffi_jni_lookup_static_method_with_diagnostic(env, boltffi_jni_native_class, \"com/boltffi/demo/Bindings\", \"boltffiFutureContinuationCallback\", \"boltffiFutureContinuationCallback\", \"(JB)V\", \"(JB)V\", &boltffi_jni_continuation_method)"
    ));
    assert!(!rendered.contains(
        "boltffi_jni_lookup_static_method_with_diagnostic(env, boltffi_jni_native_class, \"Native\", \"boltffiFutureContinuationCallback\""
    ));
}

#[test]
fn jni_bridge_uses_utf8_diagnostics_for_supplementary_class_names() {
    let output = bridge_with_owner(
        &support::fixture("callback/foreign_callback_parameter"),
        "com.boltffi.𐐀runtime",
        "Native",
    );
    let source = output
        .output()
        .files()
        .iter()
        .find(|file| {
            file.path()
                .as_path()
                .extension()
                .is_some_and(|ext| ext == "c")
        })
        .expect("generated JNI source")
        .contents();

    assert!(source.contains(
        "boltffi_jni_lookup_global_class_with_diagnostic(env, \"com/boltffi/\\355\\240\\201\\355\\260\\200runtime/Native\", \"com/boltffi/\\360\\220\\220\\200runtime/Native\", &boltffi_jni_native_class)"
    ));
    assert!(source.contains(
        "boltffi_jni_lookup_static_method_with_diagnostic(env, g____ListenerVTable_class, \"com/boltffi/\\360\\220\\220\\200runtime/ListenerCallbacks\", \"on_value\", \"on_value\", \"(JI)I\", \"(JI)I\", &g____ListenerVTable_on_value_method)"
    ));
    assert!(source.contains(
        "could not resolve static method %s.%s%s\\n\", diagnostic_class_name, diagnostic_method_name, diagnostic_signature"
    ));
}

#[test]
fn jni_bridge_indexes_callback_registrations_by_source_id() {
    let source = support::fixture("callback/foreign_callback_parameter");
    let bindings = support::bindings(&source);
    let callback = bindings
        .decls()
        .iter()
        .find_map(|decl| match DeclarationRef::from(decl) {
            DeclarationRef::Callback(callback) => Some(callback),
            _ => None,
        })
        .expect("callback fixture declaration");
    let output = bridge(&source);

    assert_eq!(
        output
            .contract()
            .source_callback(callback.id())
            .map(|registration| registration.id()),
        Some(callback.id())
    );
}

#[test]
fn jni_bridge_contract_records_class_and_header() {
    let output = bridge(&support::fixture("exports/single_function"));
    let contract = output.contract();

    assert_eq!(contract.class().as_java_path(), "com.boltffi.demo.Native");
    assert_eq!(contract.c_header().as_str(), "demo.h");
    assert_eq!(contract.methods().len(), 1);
    assert_eq!(
        contract.methods()[0].symbol().to_string(),
        "Java_com_boltffi_demo_Native_boltffi_1function_14demo3add"
    );
}

#[test]
fn jni_bridge_indexes_native_methods_by_source_symbol() {
    let source = support::fixture("exports/single_function");
    let bindings = support::bindings(&source);
    let function = bindings
        .decls()
        .iter()
        .find_map(|decl| match DeclarationRef::from(decl) {
            DeclarationRef::Function(function) => Some(function),
            _ => None,
        })
        .expect("function fixture declaration");
    let output = bridge(&source);
    let method = output
        .contract()
        .source_method(function.symbol().id())
        .expect("JNI method for source symbol");

    assert_eq!(method.source_symbol(), function.symbol().id());
    assert_eq!(
        method.c_function().name(),
        function.symbol().name().as_str()
    );
}

#[test]
fn jni_bridge_indexes_stream_symbols_by_source_id() {
    let source = support::fixture("stream/protocol_functions");
    let bindings = support::bindings(&source);
    let streams = bindings
        .decls()
        .iter()
        .filter_map(|decl| match DeclarationRef::from(decl) {
            DeclarationRef::Stream(stream) => Some(stream),
            _ => None,
        })
        .collect::<Vec<_>>();
    let output = bridge(&source);
    let contract = output.contract();

    streams.iter().for_each(|stream| {
        [
            stream.protocol().subscribe(),
            stream.protocol().pop_batch(),
            stream.protocol().wait(),
            stream.protocol().poll(),
            stream.protocol().unsubscribe(),
            stream.protocol().free(),
        ]
        .into_iter()
        .for_each(|symbol| {
            let native_method = contract.source_method(symbol.id()).is_some();
            let direct_batch = contract.source_direct_batch(symbol.id()).is_some();
            assert_ne!(
                native_method, direct_batch,
                "each stream symbol must select exactly one JNI method shape"
            );
        });
    });
}
