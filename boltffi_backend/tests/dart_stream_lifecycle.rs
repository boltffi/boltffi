use std::path::Path;

use boltffi_ast::PackageInfo;
use boltffi_backend::target::dart::DartHost;
use boltffi_binding::{Native, lower};

#[test]
fn dart_stream_defers_listener_close_and_free_until_in_flight_poll_completes() {
    let source = r#"
#[export]
pub struct Feed;

#[export]
impl Feed {
    pub fn new() -> Self {
        Self
    }

    #[ffi_stream(item = i32)]
    pub fn events(&self) -> std::sync::Arc<boltffi::EventSubscription<i32>> {
        unimplemented!()
    }
}
"#;
    let parsed = boltffi_test_source::scan_file(
        syn::parse_str(source).expect("valid fixture source"),
        PackageInfo::new("demo", None),
    )
    .expect("fixture should scan");
    let bindings = lower::<Native>(&parsed).expect("fixture should lower");
    let target = DartHost::new()
        .package("demo")
        .into_target()
        .expect("Dart target should build");
    let output = target.render(&bindings).expect("Dart target should render");
    let dart_file = output
        .files()
        .iter()
        .find(|file| file.path().as_path().extension() == Some(Path::new("dart").as_os_str()))
        .expect("rendered Dart file")
        .contents();

    assert!(dart_file.contains("var pollPending = false;"));
    assert!(dart_file.contains("_$$boltProcessListeners.remove(streamCallbackCallable);"));
    assert!(
        dart_file.contains(
            "streamCallbackCallable = _$$boltTrackListener(\n      $$ffi.NativeCallable.listener(streamCallback),\n    );"
        ),
        "stream listener callable must be tracked for shutdown"
    );
    assert!(
        dart_file.contains("if (!pollPending) {\n          release();\n        }"),
        "onCancel must defer closing NativeCallable and freeing native handle while a poll is pending"
    );
    assert!(
        dart_file.contains("void streamCallback(int data, int res) {\n      pollPending = false;\n      drainAndContinue(data, res);\n    }"),
        "streamCallback must clear pollPending before draining or releasing"
    );
}
