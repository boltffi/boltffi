use crate::check::{EnvironmentCheck, install_missing_targets_for_toolchain};
use crate::cli::Result;
use crate::target::RustTarget;

pub struct CheckOptions {
    pub fix: bool,
    pub apple: bool,
    pub apple_targets: Vec<RustTarget>,
    pub android: bool,
    pub android_targets: Vec<RustTarget>,
    pub wasm: bool,
    pub wasm_target_triple: Option<String>,
    pub toolchain_selector: Option<String>,
}

impl Default for CheckOptions {
    fn default() -> Self {
        Self {
            fix: false,
            apple: true,
            apple_targets: RustTarget::ALL_IOS.to_vec(),
            android: true,
            android_targets: RustTarget::ALL_ANDROID.to_vec(),
            wasm: true,
            wasm_target_triple: Some(RustTarget::WASM32_UNKNOWN_UNKNOWN.triple().to_string()),
            toolchain_selector: None,
        }
    }
}

pub fn run_check(options: CheckOptions) -> Result<bool> {
    run_check_with(
        options,
        EnvironmentCheck::run_with_required_triples_for_toolchain,
        install_missing_targets_for_toolchain,
    )
}

fn run_check_with<CheckFn, InstallFn>(
    options: CheckOptions,
    mut run_env_check: CheckFn,
    mut install_targets: InstallFn,
) -> Result<bool>
where
    CheckFn: FnMut(&[String], Option<&str>) -> EnvironmentCheck,
    InstallFn: FnMut(&[String], Option<&str>) -> Result<()>,
{
    let required_triples = required_triples(&options);
    let toolchain_selector = options.toolchain_selector.as_deref();
    let mut check = run_env_check(&required_triples, toolchain_selector);

    print_environment_status(&check, &options);

    if options.fix && check.has_missing_targets() {
        println!();
        println!("Installing missing targets...");
        install_targets(&check.missing_targets, toolchain_selector)?;
        println!("Done!");
        check = run_env_check(&required_triples, toolchain_selector);
    }

    Ok(evaluate_environment_readiness(&check, &options))
}

fn required_triples(options: &CheckOptions) -> Vec<String> {
    let mut required_triples = Vec::new();

    if options.apple {
        required_triples.extend(
            options
                .apple_targets
                .iter()
                .map(|target| target.triple().to_string()),
        );
    }

    if options.android {
        required_triples.extend(
            options
                .android_targets
                .iter()
                .map(|target| target.triple().to_string()),
        );
    }

    if options.wasm {
        required_triples.push(
            options
                .wasm_target_triple
                .clone()
                .unwrap_or_else(|| RustTarget::WASM32_UNKNOWN_UNKNOWN.triple().to_string()),
        );
    }

    required_triples
}

fn evaluate_environment_readiness(check: &EnvironmentCheck, options: &CheckOptions) -> bool {
    let apple_tools_ready = !options.apple
        || (check.tools.xcode_cli
            && check.tools.xcodebuild
            && (!apple_targets_require_lipo(&options.apple_targets) || check.tools.lipo));

    check.rust_version.is_some()
        && !check.has_missing_targets()
        && apple_tools_ready
        && (!options.android || check.is_ready_for_android())
}

pub(crate) fn apple_targets_require_lipo(apple_targets: &[RustTarget]) -> bool {
    let simulator_slices = apple_targets
        .iter()
        .filter(|target| target.platform() == crate::target::Platform::IosSimulator)
        .count();
    let macos_slices = apple_targets
        .iter()
        .filter(|target| target.platform() == crate::target::Platform::MacOs)
        .count();

    simulator_slices > 1 || macos_slices > 1
}

fn print_environment_status(check: &EnvironmentCheck, options: &CheckOptions) {
    println!("Environment");

    match &check.rust_version {
        Some(version) => println!("  {} {}", status_icon(true), version),
        None => println!("  {} Rust not found", status_icon(false)),
    }

    println!();

    if options.apple {
        let requires_lipo = apple_targets_require_lipo(&options.apple_targets);
        print_apple_targets(check, &options.apple_targets);
        println!();

        println!("Apple Tools");
        println!("  {} Xcode CLI tools", status_icon(check.tools.xcode_cli));
        if requires_lipo {
            println!("  {} lipo", status_icon(check.tools.lipo));
        } else {
            println!("  [ok] lipo (not required for configured slices)");
        }
        println!("  {} xcodebuild", status_icon(check.tools.xcodebuild));
        println!();
    }

    if options.android {
        println!("Android Targets");
        options.android_targets.iter().for_each(|target| {
            let installed = check.installed_targets.iter().any(|t| t == target.triple());
            println!("  {} {}", status_icon(installed), target.triple());
        });
        println!();

        println!("Android Tools");
        match &check.tools.android_ndk {
            Some(path) => println!("  {} Android NDK ({})", status_icon(true), path),
            None => println!("  {} Android NDK not found", status_icon(false)),
        }
        println!();
    }

    if options.wasm {
        println!("WASM Targets");
        let wasm_target = options
            .wasm_target_triple
            .as_deref()
            .unwrap_or(RustTarget::WASM32_UNKNOWN_UNKNOWN.triple());
        let installed = check
            .installed_targets
            .iter()
            .any(|installed| installed == wasm_target);
        println!("  {} {}", status_icon(installed), wasm_target);
        println!();
    }

    if check.has_missing_targets() {
        println!("Missing targets can be installed with:");
        check
            .fix_commands_for_toolchain(options.toolchain_selector.as_deref())
            .iter()
            .for_each(|cmd| {
                println!("  {}", cmd);
            });
        println!();
        println!("Or run: boltffi check --fix");
    }
}

fn status_icon(success: bool) -> &'static str {
    if success { "[ok]" } else { "[missing]" }
}

fn print_apple_targets(check: &EnvironmentCheck, apple_targets: &[RustTarget]) {
    print_apple_target_group(
        check,
        apple_targets,
        "Apple Targets (iOS)",
        crate::target::Platform::Ios,
    );
    print_apple_target_group(
        check,
        apple_targets,
        "Apple Targets (iOS Simulator)",
        crate::target::Platform::IosSimulator,
    );
    print_apple_target_group(
        check,
        apple_targets,
        "Apple Targets (macOS)",
        crate::target::Platform::MacOs,
    );
}

fn print_apple_target_group(
    check: &EnvironmentCheck,
    apple_targets: &[RustTarget],
    label: &str,
    platform: crate::target::Platform,
) {
    let matching_targets: Vec<_> = apple_targets
        .iter()
        .filter(|target| target.platform() == platform)
        .collect();

    if matching_targets.is_empty() {
        return;
    }

    println!("{label}");
    matching_targets.iter().for_each(|target| {
        let installed = check.installed_targets.iter().any(|t| t == target.triple());
        println!("  {} {}", status_icon(installed), target.triple());
    });
    println!();
}

#[cfg(test)]
mod tests {
    use super::{
        CheckOptions, apple_targets_require_lipo, evaluate_environment_readiness, run_check_with,
    };
    use crate::check::{EnvironmentCheck, ToolsCheck};
    use crate::target::RustTarget;

    fn ready_check(
        installed_targets: Vec<String>,
        missing_targets: Vec<String>,
    ) -> EnvironmentCheck {
        EnvironmentCheck {
            rust_version: Some("rustc 1.97.1".to_string()),
            installed_targets,
            missing_targets,
            tools: ToolsCheck {
                xcode_cli: true,
                lipo: true,
                xcodebuild: true,
                android_ndk: Some("/ndk".to_string()),
            },
        }
    }

    #[test]
    fn requires_lipo_for_multi_slice_simulator_targets() {
        assert!(apple_targets_require_lipo(&[
            RustTarget::IOS_SIM_ARM64,
            RustTarget::IOS_SIM_X86_64,
        ]));
    }

    #[test]
    fn requires_lipo_for_multi_slice_macos_targets() {
        assert!(apple_targets_require_lipo(&[
            RustTarget::MACOS_ARM64,
            RustTarget::MACOS_X86_64,
        ]));
    }

    #[test]
    fn skips_lipo_for_single_slice_apple_configuration() {
        assert!(!apple_targets_require_lipo(&[
            RustTarget::IOS_ARM64,
            RustTarget::IOS_SIM_ARM64,
            RustTarget::MACOS_ARM64,
        ]));
    }

    #[test]
    fn fix_rechecks_environment_after_installing_missing_targets() {
        let wasm_triple = RustTarget::WASM32_UNKNOWN_UNKNOWN.triple().to_string();
        let options = CheckOptions {
            fix: true,
            apple: false,
            apple_targets: Vec::new(),
            android: false,
            android_targets: Vec::new(),
            wasm: true,
            wasm_target_triple: Some(wasm_triple.clone()),
            toolchain_selector: Some("+1.95.0".to_string()),
        };

        let installed = std::cell::Cell::new(false);
        let mut installed_calls = Vec::new();
        let check_passed = run_check_with(
            options,
            |required, toolchain| {
                assert_eq!(required, std::slice::from_ref(&wasm_triple));
                assert_eq!(toolchain, Some("+1.95.0"));
                if installed.get() {
                    ready_check(vec![wasm_triple.clone()], Vec::new())
                } else {
                    ready_check(Vec::new(), vec![wasm_triple.clone()])
                }
            },
            |targets, toolchain| {
                assert_eq!(toolchain, Some("+1.95.0"));
                installed_calls.extend_from_slice(targets);
                installed.set(true);
                Ok(())
            },
        )
        .expect("check with --fix should succeed");

        assert!(check_passed);
        assert_eq!(installed_calls, vec![wasm_triple]);
    }

    #[test]
    fn missing_rustc_fails_environment_readiness() {
        let mut check = ready_check(
            vec![RustTarget::WASM32_UNKNOWN_UNKNOWN.triple().to_string()],
            Vec::new(),
        );
        check.rust_version = None;
        let options = CheckOptions {
            fix: false,
            apple: false,
            apple_targets: Vec::new(),
            android: false,
            android_targets: Vec::new(),
            wasm: true,
            wasm_target_triple: Some(RustTarget::WASM32_UNKNOWN_UNKNOWN.triple().to_string()),
            toolchain_selector: None,
        };

        assert!(!evaluate_environment_readiness(&check, &options));
    }
}
