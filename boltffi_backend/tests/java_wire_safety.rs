use boltffi_ast::PackageInfo;
use boltffi_backend::{
    CoverageMode,
    target::java::{JavaDesktopLoader, JavaHost},
};
use boltffi_binding::{Native, lower};

fn render_java_wire(source: &str) -> String {
    let ast = boltffi_test_source::scan_file(
        syn::parse_str(source).expect("valid Rust fixture"),
        PackageInfo::new("demo", None),
    )
    .expect("AST scan succeeds");
    let bindings = lower::<Native>(&ast).expect("native lowering succeeds");
    let output = JavaHost::new("com.boltffi.demo", "Demo")
        .expect("Java host")
        .desktop_loader(JavaDesktopLoader::None)
        .render_with_coverage(&bindings, CoverageMode::Complete)
        .expect("Java rendering succeeds");
    assert!(
        output.diagnostics().is_empty(),
        "unexpected diagnostics: {:?}",
        output.diagnostics()
    );
    output
        .files()
        .iter()
        .find(|file| file.path().as_path().ends_with("WireReader.java"))
        .or_else(|| {
            output
                .files()
                .iter()
                .find(|file| file.contents().contains("final class WireWriterPoolState"))
        })
        .expect("rendered Java wire runtime")
        .contents()
        .to_owned()
}

#[test]
fn java_wire_reader_bounds_preallocations_and_writer_pool_evicts_and_caps_buffers() {
    let wire = render_java_wire(
        r#"
        use std::collections::HashMap;

        #[data]
        pub struct Packet {
            pub flags: Vec<bool>,
            pub labels: Vec<String>,
            pub values: HashMap<String, i32>,
        }

        #[export]
        pub fn echo_packet(packet: Packet) -> Packet {
            packet
        }
        "#,
    );

    assert!(
        wire.contains("boolean[] readBooleanArray() {\n        int length = readArrayLength(1);"),
        "expected readBooleanArray to bound length with readArrayLength(1):\n{wire}"
    );
    assert!(
        wire.contains(
            "java.util.List<String> readStringSequence() {\n        int length = readArrayLength(4);"
        ),
        "expected readStringSequence to bound length with readArrayLength(4):\n{wire}"
    );
    assert!(
        wire.contains("new java.util.ArrayList<>(Math.min(length, buffer.remaining()))"),
        "expected readSequence to cap initial ArrayList capacity:\n{wire}"
    );
    assert!(
        wire.contains("new java.util.HashMap<>(mapCapacity(Math.min(length, buffer.remaining())))"),
        "expected readMap to cap initial HashMap capacity:\n{wire}"
    );
    assert!(
        wire.contains("private static final int MAX_RETAINED_CAPACITY = 1 << 20;")
            && wire.contains(
                "if (lease.capacity() > MAX_RETAINED_CAPACITY) {\n            return;\n        }"
            )
            && wire.contains(
                "if (leases.size() >= CACHE_SIZE) {\n            leases.pollLast();\n        }"
            ),
        "expected WireWriterPoolState to cap retained capacity and evict LRU when full:\n{wire}"
    );
}
