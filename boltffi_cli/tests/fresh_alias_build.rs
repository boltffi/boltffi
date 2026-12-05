//! The first build of a fresh checkout, before any `boltffi generate`, still expands
//! exports that name their types through aliases, and the bindings generated after it
//! name the types the aliases stand for.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fresh_alias_build")
}

fn boltffi(arguments: &[&str], build_directory: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_boltffi"))
        .args(arguments)
        .current_dir(fixture())
        .env("CARGO_TARGET_DIR", build_directory)
        .env("CARGO_BUILD_BUILD_DIR", build_directory)
        .output()
        .expect("the boltffi binary runs")
}

fn report(output: &Output) -> String {
    format!(
        "--- stdout ---\n{}\n--- stderr ---\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    )
}

#[test]
fn a_fresh_checkout_builds_exports_that_name_types_through_aliases() {
    let build_directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("fresh_alias_build");
    let bindings_directory = build_directory.join("typescript");

    let build = boltffi(&["build", "wasm"], &build_directory);
    assert!(
        build.status.success(),
        "`boltffi build wasm` failed before any `boltffi generate`. An export naming \
         `Coordinate` or `Route` crosses through the crossing of the type the alias \
         names, so it builds without generated bindings.\n\n{}",
        report(&build),
    );

    let bindings_path = bindings_directory
        .to_str()
        .expect("the output path is UTF-8");
    let generate = boltffi(
        &["generate", "typescript", "--output", bindings_path],
        &build_directory,
    );
    assert!(
        generate.status.success(),
        "`boltffi generate typescript` failed after the build.\n\n{}",
        report(&generate),
    );

    let bindings = fs::read_to_string(bindings_directory.join("fresh_alias_build_fixture.ts"))
        .expect("the generated TypeScript module exists");
    assert!(
        bindings.contains("export function walk(start: Point, route: readonly Point[]): Leg"),
        "`walk` must take the `Point` that `Coordinate` names and the `Vec<Point>` that \
         `Route` names:\n{bindings}",
    );
    assert!(
        bindings.contains("readonly length: number;"),
        "`Leg::length` must be the `f64` that `Meters` names:\n{bindings}",
    );
}
