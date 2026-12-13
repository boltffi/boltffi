use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use proc_macro2::TokenStream;
use quote::quote;

use super::Target;

static CHECKS: AtomicUsize = AtomicUsize::new(0);

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("workspace root")
        .to_path_buf()
}

fn target_installed(triple: &str) -> bool {
    Command::new("rustup")
        .args(["target", "list", "--installed"])
        .output()
        .ok()
        .is_some_and(|output| {
            output.status.success()
                && String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .any(|installed| installed == triple)
        })
}

pub fn check(target: Target, modules: Vec<(&'static str, TokenStream)>) {
    if cfg!(miri) || modules.is_empty() {
        return;
    }
    let workspace = workspace_root();
    let root = workspace
        .join("target")
        .join("wrapper-checks")
        .join(format!(
            "{target:?}-{}-{}",
            std::process::id(),
            CHECKS.fetch_add(1, Ordering::Relaxed)
        ));
    if root.exists() {
        fs::remove_dir_all(&root).expect("remove old generated crate");
    }
    fs::create_dir_all(root.join("src")).expect("create generated crate");
    let manifest = format!(
        "[package]\nname = \"generated_wrapper_check\"\nversion = \"0.0.0\"\nedition = \"2024\"\npublish = false\n\n[workspace]\n\n[dependencies]\nboltffi = {{ path = \"{}\" }}\n",
        workspace
            .join("boltffi")
            .display()
            .to_string()
            .replace('\\', "/")
    );
    fs::write(root.join("Cargo.toml"), manifest).expect("write Cargo.toml");
    let names = modules.iter().map(|(name, _)| *name).collect::<Vec<_>>();
    let code = modules
        .into_iter()
        .map(|(_, code)| code)
        .collect::<TokenStream>();
    let source = quote! {
        #![deny(warnings)]
        #![allow(dead_code, reason = "fixture items exist only to be expanded")]
        #code
        ::boltffi::scaffolding!();
    };
    fs::write(root.join("src/lib.rs"), source.to_string()).expect("write lib.rs");
    let shared = workspace.join("target").join("wrapper-checks-target");
    let mut command = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    command
        .args(["check", "--quiet", "--manifest-path"])
        .arg(root.join("Cargo.toml"))
        .env("CARGO_TARGET_DIR", &shared)
        .env("CARGO_BUILD_BUILD_DIR", &shared)
        .env("RUSTC_WRAPPER", "");
    if target == Target::Wasm32 {
        assert!(
            target_installed("wasm32-unknown-unknown"),
            "rust target wasm32-unknown-unknown is not installed"
        );
        command.args(["--target", "wasm32-unknown-unknown"]);
    }
    let output = command
        .output()
        .expect("run cargo check for generated crate");
    assert!(
        output.status.success(),
        "generated crate for {names:?} failed to check\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
