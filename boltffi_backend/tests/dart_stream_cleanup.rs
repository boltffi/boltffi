use boltffi_ast::PackageInfo;
use boltffi_backend::target::dart::DartHost;
use boltffi_binding::{Native, lower};

fn render_dart(source: &str) -> String {
    let ast = boltffi_test_source::scan_file(
        syn::parse_str(source).expect("valid Rust fixture"),
        PackageInfo::new("demo", None),
    )
    .expect("AST scan succeeds");
    let bindings = lower::<Native>(&ast).expect("native lowering succeeds");
    let output = DartHost::new()
        .package("demo")
        .into_target()
        .expect("Dart target")
        .render(&bindings)
        .expect("Dart rendering succeeds");
    assert!(
        output.diagnostics().is_empty(),
        "unexpected diagnostics: {:?}",
        output.diagnostics()
    );
    output
        .files()
        .iter()
        .find(|file| file.path().as_path().ends_with("demo/lib/demo.dart"))
        .expect("rendered demo/lib/demo.dart")
        .contents()
        .to_owned()
}

fn method_block<'a>(source: &'a str, signature: &str) -> &'a str {
    let start = source
        .find(signature)
        .unwrap_or_else(|| panic!("missing method signature `{signature}` in:\n{source}"));
    let rest = &source[start..];
    let end = rest
        .find("\n}\n")
        .map(|offset| offset + 3)
        .unwrap_or(rest.len());
    &rest[..end]
}

#[test]
fn dart_stream_methods_release_native_buffers_in_finally_before_delivery() {
    let source = render_dart(
        r#"
        use boltffi::EventSubscription;
        use std::sync::Arc;

        #[export]
        pub struct StreamSource;

        #[export]
        impl StreamSource {
            #[ffi_stream(item = i32)]
            pub fn direct_async(&self) -> Arc<EventSubscription<i32>> {
                unimplemented!()
            }

            #[ffi_stream(item = i32, mode = "callback")]
            pub fn direct_callback(&self) -> Arc<EventSubscription<i32>> {
                unimplemented!()
            }

            #[ffi_stream(item = i32, mode = "batch")]
            pub fn direct_batch(&self) -> Arc<EventSubscription<i32>> {
                unimplemented!()
            }

            #[ffi_stream(item = String)]
            pub fn encoded_async(&self) -> Arc<EventSubscription<String>> {
                unimplemented!()
            }

            #[ffi_stream(item = String, mode = "callback")]
            pub fn encoded_callback(&self) -> Arc<EventSubscription<String>> {
                unimplemented!()
            }

            #[ffi_stream(item = String, mode = "batch")]
            pub fn encoded_batch(&self) -> Arc<EventSubscription<String>> {
                unimplemented!()
            }
        }
        "#,
    );

    for (signature, cleanup, delivers_to_controller) in [
        ("directAsync()", "_l$storage.dispose();", true),
        (
            "directCallback(void Function(int) callback)",
            "_l$storage.dispose();",
            true,
        ),
        ("directBatch()", "_l$storage.dispose();", false),
        ("encodedAsync()", "_f$boltffi_free_buf(_l$buffer);", true),
        (
            "encodedCallback(void Function(String) callback)",
            "_f$boltffi_free_buf(_l$buffer);",
            true,
        ),
        ("encodedBatch()", "_f$boltffi_free_buf(_l$buffer);", false),
    ] {
        let block = method_block(&source, signature);
        let try_pos = block
            .find("try {")
            .unwrap_or_else(|| panic!("expected `try {{` in {signature}:\n{block}"));
        let finally_pos = block
            .find("} finally {")
            .unwrap_or_else(|| panic!("expected `}} finally {{` in {signature}:\n{block}"));
        let cleanup_pos = block
            .find(cleanup)
            .unwrap_or_else(|| panic!("expected `{cleanup}` in {signature}:\n{block}"));

        assert!(
            try_pos < finally_pos && finally_pos < cleanup_pos,
            "cleanup must live inside finally in {signature}:\n{block}"
        );
        assert_eq!(
            block.matches(cleanup).count(),
            1,
            "cleanup should only run once in finally in {signature}:\n{block}"
        );

        if delivers_to_controller {
            let deliver_pos = block
                .find("_l$items.forEach(controller.add);")
                .unwrap_or_else(|| panic!("expected controller delivery in {signature}:\n{block}"));
            assert!(
                cleanup_pos < deliver_pos,
                "native buffer cleanup must happen before controller.add in {signature}:\n{block}"
            );
        }
    }
}
