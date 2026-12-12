use std::{
    fs,
    path::Path,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

use boltffi_ast::PackageInfo;
use boltffi_backend::target::dart_web::DartWebHost;
use boltffi_binding::{Wasm32, lower};

fn dart() -> Command {
    if cfg!(windows) {
        let mut command = Command::new("cmd");
        command.args(["/C", "dart"]);
        command
    } else {
        Command::new("dart")
    }
}

fn run(command: &mut Command) {
    let output = command.output().expect("tool starts");
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn generated_web_bindings_execute() {
    if !dart()
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
        || !Command::new("node")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    {
        eprintln!("Dart web execution test requires Dart and Node.js");
        return;
    }
    let directory = std::env::temp_dir().join(format!(
        "boltffi-dart-web-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&directory).unwrap();
    let ast = boltffi_test_source::scan_file(
        syn::parse_str(include_str!("fixtures/dart_web/runtime.rs")).unwrap(),
        PackageInfo::new("probe", None),
    )
    .unwrap();
    let bindings = lower::<Wasm32>(&boltffi_testing::compiled(ast)).unwrap();
    let output = DartWebHost::new("probe")
        .unwrap()
        .into_target()
        .render(&bindings)
        .unwrap();
    output
        .files()
        .iter()
        .map(|file| (file.path().as_path().to_path_buf(), file.contents()))
        .chain([
            (
                "main.dart".into(),
                include_str!("fixtures/dart_web/main.dart"),
            ),
            ("run.mjs".into(), include_str!("fixtures/dart_web/run.mjs")),
            (
                "support.mjs".into(),
                include_str!("../templates/target/dart_web/support.js"),
            ),
        ])
        .for_each(|(path, contents)| fs::write(directory.join(path), contents).unwrap());
    let runtime = directory.join("runtime");
    fs::create_dir(&runtime).unwrap();
    fs::write(runtime.join("package.json"), "{\"type\":\"module\"}").unwrap();
    let vendor = Path::new(env!("CARGO_MANIFEST_DIR")).join("../boltffi_cli/vendor/runtime-js");
    fs::read_dir(vendor)
        .unwrap()
        .map(Result::unwrap)
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "js"))
        .for_each(|entry| {
            fs::copy(entry.path(), runtime.join(entry.file_name())).unwrap();
        });
    run(dart()
        .current_dir(&directory)
        .args(["compile", "js", "main.dart", "-o", "main.js"]));
    run(Command::new("node").current_dir(&directory).arg("run.mjs"));
    run(dart()
        .current_dir(&directory)
        .args(["compile", "wasm", "main.dart", "-o", "main.wasm"]));
    run(Command::new("node")
        .current_dir(&directory)
        .args(["run.mjs", "wasm"]));
    fs::remove_dir_all(directory).unwrap();
}
