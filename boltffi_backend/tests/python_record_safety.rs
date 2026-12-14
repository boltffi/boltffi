use boltffi_ast::PackageInfo;
use boltffi_backend::target::python::PythonCExtHost;
use boltffi_binding::{Native, lower};

fn render_python_extension(source: &str) -> String {
    let ast = boltffi_test_source::scan_file(
        syn::parse_str(source).expect("valid Rust fixture"),
        PackageInfo::new("demo", None),
    )
    .expect("AST scan succeeds");
    let bindings = lower::<Native>(&ast).expect("native lowering succeeds");
    let output = PythonCExtHost::new()
        .into_target(&bindings)
        .expect("Python target")
        .render(&bindings)
        .expect("Python rendering succeeds");
    assert!(
        output.diagnostics().is_empty(),
        "unexpected diagnostics: {:?}",
        output.diagnostics()
    );
    output
        .files()
        .iter()
        .find(|file| file.path().as_path().ends_with("_native.c"))
        .expect("rendered _native.c")
        .contents()
        .to_owned()
}

#[test]
fn python_direct_record_guards_non_unicode_kwargs_and_clears_type_on_register_failure() {
    let extension = render_python_extension(
        r#"
        #[data]
        pub struct Point {
            pub x: f64,
            pub y: f64,
        }

        #[export]
        pub fn echo_point(point: Point) -> Point {
            point
        }
        "#,
    );

    assert!(
        extension.contains(
            "known |= PyUnicode_Check(key)\n                        && PyUnicode_CompareWithASCIIString(key, field_names[index]) == 0;"
        ),
        "expected PyUnicode_Check guard before PyUnicode_CompareWithASCIIString:\n{extension}"
    );
    assert!(
        extension.contains(
            "if (PyModule_AddObjectRef(module, \"Point\", boltffi_python_record_type_Point) < 0) {\n        Py_CLEAR(boltffi_python_record_type_Point);\n        return 0;\n    }"
        ) || (extension.contains("if (PyModule_AddObjectRef(module, \"Point\",")
            && extension.contains("Py_CLEAR(")),
        "expected Py_CLEAR on PyModule_AddObjectRef failure:\n{extension}"
    );
}

#[test]
fn python_encoded_record_checks_remaining_wire_bytes_before_list_allocation() {
    let extension = render_python_extension(
        r#"
        #[data]
        pub struct Packet {
            pub label: String,
            pub ids: Vec<i64>,
            pub tags: Vec<String>,
        }

        #[export]
        pub fn echo_packet(packet: Packet) -> Packet {
            packet
        }
        "#,
    );

    let prim_guard = "(uintptr_t)count > (reader->len - reader->offset) / 8";
    let str_guard = "(uintptr_t)count > (reader->len - reader->offset) / 4";

    let prim_guard_pos = extension.find(prim_guard).unwrap_or_else(|| {
        panic!("expected i64 sequence bounds guard `{prim_guard}` in _native.c")
    });
    let str_guard_pos = extension.find(str_guard).unwrap_or_else(|| {
        panic!("expected String sequence bounds guard `{str_guard}` in _native.c")
    });

    let prim_list_pos = extension[prim_guard_pos..]
        .find("PyList_New((Py_ssize_t)count)")
        .expect("expected PyList_New after i64 sequence guard");
    let str_list_pos = extension[str_guard_pos..]
        .find("PyList_New((Py_ssize_t)count)")
        .expect("expected PyList_New after String sequence guard");

    assert!(prim_list_pos > 0 && prim_list_pos < 250);
    assert!(str_list_pos > 0 && str_list_pos < 250);
}
