use crate::{
    build::{
        BindingExpansion, BuildOptions, BuildResult, BuildSelection, Builder, CargoBuildProfile,
        OutputCallback, all_successful, failed_targets, resolve_build_profile,
    },
    cargo::Cargo,
    cli::{CliError, Result},
    commands::{
        generate::{GenerateOptions, GenerateTarget, run_generate_with_output},
        pack::PackDartOptions,
    },
    config::{Config, TargetSection},
    pack::{PackError, pack_generate_cargo_args, print_cargo_line, resolve_build_cargo_args},
    reporter::Reporter,
};

/// Shared by `pack dart` and `boltffi build dart`/`build all`'s Dart leg.
/// Sets `--cfg boltffi_dart`, which links the Dart callback runtime into
/// `boltffi` and makes the user crate's macros emit the dual-path stubs.
/// Other packs do not set this cfg, so those artifacts stay unbloated.
pub(crate) fn build_dart_targets(
    config: &Config,
    release: bool,
    build_cargo_args: &[String],
    verbose: bool,
) -> Result<Vec<BuildResult>> {
    let on_output: Option<OutputCallback> = if verbose {
        Some(Box::new(|line: &str| print_cargo_line(line)))
    } else {
        None
    };

    let expansion = dart_expansion(config, build_cargo_args)?;

    let mut options = dart_build_options(expansion, release, on_output);
    push_dart_cfg_env(&mut options.extra_env);

    let builder = Builder::new(config, options);
    builder.build_targets(&config.dart_targets())
}

fn push_dart_cfg_env(extra_env: &mut Vec<(String, String)>) {
    const DART_FLAGS: &[&str] = &["--cfg", "boltffi_dart", "--check-cfg=cfg(boltffi_dart)"];
    const SEP: char = '\u{1f}';

    if let Ok(encoded) = std::env::var("CARGO_ENCODED_RUSTFLAGS") {
        let mut parts: Vec<String> = encoded
            .split(SEP)
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect();
        parts.extend(DART_FLAGS.iter().map(|flag| (*flag).to_owned()));
        extra_env.push((
            "CARGO_ENCODED_RUSTFLAGS".to_string(),
            parts.join(&SEP.to_string()),
        ));
        return;
    }

    let rustflags = match std::env::var("RUSTFLAGS") {
        Ok(existing) if !existing.is_empty() => {
            format!("{existing} --cfg boltffi_dart --check-cfg=cfg(boltffi_dart)")
        }
        _ => "--cfg boltffi_dart --check-cfg=cfg(boltffi_dart)".to_string(),
    };
    extra_env.push(("RUSTFLAGS".to_string(), rustflags));
}

fn dart_expansion(config: &Config, build_cargo_args: &[String]) -> Result<BindingExpansion> {
    BindingExpansion::resolve_preferred(config, build_cargo_args, &config.crate_artifact_name())
}

fn dart_build_options(
    expansion: BindingExpansion,
    release: bool,
    on_output: Option<OutputCallback>,
) -> BuildOptions {
    BuildOptions {
        release,
        selection: BuildSelection::Expanded(Box::new(expansion)),
        on_output,
        extra_env: Vec::new(),
    }
}

pub(crate) fn pack_dart(
    config: &Config,
    options: PackDartOptions,
    reporter: &Reporter,
) -> Result<()> {
    if !config.is_dart_enabled() {
        return Err(CliError::CommandFailed {
            command: "targets.dart.enabled = false".to_string(),
            status: None,
        });
    }

    reporter.section("☕", "Packing Dart");

    let build_cargo_args =
        resolve_build_cargo_args(config, TargetSection::Dart, &options.execution.cargo_args);
    let build_profile = resolve_build_profile(options.execution.release, &build_cargo_args);

    if options.execution.regenerate {
        let step = reporter.step("Generating Dart bindings");
        run_generate_with_output(
            config,
            GenerateOptions {
                target: GenerateTarget::Dart,
                output: Some(config.dart_output()),
                experimental: options.experimental,
                cargo_args: pack_generate_cargo_args(
                    config,
                    TargetSection::Dart,
                    &GenerateTarget::Dart,
                    &options.execution.cargo_args,
                ),
                deny_skipped: options.execution.deny_skipped,
            },
        )?;

        step.finish_success();
    }

    if !options.execution.no_build {
        let step = reporter.step("Building Rust cdylib");
        let results = build_dart_targets(
            config,
            matches!(build_profile, CargoBuildProfile::Release),
            &build_cargo_args,
            step.is_verbose(),
        )?;
        if !all_successful(&results) {
            return Err(CliError::Pack(PackError::BuildFailed {
                targets: failed_targets(&results),
            }));
        }
        step.finish_success();
    }

    let step = reporter.step("Packaging native libraries");

    let cargo = Cargo::current(&build_cargo_args)?;

    let metadata = cargo.metadata()?;
    let cargo_manifest_path = cargo.manifest_path()?;
    let package_selector =
        cargo.effective_package_selector(config, &metadata, &cargo_manifest_path);

    let libraries = metadata.resolve_built_libraries_for_targets(
        &cargo_manifest_path,
        build_profile.output_directory_name(),
        &config.crate_artifact_name(),
        package_selector.as_deref(),
        &config.dart_targets(),
    )?;

    let package_dir = config.dart_output().join(&config.package.name);
    let native_libs_dir = package_dir.join("native");
    std::fs::create_dir_all(&native_libs_dir).map_err(|source| {
        CliError::CreateDirectoryFailed {
            path: native_libs_dir.clone(),
            source,
        }
    })?;

    for l in libraries {
        let native_lib_triple_dir = native_libs_dir.join(l.target.triple());
        std::fs::create_dir_all(&native_lib_triple_dir).map_err(|source| {
            CliError::CreateDirectoryFailed {
                path: native_lib_triple_dir.clone(),
                source,
            }
        })?;

        let native_lib_filepath =
            native_lib_triple_dir.join(l.path.file_name().expect("file shouldn't terminate in .."));

        std::fs::copy(&l.path, &native_lib_filepath).map_err(|source| CliError::CopyFailed {
            from: l.path,
            to: native_lib_filepath,
            source,
        })?;
    }

    step.finish_success();

    reporter.finish();
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::{BindingExpansion, BuildSelection, dart_build_options, dart_expansion};
    use crate::config::Config;

    fn parse_config(input: &str) -> Config {
        let parsed: Config = toml::from_str(input).expect("toml parse failed");
        parsed.validate().expect("config validation failed");
        parsed
    }

    /// `pack dart` builds the cdylib through the selected expansion, so it builds
    /// the same library target with the same Cargo arguments as every other backend.
    #[test]
    fn dart_cdylib_builds_as_a_binding_expansion() {
        let expansion = BindingExpansion::fixture(
            "/workspace/Cargo.toml",
            "/workspace/demo/Cargo.toml",
            ["--features".to_string(), "ffi".to_string()],
        );

        let options = dart_build_options(expansion, false, None);

        assert!(matches!(options.selection, BuildSelection::Expanded(_)));
    }

    /// A crate whose only other FFI-capable target is a cdylib example must
    /// still resolve through the configured/default artifact rather than
    /// erroring on the ambiguity.
    #[test]
    fn dart_expansion_prefers_the_configured_artifact_over_an_ambiguous_ffi_target_set() {
        let unique_suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system time before unix epoch")
            .as_nanos();
        let crate_dir = std::env::temp_dir().join(format!(
            "boltffi-dart-multi-ffi-target-test-{unique_suffix}"
        ));
        std::fs::create_dir_all(crate_dir.join("src")).expect("create src dir");
        std::fs::create_dir_all(crate_dir.join("examples")).expect("create examples dir");
        std::fs::write(
            crate_dir.join("Cargo.toml"),
            "[package]\n\
             name = \"demo_multi\"\n\
             version = \"0.1.0\"\n\
             edition = \"2021\"\n\n\
             [lib]\n\
             crate-type = [\"cdylib\", \"rlib\"]\n\n\
             [[example]]\n\
             name = \"extra\"\n\
             crate-type = [\"cdylib\"]\n",
        )
        .expect("write Cargo.toml");
        std::fs::write(crate_dir.join("src/lib.rs"), "").expect("write lib.rs");
        std::fs::write(crate_dir.join("examples/extra.rs"), "fn main() {}\n")
            .expect("write example");

        let config = parse_config("[package]\nname = \"demo_multi\"\n");
        let cargo_args = vec![
            "--manifest-path".to_string(),
            crate_dir.join("Cargo.toml").display().to_string(),
        ];

        let expansion = dart_expansion(&config, &cargo_args);

        std::fs::remove_dir_all(&crate_dir).expect("cleanup temp dir");
        assert!(expansion.is_ok(), "{:?}", expansion.err());
    }
}
