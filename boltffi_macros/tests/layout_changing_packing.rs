use std::path::PathBuf;
use std::process::Command;

#[test]
fn packing_that_moves_a_field_fails_to_compile() {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/layout_changing_packing/Cargo.toml");
    let target = std::env::temp_dir().join(format!(
        "boltffi-layout-changing-packing-{}",
        std::process::id()
    ));

    let output = Command::new(env!("CARGO"))
        .args(["check", "--locked"])
        .arg("--manifest-path")
        .arg(&fixture)
        .env("CARGO_TARGET_DIR", &target)
        .env("CARGO_BUILD_BUILD_DIR", &target)
        .output()
        .expect("fixture cargo check starts");
    let stderr = String::from_utf8_lossy(&output.stderr);
    std::fs::remove_dir_all(&target).expect("remove fixture target directory");

    assert!(
        !output.status.success(),
        "a packed record whose packing moves `count` compiled\nstderr\n{stderr}"
    );
    assert!(
        stderr.contains(
            "#[data] supports repr(packed) only when packing leaves the repr(C) layout unchanged"
        ),
        "the packed record failed for another reason\nstderr\n{stderr}"
    );
}
