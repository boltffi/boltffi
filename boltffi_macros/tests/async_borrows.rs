use std::path::PathBuf;
use std::process::{Command, Output};

fn check(configuration: &str, arguments: &[&str]) -> Output {
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/async_borrows/Cargo.toml");
    let target = std::env::temp_dir().join(format!(
        "boltffi-async-borrows-{configuration}-{}",
        std::process::id()
    ));
    let output = Command::new(env!("CARGO"))
        .args(["check", "--locked"])
        .args(arguments)
        .arg("--manifest-path")
        .arg(&fixture)
        .env("CARGO_TARGET_DIR", &target)
        .env("CARGO_BUILD_BUILD_DIR", &target)
        .env("RUSTC_WRAPPER", "")
        .output()
        .expect("fixture cargo check starts");
    std::fs::remove_dir_all(&target).expect("remove fixture target directory");
    output
}

#[test]
fn an_async_export_keeps_a_borrowed_class_across_an_await() {
    let output = check("class", &[]);

    assert!(
        output.status.success(),
        "async borrowed class fixture failed\nstdout\n{}\nstderr\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn an_async_export_borrowing_a_string_asks_for_it_by_value() {
    let output = check("string", &["--features", "borrowed_string"]);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        !output.status.success(),
        "an async export borrowing a string compiled\nstderr\n{stderr}"
    );
    assert!(
        stderr.contains(
            "an async export keeps a borrowed argument across an await only when it is an \
             exported class"
        ) && stderr.contains("take the argument by value instead"),
        "borrowed string fixture failed for another reason\nstderr\n{stderr}"
    );
}

#[test]
fn an_async_export_borrowing_a_record_asks_for_it_by_value() {
    let output = check("record", &["--features", "borrowed_record"]);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        !output.status.success(),
        "an async export borrowing a record compiled\nstderr\n{stderr}"
    );
    assert!(
        stderr.contains(
            "an async export keeps a borrowed argument across an await only when it is an \
             exported class"
        ) && stderr.contains("take the argument by value instead"),
        "borrowed record fixture failed for another reason\nstderr\n{stderr}"
    );
}
