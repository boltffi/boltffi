use boltffi_ast::PackageInfo;
use boltffi_backend::target::dart_web::DartWebHost;
use boltffi_binding::{Wasm32, lower};

fn render_dart_web(source: &str) -> String {
    let ast = boltffi_test_source::scan_file(
        syn::parse_str(source).expect("valid Rust fixture"),
        PackageInfo::new("demo", None),
    )
    .expect("AST scan succeeds");
    let bindings = lower::<Wasm32>(&ast).expect("WASM lowering succeeds");
    let output = DartWebHost::new("demo")
        .expect("valid Dart web module name")
        .into_target()
        .render(&bindings)
        .expect("Dart web rendering succeeds");
    assert!(
        output.diagnostics().is_empty(),
        "unexpected diagnostics: {:?}",
        output.diagnostics()
    );
    output
        .files()
        .iter()
        .find(|file| file.path().as_path().ends_with("demo.dart"))
        .expect("rendered demo.dart")
        .contents()
        .to_owned()
}

fn helper_block<'a>(source: &'a str, signature: &str) -> &'a str {
    let start = source
        .find(signature)
        .unwrap_or_else(|| panic!("missing `{signature}` in:\n{source}"));
    let rest = &source[start..];
    let end = rest
        .find("\n}\n")
        .map(|offset| offset + 3)
        .unwrap_or(rest.len());
    &rest[..end]
}

#[test]
fn dart_web_stream_guards_decode_errors_and_closed_controller() {
    let source = render_dart_web(
        r#"
        use boltffi::EventSubscription;
        use std::sync::Arc;

        #[export]
        pub struct StreamSource;

        #[export]
        impl StreamSource {
            #[ffi_stream(item = i64)]
            pub fn values(&self) -> Arc<EventSubscription<i64>> {
                unimplemented!()
            }
        }
        "#,
    );

    let block = helper_block(
        &source,
        "Stream<T> _boltffiStream<T>(JSObject Function(JSFunction) start, T Function(JSAny?) decode)",
    );

    assert!(
        block.contains("if (cancelled || controller.isClosed) return;"),
        "expected item callback to drop events after cancellation or close:\n{block}"
    );
    assert!(
        block.contains("controller.add(decode(item));")
            && block.contains("catch (error, stack) {\n            fail(error, stack);"),
        "expected synchronous decode errors to be caught and routed through fail():\n{block}"
    );
    assert!(
        block.contains("if (!cancelled && !controller.isClosed) {\n              controller.addError(error, stack);"),
        "expected done.onError to guard against cancelled or closed controller:\n{block}"
    );
    assert!(
        block.contains("if (cancelled) {\n          cancelSubscription();"),
        "expected synchronous cancel during start() to cancel the returned JS subscription:\n{block}"
    );
}
