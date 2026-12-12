use boltffi_ast::PackageInfo;
use boltffi_backend::target::{dart_web::DartWebHost, typescript::TypeScriptHost};
use boltffi_binding::{Wasm32, lower};

#[test]
fn wasm_hosts_reject_encoded_mutation_without_a_writeback_channel() {
    let source = boltffi_test_source::scan_file(
        syn::parse_str(
            r#"
            #[data]
            pub struct Message { pub text: String }
            #[export]
            pub fn update(value: &mut Message) { value.text.push_str("updated"); }
            "#,
        )
        .unwrap(),
        PackageInfo::new("probe", None),
    )
    .unwrap();
    let bindings = lower::<Wasm32>(&boltffi_testing::compiled(source)).unwrap();
    let dart = DartWebHost::new("probe")
        .unwrap()
        .into_target()
        .render(&bindings)
        .unwrap_err();
    let typescript = TypeScriptHost::new("probe")
        .unwrap()
        .into_target()
        .render(&bindings)
        .unwrap_err();
    assert!(
        dart.to_string().contains("mutable encoded parameter"),
        "{dart}"
    );
    assert!(
        typescript.to_string().contains("mutable encoded parameter"),
        "{typescript}"
    );
}

#[test]
fn typescript_rejects_mutable_scalars_it_cannot_write_back() {
    let bindings = lower::<Wasm32>(&boltffi_testing::compiled(
        boltffi_test_source::scan_file(
            syn::parse_str(
                r#"
                #[data]
                #[repr(i32)]
                pub enum Mode { Idle = 0, Busy = 1 }
                #[export]
                pub fn bump(value: &mut i32) { *value += 1; }
                #[export]
                pub fn toggle(mode: &mut Mode) { *mode = Mode::Busy; }
                "#,
            )
            .unwrap(),
            PackageInfo::new("probe", None),
        )
        .unwrap(),
    ))
    .unwrap();
    let output = TypeScriptHost::new("probe")
        .unwrap()
        .into_target()
        .render_partial(&bindings)
        .unwrap();
    let refused = output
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
    assert_eq!(
        refused,
        [
            "function bump: mutable direct parameter",
            "function toggle: mutable direct parameter",
        ]
    );
}
