use std::path::PathBuf;
use std::process::Command;

#[test]
fn a_custom_over_a_builtin_type_crosses_once_the_builtin_feature_is_off() {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/custom_over_builtin/Cargo.toml");
    let target = std::env::temp_dir().join(format!(
        "boltffi-custom-over-builtin-{}",
        std::process::id()
    ));
    let output = Command::new(env!("CARGO"))
        .args(["test", "--locked"])
        .arg("--manifest-path")
        .arg(&fixture)
        .env("CARGO_TARGET_DIR", &target)
        .env("CARGO_BUILD_BUILD_DIR", &target)
        .env("RUSTC_WRAPPER", "")
        .output()
        .expect("fixture cargo test starts");
    std::fs::remove_dir_all(&target).expect("remove fixture target directory");

    assert!(
        output.status.success(),
        "custom over builtin fixture failed\nstdout\n{}\nstderr\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
