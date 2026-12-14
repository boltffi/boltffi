use boltffi_ast::PackageInfo;
use boltffi_backend::{GeneratedOutput, target::python::PythonCExtHost};
use boltffi_binding::{Bindings, Native, lower};

fn render_python(source: &str) -> GeneratedOutput {
    let scanned = boltffi_test_source::scan_file(
        syn::parse_str(source).expect("valid source"),
        PackageInfo::new("demo", None),
    )
    .expect("source should scan");
    let bindings: Bindings<Native> = lower::<Native>(&scanned).expect("source should lower");
    PythonCExtHost::new()
        .into_target(&bindings)
        .expect("Python CExt target")
        .render(&bindings)
        .expect("Python target should render")
}

#[test]
fn python_loader_unloads_library_when_host_state_binding_fails() {
    let output = render_python(
        r#"
        #[export]
        pub fn ping() -> i32 {
            1
        }
        "#,
    );

    let extension = output
        .files()
        .iter()
        .find(|file| {
            file.path()
                .as_path()
                .extension()
                .and_then(|ext| ext.to_str())
                == Some("c")
        })
        .expect("generated C extension")
        .contents();

    let bind_block = extension
        .find("if (!boltffi_python_bind_host_state())")
        .expect("host state binding check");
    let snippet = &extension[bind_block..bind_block + 160];
    assert!(
        snippet.contains("boltffi_python_unload_library();") && snippet.contains("return NULL;"),
        "failed host-state binding should unload library handle before returning NULL:\n{snippet}"
    );
}

#[test]
fn python_future_cancel_and_stream_unsubscribe_free_handles_in_finally() {
    let output = render_python(
        r#"
        use std::sync::Arc;

        #[export]
        pub struct StreamSource;

        #[export]
        impl StreamSource {
            pub fn new() -> Self {
                Self
            }

            #[ffi_stream(item = i32)]
            pub fn values(&self) -> Arc<EventSubscription<i32>> {
                unimplemented!()
            }
        }

        #[export]
        pub async fn fetch() -> i32 {
            1
        }
        "#,
    );

    let package_py = output
        .files()
        .iter()
        .find(|file| file.path().as_path().ends_with("__init__.py"))
        .expect("generated Python package __init__.py")
        .contents();

    let cancel_start = package_py
        .find("def cancel(self) -> None:")
        .expect("_BoltFfiNativeFuture.cancel");
    let cancel_slice = &package_py[cancel_start..cancel_start + 320];
    assert!(
        cancel_slice.contains("try:")
            && cancel_slice.contains("self._cancel(handle)")
            && cancel_slice.contains("finally:")
            && cancel_slice.contains("self._free(handle)"),
        "_BoltFfiNativeFuture.cancel should free the handle in finally:\n{cancel_slice}"
    );

    let unsubscribe_start = package_py
        .find("def unsubscribe(self) -> None:")
        .expect("stream unsubscribe");
    let unsubscribe_slice = &package_py[unsubscribe_start..unsubscribe_start + 320];
    assert!(
        unsubscribe_slice.contains("try:")
            && unsubscribe_slice.contains("finally:")
            && unsubscribe_slice.contains("_free"),
        "stream subscription unsubscribe should free the handle in finally:\n{unsubscribe_slice}"
    );
}
