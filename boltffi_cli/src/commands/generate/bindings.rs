use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use boltffi_backend::target::java::JavaDesktopLoader;
use boltffi_backend::target::jvm::{LibraryName, NativeLibraries};
use boltffi_backend::target::kmp::{KMP_SUPPORT_REPORT_FILE, KmpSupportMode};
use boltffi_backend::target::kotlin::{
    KotlinApiStyle as BackendKotlinApiStyle, KotlinDesktopLoader as BackendKotlinDesktopLoader,
    KotlinFactoryStyle as BackendKotlinFactoryStyle,
};
use boltffi_backend::target::ruby::{RubyCExtHost, name_style::extension_directory};
use boltffi_backend::{CoverageMode, GeneratedOutput};
use boltffi_bindgen::cargo::LibraryCargoArgs;
use boltffi_bindgen::generate::{Generation, GenerationError};
use boltffi_bindgen::target::Target;

use crate::build::BindingExpansion;
use crate::cargo::Cargo;
use crate::cli::{CliError, Result};
use crate::config::{
    Config, KotlinFactoryStyle, SpmLayout, TargetSection,
    targets::kotlin::{KotlinApiStyle, KotlinDesktopLoader},
};
use crate::toolchain::{AndroidToolchain, NativeHostToolchain};

use super::{
    GenerateOptions, GenerateTarget,
    java::{Output as JavaOutput, Plan as JavaPlan, Platform as JavaPlatform, TargetGeneration},
};

const KMP_MANAGED_GENERATED_PATHS: &[&str] = &[
    "settings.gradle.kts",
    "build.gradle.kts",
    KMP_SUPPORT_REPORT_FILE,
    "src/commonMain/kotlin",
    "src/jvmMain/kotlin",
    "src/androidMain/kotlin",
    "src/jvmMain/c",
    "src/androidMain/c",
];

struct RenderedTarget {
    target: String,
    output: GeneratedOutput,
}

impl RenderedTarget {
    fn difference(&self, label: &str, candidate: &Self) -> Option<String> {
        if self.output == candidate.output {
            return None;
        }
        let differing_files = self
            .output
            .files()
            .iter()
            .chain(candidate.output.files())
            .map(|file| file.path().as_path().to_path_buf())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter(|path| self.contents(path) != candidate.contents(path))
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>();
        Some(format!(
            "target-specific {label} outputs disagree between '{}' and '{}': files=[{}], coverage={}, diagnostics={}",
            self.target,
            candidate.target,
            differing_files.join(", "),
            self.output.coverage() != candidate.output.coverage(),
            self.output.diagnostics() != candidate.output.diagnostics(),
        ))
    }

    fn contents(&self, path: &Path) -> Option<&str> {
        self.output
            .files()
            .iter()
            .find(|file| file.path().as_path() == path)
            .map(|file| file.contents())
    }
}

pub(crate) fn render_consistent_target_generations<F>(
    target_name: &str,
    label: &str,
    generations: impl IntoIterator<Item = TargetGeneration>,
    mut render: F,
) -> Result<GeneratedOutput>
where
    F: FnMut(Generation) -> std::result::Result<GeneratedOutput, GenerationError>,
{
    let mut outputs = generations.into_iter().map(|generation| {
        let (target_label, generation) = generation.into_parts();
        render(generation)
            .map_err(|error| target_generation_error(target_name, &target_label, error))
            .map(|output| RenderedTarget {
                target: target_label,
                output,
            })
    });
    let generated = outputs
        .next()
        .transpose()?
        .ok_or_else(|| CliError::CommandFailed {
            command: format!("{label} generation requires at least one Cargo build contract"),
            status: None,
        })?;
    if let Some(mismatch) = outputs.try_fold(None, |mismatch, candidate| {
        candidate.map(|candidate| mismatch.or_else(|| generated.difference(label, &candidate)))
    })? {
        return Err(CliError::CommandFailed {
            command: mismatch,
            status: None,
        });
    }
    Ok(generated.output)
}

pub(crate) fn cargo_args_with_release(base_args: &[String], release: bool) -> Vec<String> {
    let has_profile_flag = base_args.iter().any(|arg| {
        matches!(arg.as_str(), "--release" | "-r" | "--profile") || arg.starts_with("--profile=")
    });
    (release && !has_profile_flag)
        .then(|| "--release".to_string())
        .into_iter()
        .chain(base_args.iter().cloned())
        .collect()
}

/// Config args for `build` and `generate` (plus `section`'s), then the CLI `--cargo-arg`s.
pub(crate) fn generation_cargo_args(
    config: &Config,
    section: Option<TargetSection>,
    options: &GenerateOptions,
) -> Vec<String> {
    let config_args = match section {
        Some(section) => config.cargo_args_for_target(section, &["build", "generate"]),
        None => config.cargo_args_for_commands(&["build", "generate"]),
    };
    config_args
        .into_iter()
        .chain(options.cargo_args.iter().cloned())
        .collect()
}

pub fn run_generation(config: &Config, options: &GenerateOptions) -> Result<()> {
    match &options.target {
        GenerateTarget::Swift => generate_swift(config, options),
        GenerateTarget::Python => generate_python(config, options),
        GenerateTarget::Java => generate_java(config, options),
        GenerateTarget::Kotlin => generate_kotlin(config, options),
        GenerateTarget::KotlinMultiplatform => generate_kmp(config, options),
        GenerateTarget::Typescript => generate_typescript(config, options),
        GenerateTarget::Dart => generate_dart(config, options),
        GenerateTarget::DartWeb => generate_dart_web(config, options),
        GenerateTarget::CSharp => generate_csharp(config, options),
        GenerateTarget::Header => generate_header(config, options),
        GenerateTarget::C => generate_c(config, options),
        GenerateTarget::Ruby => generate_ruby(config, options),
        other => Err(CliError::CommandFailed {
            command: format!("cannot directly generate {}", target_label(other)),
            status: None,
        }),
    }
}

fn generate_header(config: &Config, options: &GenerateOptions) -> Result<()> {
    if !config.is_apple_enabled() && !config.is_android_enabled() {
        return Err(CliError::CommandFailed {
            command: "both targets.apple.enabled and targets.android.enabled are false".to_owned(),
            status: None,
        });
    }

    let expansion =
        BindingExpansion::resolve(config, &generation_cargo_args(config, None, options))?;
    let output_directory = options.output.clone().unwrap_or_else(|| {
        if config.is_apple_enabled() {
            config.apple_header_output()
        } else {
            config.android_header_output()
        }
    });
    let output = expansion
        .generation()
        .render_c_header(format!("{}.h", config.library_name()))
        .map_err(|error| generation_error("c header", error))?;

    Generation::write_output(output, &output_directory)
        .map(drop)
        .map_err(|error| generation_error("c header", error))
}

fn generate_dart(config: &Config, options: &GenerateOptions) -> Result<()> {
    if !config.is_dart_enabled() {
        return Err(CliError::CommandFailed {
            command: "targets.dart.enabled = false".to_string(),
            status: None,
        });
    }

    let expansion = BindingExpansion::resolve(
        config,
        &generation_cargo_args(config, Some(TargetSection::Dart), options),
    )?;
    let output_directory = options
        .output
        .clone()
        .unwrap_or_else(|| config.targets.dart.output.clone());

    let output = expansion
        .generation()
        .dart_package(config.package.name.clone())
        .dart_native_artifact(expansion.artifact_name())
        .dart_standalone_pubspec(config.dart_standalone())
        .render(Target::Dart)
        .map_err(|error| generation_error(Target::Dart.name(), error))?;

    print_coverage(Target::Dart.name(), &output, options.deny_skipped)?;
    Generation::write_output(output, &output_directory)
        .map(drop)
        .map_err(|error| generation_error(Target::Dart.name(), error))
}

fn generate_dart_web(config: &Config, options: &GenerateOptions) -> Result<()> {
    if !config.should_process(Target::DartWeb, options.experimental) {
        return Err(CliError::CommandFailed {
            command: "targets.dart_web.enabled = false (or requires --experimental)".to_string(),
            status: None,
        });
    }

    let expansion = BindingExpansion::resolve(
        config,
        &generation_cargo_args(config, Some(TargetSection::Wasm), options),
    )?;
    let output_directory = options
        .output
        .clone()
        .unwrap_or_else(|| config.dart_web_output());

    expansion
        .generation()
        .triple(config.wasm_triple())
        .coverage_mode(CoverageMode::Partial)
        .dart_web_module(config.dart_web_module_name())
        .render(Target::DartWeb)
        .map_err(|error| generation_error(Target::DartWeb.name(), error))
        .and_then(|output| {
            print_coverage(Target::DartWeb.name(), &output, options.deny_skipped)?;
            Generation::write_output(output, &output_directory)
                .map(drop)
                .map_err(|error| generation_error(Target::DartWeb.name(), error))
        })
}

fn generate_typescript(config: &Config, options: &GenerateOptions) -> Result<()> {
    if !config.is_wasm_enabled() {
        return Err(CliError::CommandFailed {
            command: "targets.wasm.enabled = false".to_string(),
            status: None,
        });
    }

    let expansion = BindingExpansion::resolve(
        config,
        &generation_cargo_args(config, Some(TargetSection::Wasm), options),
    )?;
    let output_directory = options
        .output
        .clone()
        .unwrap_or_else(|| config.wasm_typescript_output());

    expansion
        .generation()
        .triple(config.wasm_triple())
        .coverage_mode(CoverageMode::Partial)
        .typescript_module(config.wasm_typescript_module_name())
        .typescript_runtime_package(config.wasm_runtime_package())
        .render(Target::TypeScript)
        .map_err(|error| generation_error("typescript", error))
        .and_then(|output| {
            print_coverage("typescript", &output, options.deny_skipped)?;
            Generation::write_output(output, &output_directory)
                .map(drop)
                .map_err(|error| generation_error("typescript", error))
        })
}

fn generate_java(config: &Config, options: &GenerateOptions) -> Result<()> {
    let plan = JavaPlan::resolve(config, options.output.clone())?;
    let cargo_args = generation_cargo_args(config, Some(TargetSection::Java), options);
    ensure_java_cargo_target_unset(&cargo_args, plan.platform())?;
    let expansion = BindingExpansion::resolve(config, &cargo_args)?;
    let generations = resolve_java_generations(config, &plan, &expansion)?;
    write_java(
        config,
        &plan,
        expansion.artifact_name(),
        generations,
        options.deny_skipped,
    )
}

fn ensure_java_cargo_target_unset(cargo_args: &[String], platform: JavaPlatform) -> Result<()> {
    let cargo = Cargo::current(cargo_args)?;
    let Some(target) = cargo.target_selector() else {
        return Ok(());
    };
    let (targets, source) = match platform {
        JavaPlatform::Jvm => ("desktop targets", "targets.java.jvm.host_targets"),
        JavaPlatform::Android => ("Android targets", "targets.android.architectures"),
    };
    Err(CliError::CommandFailed {
        command: format!(
            "generate java resolves {targets} from {source}; remove cargo --target '{target}'"
        ),
        status: None,
    })
}

fn resolve_java_generations(
    config: &Config,
    plan: &JavaPlan,
    expansion: &BindingExpansion,
) -> Result<Vec<TargetGeneration>> {
    match plan.platform() {
        JavaPlatform::Jvm => {
            let targets =
                config
                    .java_jvm_host_targets()
                    .map_err(|message| CliError::CommandFailed {
                        command: message,
                        status: None,
                    })?;
            Ok(NativeHostToolchain::discover_matrix(
                expansion.toolchain_selector(),
                expansion.cargo_args().as_slice(),
                expansion.selected_library().cargo_manifest_path(),
                &targets,
            )?
            .into_iter()
            .map(|(target, toolchain)| {
                let triple = toolchain.rust_target_triple().to_owned();
                let generation = expansion
                    .generation()
                    .triple(triple.clone())
                    .cargo_environment(toolchain.cargo_environment());
                TargetGeneration::new(
                    format!("{} [{triple}]", target.canonical_name()),
                    generation,
                )
            })
            .collect())
        }
        JavaPlatform::Android => {
            let toolchain = AndroidToolchain::discover(
                config.java_android_min_sdk(),
                config.android_ndk_version(),
            )?;
            config
                .android_targets()
                .into_iter()
                .map(|target| {
                    let triple = target.triple().to_owned();
                    let generation = expansion
                        .generation()
                        .triple(triple.clone())
                        .cargo_environment(toolchain.cargo_environment(&target)?);
                    Ok(TargetGeneration::new(triple, generation))
                })
                .collect()
        }
    }
}

pub fn run_java_generations(
    config: &Config,
    output: Option<PathBuf>,
    artifact_name: &str,
    generations: impl IntoIterator<Item = TargetGeneration>,
    deny_skipped: bool,
) -> Result<()> {
    let plan = JavaPlan::resolve(config, output)?;
    write_java(config, &plan, artifact_name, generations, deny_skipped)
}

fn write_java(
    config: &Config,
    plan: &JavaPlan,
    artifact_name: &str,
    generations: impl IntoIterator<Item = TargetGeneration>,
    deny_skipped: bool,
) -> Result<()> {
    let bindgen_target = Target::Java;
    let target_name = bindgen_target.name();
    let libraries = NativeLibraries::from_artifact(artifact_name)
        .map_err(|error| generation_error(target_name, GenerationError::Render(error)))?;
    let desktop_loader = match plan.platform().uses_desktop_loader() {
        true => JavaDesktopLoader::Bundled,
        false => JavaDesktopLoader::None,
    };
    let output = render_consistent_target_generations(
        target_name,
        "Java Binding IR",
        generations,
        |generation| {
            generation
                .coverage_mode(CoverageMode::Partial)
                .java_package(config.java_package())
                .java_file(config.java_module_name())
                .java_android_library(libraries.android().as_str())
                .java_desktop_jni_library(libraries.desktop_jni().as_str())
                .java_desktop_fallback_library(libraries.desktop_fallback().as_str())
                .java_desktop_loader(desktop_loader)
                .java_version(plan.version())
                .java_c_header(PathBuf::from("jni").join(format!("{artifact_name}.h")))
                .render(bindgen_target)
        },
    )?;
    print_coverage(target_name, &output, deny_skipped)?;
    JavaOutput::new(plan.output(), &config.java_package())?.write(output)
}

fn generate_swift(config: &Config, options: &GenerateOptions) -> Result<()> {
    let target = Target::Swift;
    let target_name = target.name();

    if !config.is_enabled(target) {
        return Err(CliError::CommandFailed {
            command: "targets.apple.enabled = false".to_string(),
            status: None,
        });
    }

    let expansion = BindingExpansion::resolve(
        config,
        &generation_cargo_args(config, Some(TargetSection::Apple), options),
    )?;
    let output_directory = swift_output_directory(config, options);
    let ffi_module = config
        .apple_swift_ffi_module_name()
        .map(str::to_string)
        .unwrap_or_else(|| format!("{}FFI", config.xcframework_name()));

    expansion
        .generation()
        .swift_ffi_module(ffi_module)
        .swift_file(config.swift_bindings_file_stem())
        .swift_custom_mappings(config.apple_swift_custom_mappings())
        .render(target)
        .map_err(|error| generation_error(target_name, error))
        .and_then(|output| {
            print_coverage(target_name, &output, options.deny_skipped)?;
            Generation::write_output(output, &output_directory)
                .map(drop)
                .map_err(|error| generation_error(target_name, error))
        })
}

fn swift_output_directory(config: &Config, options: &GenerateOptions) -> PathBuf {
    options.output.clone().unwrap_or_else(|| {
        let output = config.apple_swift_output();
        match config.apple_spm_layout() {
            SpmLayout::Split => output.join("BoltFFI"),
            SpmLayout::Bundled | SpmLayout::FfiOnly => output,
        }
    })
}

fn generate_csharp(config: &Config, options: &GenerateOptions) -> Result<()> {
    if !config.is_csharp_enabled() {
        return Err(CliError::CommandFailed {
            command: "targets.csharp.enabled = false".to_string(),
            status: None,
        });
    }

    let expansion = BindingExpansion::resolve(
        config,
        &generation_cargo_args(config, Some(TargetSection::CSharp), options),
    )?;
    let output_directory = options
        .output
        .clone()
        .unwrap_or_else(|| config.csharp_output());

    expansion
        .generation()
        .coverage_mode(CoverageMode::Partial)
        .csharp_namespace(config.csharp_namespace().map(str::to_owned))
        .csharp_module_class(config.csharp_module_class().map(str::to_owned))
        .csharp_native_library(expansion.artifact_name())
        .render(Target::CSharp)
        .map_err(|error| generation_error(Target::CSharp.name(), error))
        .and_then(|output| {
            print_coverage(Target::CSharp.name(), &output, options.deny_skipped)?;
            Generation::write_output(output, &output_directory)
                .map(drop)
                .map_err(|error| generation_error(Target::CSharp.name(), error))
        })
}

fn generate_python(config: &Config, options: &GenerateOptions) -> Result<()> {
    if !config.is_python_enabled() {
        return Err(CliError::CommandFailed {
            command: "targets.python.enabled = false".to_string(),
            status: None,
        });
    }

    let expansion = BindingExpansion::resolve(
        config,
        &generation_cargo_args(config, Some(TargetSection::Python), options),
    )?;
    let output_directory = options
        .output
        .clone()
        .unwrap_or_else(|| config.python_output());

    write_python(
        config,
        output_directory,
        expansion.manifest_path(),
        expansion.artifact_name().to_string(),
        expansion.cargo_args().clone().into_vec(),
        expansion.toolchain_selector().map(str::to_owned),
        options.deny_skipped,
    )
}

fn generate_c(config: &Config, options: &GenerateOptions) -> Result<()> {
    if !config.is_c_enabled() {
        return Err(CliError::CommandFailed {
            command: "targets.c.enabled = false".to_string(),
            status: None,
        });
    }

    if !config.should_process(Target::C, options.experimental) {
        return Err(CliError::CommandFailed {
            command: format!(
                "{} is experimental, use --experimental flag or add \"{}\" to [experimental]",
                Target::C.name(),
                Target::C.name()
            ),
            status: None,
        });
    }

    let expansion = BindingExpansion::resolve(
        config,
        &generation_cargo_args(config, Some(TargetSection::C), options),
    )?;
    let output_directory = options.output.clone().unwrap_or_else(|| config.c_output());

    expansion
        .generation()
        .coverage_mode(CoverageMode::Partial)
        .render(Target::C)
        .map_err(|error| generation_error(Target::C.name(), error))
        .and_then(|output| {
            print_coverage(Target::C.name(), &output, options.deny_skipped)?;
            Generation::write_output(output, &output_directory)
                .map(drop)
                .map_err(|error| generation_error(Target::C.name(), error))
        })
}

fn generate_ruby(config: &Config, options: &GenerateOptions) -> Result<()> {
    let target = Target::Ruby;
    if !config.is_ruby_enabled() {
        return Err(CliError::CommandFailed {
            command: "targets.ruby.enabled = false".to_string(),
            status: None,
        });
    }

    if !config.should_process(target, options.experimental) {
        return Err(CliError::CommandFailed {
            command: format!(
                "{} is experimental, use --experimental flag or add \"{}\" to [experimental]",
                target.name(),
                target.name()
            ),
            status: None,
        });
    }

    let expansion = BindingExpansion::resolve(
        config,
        &generation_cargo_args(config, Some(TargetSection::Ruby), options),
    )?;
    let output_directory = options
        .output
        .clone()
        .unwrap_or_else(|| config.ruby_output());
    render_ruby(config, &expansion, &output_directory, options.deny_skipped)
}

/// Writes the Ruby gem sources for one binding expansion.
///
/// `pack ruby` passes the expansion that it copies the crate source for.
/// `extconf.rb` builds that crate with the feature arguments of the
/// generation build, so the extension calls only functions that the static
/// library exports. Ruby resolves a missing function only at its first call,
/// which crashes.
pub(crate) fn render_ruby(
    config: &Config,
    expansion: &BindingExpansion,
    output_directory: &Path,
    deny_skipped: bool,
) -> Result<()> {
    let target = Target::Ruby;
    let ruby = &config.targets.ruby;
    let host = RubyCExtHost::new()
        .native_library(expansion.artifact_name())
        .cargo_feature_arguments(ruby_feature_arguments(expansion.cargo_args()))
        .cargo_toolchain(expansion.toolchain_selector())
        .gem_name(config.ruby_gem_name())
        .and_then(|host| host.module_name(ruby.module_name.as_deref()))
        .map_err(|error| generation_error(target.name(), GenerationError::Render(error)))?;
    let extension_directory = PathBuf::from(extension_directory(config.ruby_gem_name()));
    expansion
        .generation()
        .coverage_mode(CoverageMode::Partial)
        .ruby_host(host)
        .render(target)
        .map_err(|error| generation_error(target.name(), error))
        .and_then(|output| {
            print_coverage(target.name(), &output, deny_skipped)?;
            write_ruby_output(
                output,
                output_directory,
                &extension_directory,
                expansion.manifest_path().parent(),
            )
        })
}

/// The line that marks a Ruby gem file that BoltFFI still owns.
const RUBY_GENERATED_MARKER: &str = "# Generated by BoltFFI. Do not edit.";

/// Writes the files of a Ruby generation.
///
/// BoltFFI owns the extension directory. The write first deletes it, so no
/// file from an earlier pack stays in the gem. The gemspec and the `lib/`
/// entry file are starters. BoltFFI writes a starter only when it is missing.
/// After that, the gem author owns it. BoltFFI also replaces a starter from
/// BoltFFI 0.32. The file list of that gemspec leaves out the crate source,
/// and the gemspec sets `spec.platform`. A gem from that gemspec fails at
/// install. Such a file has the [`RUBY_GENERATED_MARKER`] line in its header.
fn write_ruby_output(
    output: GeneratedOutput,
    output_directory: &Path,
    extension_directory: &Path,
    crate_root: Option<&Path>,
) -> Result<()> {
    let extension_path = output_directory.join(extension_directory);
    if extension_path.join("Cargo.toml").exists()
        || crate_root
            .and_then(|root| root.canonicalize().ok())
            .zip(extension_path.canonicalize().ok())
            .is_some_and(|(root, extension)| root.starts_with(&extension))
    {
        return Err(CliError::CommandFailed {
            command: format!(
                "the Ruby extension directory {} contains a Rust crate; set targets.ruby.output to another directory",
                extension_path.display()
            ),
            status: None,
        });
    }
    let (files, diagnostics, coverage) = output.into_parts();
    let mut written = Vec::new();
    for file in files {
        let path = file.path().as_path();
        if path.starts_with(extension_directory)
            || writes_ruby_starter(&output_directory.join(path))?
        {
            written.push(file);
        }
    }
    remove_stale_generated_path(extension_path)?;
    Generation::write_output(
        GeneratedOutput::new(written, diagnostics).with_coverage(coverage),
        output_directory,
    )
    .map(drop)
    .map_err(|error| generation_error(Target::Ruby.name(), error))
}

/// Whether a Ruby generation writes the starter file at `path`.
///
/// The generation writes a missing starter. It also replaces a starter from
/// BoltFFI 0.32, which has the [`RUBY_GENERATED_MARKER`] line in its header.
fn writes_ruby_starter(path: &Path) -> Result<bool> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(true),
        Err(source) => {
            return Err(CliError::ReadFailed {
                path: path.to_path_buf(),
                source,
            });
        }
    };
    let generated = String::from_utf8_lossy(&bytes)
        .lines()
        .take(3)
        .any(|line| line == RUBY_GENERATED_MARKER);
    if generated {
        eprintln!(
            "warning: replacing {}, which BoltFFI 0.32 generated",
            path.display()
        );
    }
    Ok(generated)
}

/// The Cargo feature arguments in `arguments`, each in one word.
///
/// `extconf.rb` builds the copied crate outside the original package
/// selection, so it keeps only `--features`, `-F`, `--no-default-features`,
/// and `--all-features`.
fn ruby_feature_arguments(arguments: &LibraryCargoArgs) -> Vec<String> {
    let mut arguments = arguments.iter();
    let mut feature_arguments = Vec::new();
    while let Some(argument) = arguments.next() {
        let features = match argument.as_str() {
            "--no-default-features" | "--all-features" => {
                feature_arguments.push(argument.clone());
                continue;
            }
            "--features" | "-F" => arguments.next().map(String::as_str),
            _ => argument
                .strip_prefix("--features=")
                .or_else(|| argument.strip_prefix("-F="))
                .or_else(|| argument.strip_prefix("-F")),
        };
        if let Some(features) = features {
            feature_arguments.push(format!("--features={features}"));
        }
    }
    feature_arguments
}

fn generate_kotlin(config: &Config, options: &GenerateOptions) -> Result<()> {
    let target = Target::Kotlin;
    let target_name = target.name();

    if !config.is_enabled(target) {
        return Err(CliError::CommandFailed {
            command: "targets.android.enabled = false".to_string(),
            status: None,
        });
    }

    let expansion = BindingExpansion::resolve(
        config,
        &generation_cargo_args(config, Some(TargetSection::Android), options),
    )?;
    let output_directory = options
        .output
        .clone()
        .unwrap_or_else(|| config.android_kotlin_output());
    let output = render_kotlin_generation(config, expansion.generation())
        .map_err(|error| generation_error(target_name, error))?;
    print_coverage(target_name, &output, options.deny_skipped)?;
    Generation::write_output(output, &output_directory)
        .map(drop)
        .map_err(|error| generation_error(target_name, error))
}

pub fn run_kotlin_generations(
    config: &Config,
    output: Option<PathBuf>,
    generations: impl IntoIterator<Item = TargetGeneration>,
    deny_skipped: bool,
) -> Result<()> {
    let target = Target::Kotlin;
    let target_name = target.name();

    if !config.is_enabled(target) {
        return Err(CliError::CommandFailed {
            command: "targets.android.enabled = false".to_string(),
            status: None,
        });
    }

    let output_directory = output.unwrap_or_else(|| config.android_kotlin_output());
    let generated = render_consistent_target_generations(
        target_name,
        "Kotlin Binding IR",
        generations,
        |generation| render_kotlin_generation(config, generation),
    )?;
    print_coverage(target_name, &generated, deny_skipped)?;
    Generation::write_output(generated, &output_directory)
        .map(drop)
        .map_err(|error| generation_error(target_name, error))
}

fn render_kotlin_generation(
    config: &Config,
    generation: Generation,
) -> std::result::Result<GeneratedOutput, GenerationError> {
    let libraries =
        NativeLibraries::from_artifact(config.resolved_android_kotlin_desktop_library_name())
            .map_err(GenerationError::Render)?;
    let android_library = LibraryName::parse(config.resolved_android_kotlin_library_name())
        .map_err(GenerationError::Render)?;

    generation
        .coverage_mode(CoverageMode::Partial)
        .kotlin_package(config.android_kotlin_package())
        .kotlin_file(config.android_kotlin_module_name())
        .kotlin_api_style(kotlin_api_style(config.android_kotlin_api_style()))
        .kotlin_factory_style(kotlin_factory_style(config.android_kotlin_factory_style()))
        .kotlin_custom_mappings(config.android_kotlin_custom_mappings())
        .kotlin_android_library(android_library.as_str())
        .kotlin_desktop_jni_library(libraries.desktop_jni().as_str())
        .kotlin_desktop_fallback_library(libraries.desktop_fallback().as_str())
        .kotlin_desktop_loader(kotlin_desktop_loader(
            config.android_kotlin_desktop_loader(),
        ))
        .kotlin_c_header(PathBuf::from("jni").join(format!("{}.h", config.library_name())))
        .render(Target::Kotlin)
}

fn generate_kmp(config: &Config, options: &GenerateOptions) -> Result<()> {
    if !config.is_kotlin_multiplatform_enabled() {
        return Err(CliError::CommandFailed {
            command: "targets.kotlin_multiplatform.enabled = false".to_string(),
            status: None,
        });
    }

    if !config.should_process(Target::KotlinMultiplatform, options.experimental) {
        return Err(CliError::CommandFailed {
            command: format!(
                "{} is experimental, use --experimental flag or add \"{}\" to [experimental]",
                Target::KotlinMultiplatform.name(),
                Target::KotlinMultiplatform.name()
            ),
            status: None,
        });
    }

    let cargo_args =
        generation_cargo_args(config, Some(TargetSection::KotlinMultiplatform), options);
    let cargo = Cargo::current(&cargo_args)?;
    let metadata = cargo.metadata()?;
    let cargo_manifest_path = cargo.manifest_path()?;
    let package_selector =
        cargo.effective_package_selector(config, &metadata, &cargo_manifest_path);
    let package = metadata.find_package(&cargo_manifest_path, package_selector.as_deref())?;
    let library_target =
        package.resolve_library_target(&config.crate_artifact_name(), &cargo_manifest_path)?;
    let output_directory = options
        .output
        .clone()
        .unwrap_or_else(|| config.kotlin_multiplatform_output());

    write_kmp(
        config,
        output_directory,
        package.manifest_path.clone(),
        library_target.name.clone(),
        cargo.probe_command_arguments(),
        cargo.toolchain_selector().map(str::to_owned),
        options.deny_skipped,
    )
}

fn kotlin_desktop_loader(loader: KotlinDesktopLoader) -> BackendKotlinDesktopLoader {
    match loader {
        KotlinDesktopLoader::Bundled => BackendKotlinDesktopLoader::Bundled,
        KotlinDesktopLoader::System => BackendKotlinDesktopLoader::System,
        KotlinDesktopLoader::None => BackendKotlinDesktopLoader::None,
    }
}

fn kotlin_api_style(style: KotlinApiStyle) -> BackendKotlinApiStyle {
    match style {
        KotlinApiStyle::TopLevel => BackendKotlinApiStyle::TopLevel,
        KotlinApiStyle::ModuleObject => BackendKotlinApiStyle::ModuleObject,
    }
}

fn kotlin_factory_style(style: KotlinFactoryStyle) -> BackendKotlinFactoryStyle {
    match style {
        KotlinFactoryStyle::Constructors => BackendKotlinFactoryStyle::Constructors,
        KotlinFactoryStyle::CompanionMethods => BackendKotlinFactoryStyle::CompanionMethods,
    }
}

pub fn run_python_generation(
    config: &Config,
    output: Option<PathBuf>,
    manifest_path: PathBuf,
    artifact_name: String,
    cargo_args: Vec<String>,
    toolchain_selector: Option<String>,
    deny_skipped: bool,
) -> Result<()> {
    if !config.is_python_enabled() {
        return Err(CliError::CommandFailed {
            command: "targets.python.enabled = false".to_string(),
            status: None,
        });
    }

    let output_directory = output.unwrap_or_else(|| config.python_output());

    write_python(
        config,
        output_directory,
        manifest_path,
        artifact_name,
        cargo_args,
        toolchain_selector,
        deny_skipped,
    )
}

pub fn run_csharp_generation(
    config: &Config,
    output: Option<PathBuf>,
    manifest_path: PathBuf,
    artifact_name: String,
    cargo_args: Vec<String>,
    toolchain_selector: Option<String>,
    deny_skipped: bool,
) -> Result<()> {
    if !config.is_csharp_enabled() {
        return Err(CliError::CommandFailed {
            command: "targets.csharp.enabled = false".to_string(),
            status: None,
        });
    }
    let output_directory = output.unwrap_or_else(|| config.csharp_output());
    let generation = Generation::new(manifest_path)
        .cargo_args(cargo_args)
        .cargo_toolchain_selector(toolchain_selector);
    let output = render_csharp_generation(config, &artifact_name, generation)
        .map_err(|error| generation_error(Target::CSharp.name(), error))?;
    print_coverage(Target::CSharp.name(), &output, deny_skipped)?;
    Generation::write_output(output, &output_directory)
        .map(drop)
        .map_err(|error| generation_error(Target::CSharp.name(), error))
}

pub fn run_csharp_generations(
    config: &Config,
    output: Option<PathBuf>,
    artifact_name: &str,
    generations: impl IntoIterator<Item = TargetGeneration>,
    deny_skipped: bool,
) -> Result<()> {
    if !config.is_csharp_enabled() {
        return Err(CliError::CommandFailed {
            command: "targets.csharp.enabled = false".to_string(),
            status: None,
        });
    }
    let output_directory = output.unwrap_or_else(|| config.csharp_output());
    let generated = render_consistent_target_generations(
        Target::CSharp.name(),
        "C# Binding IR",
        generations,
        |generation| render_csharp_generation(config, artifact_name, generation),
    )?;
    print_coverage(Target::CSharp.name(), &generated, deny_skipped)?;
    Generation::write_output(generated, &output_directory)
        .map(drop)
        .map_err(|error| generation_error(Target::CSharp.name(), error))
}

fn render_csharp_generation(
    config: &Config,
    artifact_name: &str,
    generation: Generation,
) -> std::result::Result<GeneratedOutput, GenerationError> {
    generation
        .coverage_mode(CoverageMode::Partial)
        .csharp_namespace(config.csharp_namespace().map(str::to_owned))
        .csharp_module_class(config.csharp_module_class().map(str::to_owned))
        .csharp_native_library(artifact_name)
        .render(Target::CSharp)
}

pub fn run_kmp_generation(
    config: &Config,
    output: Option<PathBuf>,
    manifest_path: PathBuf,
    artifact_name: String,
    cargo_args: Vec<String>,
    toolchain_selector: Option<String>,
    deny_skipped: bool,
) -> Result<()> {
    if !config.is_kotlin_multiplatform_enabled() {
        return Err(CliError::CommandFailed {
            command: "targets.kotlin_multiplatform.enabled = false".to_string(),
            status: None,
        });
    }

    let output_directory = output.unwrap_or_else(|| config.kotlin_multiplatform_output());

    write_kmp(
        config,
        output_directory,
        manifest_path,
        artifact_name,
        cargo_args,
        toolchain_selector,
        deny_skipped,
    )
}

pub fn run_c_header_generation(
    output_directory: PathBuf,
    manifest_path: PathBuf,
    header_name: String,
    cargo_args: Vec<String>,
    toolchain_selector: Option<String>,
) -> Result<()> {
    Generation::new(manifest_path)
        .cargo_args(cargo_args)
        .cargo_toolchain_selector(toolchain_selector)
        .render_c_header(format!("{header_name}.h"))
        .and_then(|output| Generation::write_output(output, &output_directory))
        .map(drop)
        .map_err(|error| generation_error("c header", error))
}

pub fn run_c_header_generations(
    output_directory: PathBuf,
    header_name: String,
    generations: impl IntoIterator<Item = TargetGeneration>,
) -> Result<()> {
    let header_file = format!("{header_name}.h");
    let generated = render_consistent_target_generations(
        "c header",
        "C header Binding IR",
        generations,
        |generation| generation.render_c_header(header_file.clone()),
    )?;
    Generation::write_output(generated, &output_directory)
        .map(drop)
        .map_err(|error| generation_error("c header", error))
}

fn write_python(
    config: &Config,
    output_directory: PathBuf,
    manifest_path: PathBuf,
    artifact_name: String,
    cargo_args: Vec<String>,
    toolchain_selector: Option<String>,
    deny_skipped: bool,
) -> Result<()> {
    Generation::new(manifest_path)
        .cargo_args(cargo_args)
        .cargo_toolchain_selector(toolchain_selector)
        .coverage_mode(CoverageMode::Partial)
        .python_module_name(config.python_module_name())
        .python_distribution_name(config.package.name.clone())
        .python_package_version(config.package_version())
        .python_native_library(artifact_name)
        .render(Target::Python)
        .map_err(|error| generation_error("python", error))
        .and_then(|output| {
            print_coverage("python", &output, deny_skipped)?;
            Generation::write_output(output, &output_directory)
                .map(drop)
                .map_err(|error| generation_error("python", error))
        })
}

fn write_kmp(
    config: &Config,
    output_directory: PathBuf,
    manifest_path: PathBuf,
    artifact_name: String,
    cargo_args: Vec<String>,
    toolchain_selector: Option<String>,
    deny_skipped: bool,
) -> Result<()> {
    let support_mode = if config.kotlin_multiplatform_preview_prune_unsupported() {
        eprintln!(
            "warning: KMP preview pruning is enabled; unsupported APIs will be omitted and recorded in {}",
            output_directory.join(KMP_SUPPORT_REPORT_FILE).display()
        );
        KmpSupportMode::PreviewPruneUnsupported
    } else {
        KmpSupportMode::Strict
    };
    let coverage = match support_mode {
        KmpSupportMode::Strict => CoverageMode::Complete,
        KmpSupportMode::PreviewPruneUnsupported => CoverageMode::Partial,
        _ => CoverageMode::Complete,
    };

    let module_name = config.kotlin_multiplatform_module_name();
    let desktop_libraries =
        NativeLibraries::from_artifact(config.resolved_android_kotlin_desktop_library_name())
            .map_err(|error| generation_error("kmp", GenerationError::Render(error)))?;
    let android_library = LibraryName::parse(config.resolved_android_kotlin_library_name())
        .map_err(|error| generation_error("kmp", GenerationError::Render(error)))?;
    let fallback_library = NativeLibraries::from_artifact(&artifact_name)
        .map_err(|error| generation_error("kmp", GenerationError::Render(error)))?;
    let output = Generation::new(manifest_path)
        .cargo_args(cargo_args)
        .cargo_toolchain_selector(toolchain_selector)
        .coverage_mode(coverage)
        .kmp_package_name(config.kotlin_multiplatform_package())
        .kmp_module_name(module_name.clone())
        .kmp_min_sdk(config.android_min_sdk())
        .kmp_android_library(android_library.as_str())
        .kmp_desktop_jni_library(desktop_libraries.desktop_jni().as_str())
        .kmp_desktop_fallback_library(fallback_library.desktop_fallback().as_str())
        .kmp_desktop_loader(BackendKotlinDesktopLoader::Bundled)
        .kmp_support_mode(support_mode)
        .render(Target::KotlinMultiplatform)
        .map_err(|error| generation_error("kmp", error))?;

    print_coverage("kmp", &output, deny_skipped)?;

    write_kmp_output(output, &output_directory)
}

fn write_kmp_output(output: GeneratedOutput, output_directory: &Path) -> Result<()> {
    prepare_kmp_output_directory(output_directory)?;
    Generation::write_output(output, output_directory)
        .map(drop)
        .map_err(|error| generation_error("kmp", error))
}

fn prepare_kmp_output_directory(output_directory: &Path) -> Result<()> {
    fs::create_dir_all(output_directory).map_err(|source| CliError::CreateDirectoryFailed {
        path: output_directory.to_path_buf(),
        source,
    })?;
    remove_stale_kmp_generated_paths(output_directory)
}

fn remove_stale_kmp_generated_paths(output_directory: &Path) -> Result<()> {
    KMP_MANAGED_GENERATED_PATHS
        .iter()
        .map(|relative_path| output_directory.join(relative_path))
        .try_for_each(remove_stale_generated_path)
}

fn remove_stale_generated_path(path: PathBuf) -> Result<()> {
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(source) => {
            return Err(CliError::ReadFailed { path, source });
        }
    };

    if metadata.is_dir() {
        fs::remove_dir_all(&path).map_err(|source| CliError::WriteFailed { path, source })
    } else {
        fs::remove_file(&path).map_err(|source| CliError::WriteFailed { path, source })
    }
}

pub fn print_coverage(target: &str, output: &GeneratedOutput, deny: bool) -> Result<()> {
    let unsupported = output.coverage().unsupported();
    if unsupported.is_empty() {
        return Ok(());
    }

    eprintln!("{target} generation skipped unsupported declarations");
    eprintln!("{:<12} {:<48} reason", "kind", "name");
    unsupported.iter().for_each(|item| {
        eprintln!(
            "{:<12} {:<48} {}",
            item.declaration().kind(),
            item.declaration().name(),
            item.reason()
        );
    });

    if !deny {
        return Ok(());
    }
    Err(CliError::CommandFailed {
        command: format!(
            "generate {target}: {} declaration(s) skipped",
            unsupported.len()
        ),
        status: None,
    })
}

fn generation_error(target: &str, error: GenerationError) -> CliError {
    CliError::CommandFailed {
        command: format!("generate {target}: {error}"),
        status: None,
    }
}

fn target_generation_error(target: &str, build_target: &str, error: GenerationError) -> CliError {
    CliError::CommandFailed {
        command: format!("generate {target} for {build_target}: {error}"),
        status: None,
    }
}

fn target_label(target: &GenerateTarget) -> &'static str {
    match target {
        GenerateTarget::Swift => "swift",
        GenerateTarget::Kotlin => Target::Kotlin.name(),
        GenerateTarget::KotlinMultiplatform => "kmp",
        GenerateTarget::Java => "java",
        GenerateTarget::Header => "header",
        GenerateTarget::Typescript => "typescript",
        GenerateTarget::Dart => "dart",
        GenerateTarget::DartWeb => "dart_web",
        GenerateTarget::Python => "python",
        GenerateTarget::CSharp => "csharp",
        GenerateTarget::C => "c",
        GenerateTarget::Ruby => "ruby",
        GenerateTarget::All => "all",
    }
}

#[cfg(test)]
mod tests {
    use super::{
        GenerateOptions, GenerateTarget, cargo_args_with_release, generation_cargo_args,
        prepare_kmp_output_directory, render_consistent_target_generations, ruby_feature_arguments,
        run_c_header_generations, run_csharp_generations, run_generation, run_java_generations,
        run_kotlin_generations, write_kmp_output, write_ruby_output,
    };
    use crate::{
        cli::CliError,
        config::{Config, TargetSection},
    };
    use boltffi_backend::{FilePath, GeneratedFile, GeneratedOutput};
    use boltffi_bindgen::cargo::LibraryCargoArgs;
    use boltffi_bindgen::generate::Generation;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    use crate::commands::generate::java::TargetGeneration;

    fn parse_config(input: &str) -> Config {
        let parsed: Config = toml::from_str(input).expect("toml parse failed");
        parsed.validate().expect("config validation failed");
        parsed
    }

    fn unique_temp_dir(prefix: &str) -> PathBuf {
        let unique_suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system time before unix epoch")
            .as_nanos();

        std::env::temp_dir().join(format!("{prefix}-{unique_suffix}"))
    }

    fn demo_manifest_path() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../examples/demo/Cargo.toml")
    }

    /// `targets.dart_web.enabled = true` alone must not bypass the same
    /// experimental opt-in `GenerateTarget::All` and `pack dart-web` both
    /// require -- this must fail on the gate itself, before ever touching
    /// cargo, so a config with no real crate on disk is enough to prove it.
    #[test]
    fn generate_dart_web_requires_experimental_opt_in() {
        let config = parse_config(
            r#"
[package]
name = "demo"

[targets.dart_web]
enabled = true
"#,
        );

        let result = run_generation(
            &config,
            &GenerateOptions {
                target: GenerateTarget::DartWeb,
                output: None,
                experimental: false,
                cargo_args: Vec::new(),
                deny_skipped: false,
            },
        );

        assert!(result.is_err());
    }

    #[test]
    fn generation_cargo_args_put_target_args_between_config_and_cli_args() {
        let config = parse_config(
            r#"
[package]
name = "demo"

[cargo.command_args]
generate = ["--locked"]

[targets.android]
cargo_args = ["--features=kotlin"]
"#,
        );
        let options = GenerateOptions {
            target: GenerateTarget::Kotlin,
            output: None,
            experimental: false,
            cargo_args: vec!["--features=extra".to_string()],
            deny_skipped: false,
        };

        assert_eq!(
            generation_cargo_args(&config, Some(TargetSection::Android), &options),
            vec![
                "--locked".to_string(),
                "--features=kotlin".to_string(),
                "--features=extra".to_string(),
            ]
        );
        assert_eq!(
            generation_cargo_args(&config, None, &options),
            vec!["--locked".to_string(), "--features=extra".to_string()]
        );
    }

    #[test]
    fn kmp_prepare_output_removes_managed_paths_and_preserves_native_outputs() {
        let output_directory = unique_temp_dir("boltffi-ir-kmp-generated-cleanup-test");
        let stale_common = output_directory.join("src/commonMain/kotlin/com/old/Old.kt");
        let stale_jvm_c = output_directory.join("src/jvmMain/c/jni_glue.c");
        let stale_report = output_directory.join("boltffi-kmp-support.json");
        let native_resource = output_directory.join("src/jvmMain/resources/native/current/lib.so");
        let android_jnilib = output_directory.join("src/androidMain/jniLibs/arm64-v8a/libdemo.so");

        for path in [
            &stale_common,
            &stale_jvm_c,
            &stale_report,
            &native_resource,
            &android_jnilib,
        ] {
            fs::create_dir_all(path.parent().expect("test path has parent"))
                .expect("create test directory");
            fs::write(path, []).expect("write test file");
        }
        fs::write(output_directory.join("build.gradle.kts"), []).expect("write stale gradle file");

        prepare_kmp_output_directory(&output_directory).expect("cleanup should succeed");

        assert!(!stale_common.exists());
        assert!(!stale_jvm_c.exists());
        assert!(!stale_report.exists());
        assert!(!output_directory.join("build.gradle.kts").exists());
        assert!(native_resource.exists());
        assert!(android_jnilib.exists());

        fs::remove_dir_all(output_directory).expect("cleanup temp output");
    }

    #[test]
    fn kmp_write_output_cleans_managed_paths_before_writing_files() {
        let output_directory = unique_temp_dir("boltffi-ir-kmp-write-cleanup-test");
        let stale_common = output_directory.join("src/commonMain/kotlin/com/old/Old.kt");
        let new_common = output_directory.join("src/commonMain/kotlin/com/new/New.kt");
        let native_resource = output_directory.join("src/jvmMain/resources/native/current/lib.so");
        fs::create_dir_all(stale_common.parent().expect("test path has parent"))
            .expect("create stale common directory");
        fs::write(&stale_common, "stale").expect("write stale common");
        fs::create_dir_all(native_resource.parent().expect("test path has parent"))
            .expect("create native resource directory");
        fs::write(&native_resource, "native").expect("write native resource");

        let output = GeneratedOutput::new(
            vec![GeneratedFile::new(
                FilePath::new("src/commonMain/kotlin/com/new/New.kt").expect("valid file path"),
                "current",
            )],
            Vec::new(),
        );

        write_kmp_output(output, &output_directory).expect("write should clean and emit");

        assert!(!stale_common.exists());
        assert_eq!(
            fs::read_to_string(new_common).expect("read new common"),
            "current"
        );
        assert!(native_resource.exists());

        fs::remove_dir_all(output_directory).expect("cleanup temp output");
    }

    #[test]
    fn generation_accepts_kmp_target_before_cargo_probe() {
        let config = parse_config(
            r#"
[package]
name = "demo"
version = "0.1.0"

[targets.kotlin_multiplatform]
enabled = false
"#,
        );
        let error = run_generation(
            &config,
            &GenerateOptions {
                target: GenerateTarget::KotlinMultiplatform,
                output: None,
                experimental: false,
                cargo_args: Vec::new(),
                deny_skipped: false,
            },
        )
        .expect_err("disabled KMP generation should fail before cargo probing");

        assert!(matches!(
            error,
            CliError::CommandFailed { command, status: None }
                if command == "targets.kotlin_multiplatform.enabled = false"
        ));
    }

    #[test]
    fn generation_accepts_java_target_before_cargo_probe() {
        let config = parse_config(
            r#"
[package]
name = "demo"
version = "0.1.0"
"#,
        );
        let error = run_generation(
            &config,
            &GenerateOptions {
                target: GenerateTarget::Java,
                output: None,
                experimental: false,
                cargo_args: Vec::new(),
                deny_skipped: false,
            },
        )
        .expect_err("disabled Java generation should fail before cargo probing");

        assert!(matches!(
            error,
            CliError::CommandFailed { command, status: None }
                if command == "both targets.java.jvm.enabled and targets.java.android.enabled are false"
        ));
    }

    #[test]
    fn generation_accepts_typescript_target_before_cargo_probe() {
        let config = parse_config(
            r#"
[package]
name = "demo"

[targets.wasm]
enabled = false
"#,
        );
        let error = run_generation(
            &config,
            &GenerateOptions {
                target: GenerateTarget::Typescript,
                output: None,
                experimental: false,
                cargo_args: Vec::new(),
                deny_skipped: false,
            },
        )
        .expect_err("disabled TypeScript generation should fail before cargo probing");

        assert!(matches!(
            error,
            CliError::CommandFailed { command, status: None }
                if command == "targets.wasm.enabled = false"
        ));
    }

    #[test]
    fn java_generation_rejects_an_explicit_cargo_target_before_metadata_building() {
        let config = parse_config(
            r#"
[package]
name = "demo"

[targets.java.jvm]
enabled = true
host_targets = ["current"]
"#,
        );
        let error = run_generation(
            &config,
            &GenerateOptions {
                target: GenerateTarget::Java,
                output: None,
                experimental: false,
                cargo_args: vec![
                    "--target".to_string(),
                    "x86_64-unknown-linux-gnu".to_string(),
                ],
                deny_skipped: false,
            },
        )
        .expect_err("explicit Cargo target must not bypass the configured Java matrix");

        assert!(matches!(
            error,
            CliError::CommandFailed { command, status: None }
                if command == "generate java resolves desktop targets from targets.java.jvm.host_targets; remove cargo --target 'x86_64-unknown-linux-gnu'"
        ));
    }

    #[test]
    fn java_android_generation_rejects_an_explicit_cargo_target_before_ndk_discovery() {
        let config = parse_config(
            r#"
[package]
name = "demo"

[targets.java.android]
enabled = true
"#,
        );
        let error = run_generation(
            &config,
            &GenerateOptions {
                target: GenerateTarget::Java,
                output: None,
                experimental: false,
                cargo_args: vec![
                    "--target=aarch64-linux-android".to_string(),
                    "--offline".to_string(),
                ],
                deny_skipped: false,
            },
        )
        .expect_err("explicit Cargo target must not narrow the configured Android matrix");

        assert!(matches!(
            error,
            CliError::CommandFailed { command, status: None }
                if command == "generate java resolves Android targets from targets.android.architectures; remove cargo --target 'aarch64-linux-android'"
        ));
    }

    #[test]
    fn java_android_generation_uses_its_own_minimum_sdk() {
        let config = parse_config(
            r#"
[package]
name = "demo"

[targets.android]
min_sdk = 24

[targets.java.android]
enabled = true
min_sdk = 29
"#,
        );

        assert_eq!(config.android_min_sdk(), 24);
        assert_eq!(config.java_android_min_sdk(), 29);
    }

    #[test]
    fn java_matrix_errors_identify_the_exact_failed_target() {
        let output = unique_temp_dir("boltffi-java-target-error-test");
        let config = parse_config(
            r#"
[package]
name = "demo"

[targets.java.jvm]
enabled = true
host_targets = ["current"]
"#,
        );
        let target = "linux-x86_64 [x86_64-unknown-linux-gnu]";
        let error = run_java_generations(
            &config,
            Some(output),
            "demo",
            [TargetGeneration::new(
                target,
                Generation::new("missing-java-target/Cargo.toml"),
            )],
            false,
        )
        .expect_err("failed matrix generation must identify its build target");

        assert!(matches!(
            error,
            CliError::CommandFailed { command, status: None }
                if command.starts_with(&format!("generate java for {target}:"))
        ));
    }

    #[test]
    fn kmp_generation_requires_experimental_opt_in() {
        let config = parse_config(
            r#"
[package]
name = "demo"
version = "0.1.0"

[targets.kotlin_multiplatform]
enabled = true
"#,
        );
        let error = run_generation(
            &config,
            &GenerateOptions {
                target: GenerateTarget::KotlinMultiplatform,
                output: None,
                experimental: false,
                cargo_args: Vec::new(),
                deny_skipped: false,
            },
        )
        .expect_err("KMP generation should require experimental opt-in");

        assert!(matches!(
            error,
            CliError::CommandFailed { command, status: None }
                if command.contains("kotlin_multiplatform is experimental")
        ));
    }

    #[test]
    fn kmp_strict_generation_still_fails_closed_for_unsupported_surface() {
        let output_directory = unique_temp_dir("boltffi-ir-kmp-strict-unsupported-test");
        let config = parse_config(
            r#"
[package]
name = "demo"
version = "0.1.0"

[targets.kotlin_multiplatform]
enabled = true
package = "com.boltffi.demo"
"#,
        );

        let error = super::write_kmp(
            &config,
            output_directory.clone(),
            demo_manifest_path(),
            "demo".to_string(),
            Vec::new(),
            None,
            false,
        )
        .expect_err("production IR KMP must fail closed for unsupported declarations");

        assert!(
            matches!(
                &error,
                CliError::CommandFailed { command, status: None }
                    if command.contains("generate kmp: render bindings")
                        && command.contains("did not render every declaration")
            ),
            "{error:?}"
        );

        if output_directory.exists() {
            fs::remove_dir_all(output_directory).expect("cleanup generated output");
        }
    }

    #[test]
    fn ruby_output_replaces_boltffi_files_and_keeps_the_author_files() {
        let output = tempfile::tempdir().expect("create output directory");
        let root = output.path();
        fs::create_dir_all(root.join("ext/demo/crate")).expect("create extension directory");
        fs::create_dir_all(root.join("lib")).expect("create lib directory");
        for (path, contents) in [
            ("ext/demo/libdemo.a", "stale"),
            ("ext/demo/crate/Cargo.toml", "stale"),
            ("lib/demo.rb", "author"),
            (
                "demo.gemspec",
                "# frozen_string_literal: true\n\n# Generated by BoltFFI. Do not edit.\n",
            ),
        ] {
            fs::write(root.join(path), contents).expect("write earlier file");
        }
        let generated = |path: &str| {
            GeneratedFile::new(FilePath::new(path).expect("valid file path"), "generated")
        };
        let files = ["ext/demo/demo.c", "lib/demo.rb", "demo.gemspec"].map(generated);

        write_ruby_output(
            GeneratedOutput::new(files.into(), Vec::new()),
            root,
            Path::new("ext/demo"),
            None,
        )
        .expect("write Ruby output");

        assert!(!root.join("ext/demo/libdemo.a").exists());
        assert!(!root.join("ext/demo/crate").exists());
        for (path, contents) in [
            ("ext/demo/demo.c", "generated"),
            ("lib/demo.rb", "author"),
            ("demo.gemspec", "generated"),
        ] {
            assert_eq!(
                fs::read_to_string(root.join(path)).unwrap(),
                contents,
                "{path}"
            );
        }
    }

    #[test]
    fn ruby_output_refuses_to_delete_a_crate_in_the_extension_directory() {
        let output = tempfile::tempdir().expect("create output directory");
        let root = output.path();
        let crate_dir = root.join("ext/demo");
        fs::create_dir_all(crate_dir.join("src")).expect("create crate directory");
        fs::write(crate_dir.join("Cargo.toml"), "[package]\nname = \"demo\"\n")
            .expect("write Cargo.toml");
        fs::write(crate_dir.join("src/lib.rs"), "").expect("write lib.rs");
        let file = GeneratedFile::new(
            FilePath::new("ext/demo/demo.c").expect("valid file path"),
            "generated",
        );

        let error = write_ruby_output(
            GeneratedOutput::new(vec![file], Vec::new()),
            root,
            Path::new("ext/demo"),
            Some(&crate_dir),
        )
        .expect_err("refuses extension directory containing a crate");

        assert!(
            error.to_string().contains("contains a Rust crate"),
            "{error}"
        );
        assert!(crate_dir.join("Cargo.toml").is_file());
        assert!(crate_dir.join("src/lib.rs").is_file());
    }

    #[test]
    fn ruby_feature_arguments_keep_every_feature_form_and_drop_other_arguments() {
        let arguments = LibraryCargoArgs::parse(
            [
                "--package",
                "demo",
                "--features",
                "ffi,serde",
                "--features=async",
                "-F",
                "spaced",
                "-Fjoined",
                "-F=equals",
                "--no-default-features",
                "--frozen",
                "--profile",
                "dist",
                "--all-features",
            ]
            .map(str::to_owned),
        )
        .unwrap();

        assert_eq!(
            ruby_feature_arguments(&arguments),
            [
                "--features=ffi,serde",
                "--features=async",
                "--features=spaced",
                "--features=joined",
                "--features=equals",
                "--no-default-features",
                "--all-features",
            ]
        );
    }

    #[test]
    fn render_consistent_target_generations_accepts_identical_outputs() {
        let mut call_index = 0usize;
        let generations = [
            TargetGeneration::new("aarch64-apple-ios", Generation::new("Cargo.toml")),
            TargetGeneration::new("aarch64-apple-darwin", Generation::new("Cargo.toml")),
        ];

        let output = render_consistent_target_generations(
            "swift",
            "Swift Binding IR",
            generations,
            |_generation| {
                call_index += 1;
                Ok(GeneratedOutput::new(
                    vec![GeneratedFile::new(
                        FilePath::new("Demo.swift").expect("valid file path"),
                        "public func demo() {}",
                    )],
                    Vec::new(),
                ))
            },
        )
        .expect("identical target outputs should pass consistency check");

        assert_eq!(call_index, 2);
        assert_eq!(output.files().len(), 1);
        assert_eq!(output.files()[0].contents(), "public func demo() {}");
    }

    #[test]
    fn render_consistent_target_generations_reports_disagreeing_targets_and_files() {
        let mut call_index = 0usize;
        let generations = [
            TargetGeneration::new("aarch64-apple-ios", Generation::new("Cargo.toml")),
            TargetGeneration::new("aarch64-apple-darwin", Generation::new("Cargo.toml")),
        ];

        let error = render_consistent_target_generations(
            "swift",
            "Swift Binding IR",
            generations,
            |_generation| {
                call_index += 1;
                let contents = if call_index == 1 {
                    "public func iosOnly() {}"
                } else {
                    "public func macosOnly() {}"
                };
                Ok(GeneratedOutput::new(
                    vec![GeneratedFile::new(
                        FilePath::new("Demo.swift").expect("valid file path"),
                        contents,
                    )],
                    Vec::new(),
                ))
            },
        )
        .expect_err("disagreeing target outputs must fail consistency check");

        assert!(
            matches!(
                &error,
                CliError::CommandFailed { command, status: None }
                    if command.contains("target-specific Swift Binding IR outputs disagree between 'aarch64-apple-ios' and 'aarch64-apple-darwin'")
                        && command.contains("files=[Demo.swift]")
            ),
            "{error:?}"
        );
    }

    #[test]
    fn render_consistent_target_generations_requires_at_least_one_target() {
        let error = render_consistent_target_generations(
            "swift",
            "Swift Binding IR",
            std::iter::empty(),
            |_generation| unreachable!("empty target list must fail before rendering"),
        )
        .expect_err("empty target list must fail");

        assert!(matches!(
            error,
            CliError::CommandFailed { command, status: None }
                if command == "Swift Binding IR generation requires at least one Cargo build contract"
        ));
    }

    #[test]
    fn cargo_args_with_release_prepends_release_only_without_existing_profile() {
        assert_eq!(
            cargo_args_with_release(&["--features=ffi".to_string()], true),
            vec!["--release".to_string(), "--features=ffi".to_string()]
        );
        assert_eq!(
            cargo_args_with_release(&["--features=ffi".to_string()], false),
            vec!["--features=ffi".to_string()]
        );
        assert_eq!(
            cargo_args_with_release(&["--release".to_string()], true),
            vec!["--release".to_string()]
        );
        assert_eq!(
            cargo_args_with_release(&["-r".to_string()], true),
            vec!["-r".to_string()]
        );
        assert_eq!(
            cargo_args_with_release(&["--profile=dist".to_string()], true),
            vec!["--profile=dist".to_string()]
        );
        assert_eq!(
            cargo_args_with_release(&["--profile".to_string(), "dist".to_string()], true),
            vec!["--profile".to_string(), "dist".to_string()]
        );
    }

    #[test]
    fn kotlin_c_header_and_csharp_matrix_errors_identify_failed_target() {
        let output = unique_temp_dir("boltffi-matrix-target-error-test");
        let config = parse_config(
            r#"
[package]
name = "demo"

[targets.android]
enabled = true

[targets.csharp]
enabled = true
"#,
        );

        let kotlin_error = run_kotlin_generations(
            &config,
            Some(output.join("kotlin")),
            [TargetGeneration::new(
                "aarch64-linux-android",
                Generation::new("missing-kotlin-target/Cargo.toml"),
            )],
            false,
        )
        .expect_err("failed Kotlin matrix generation must identify its build target");
        assert!(
            matches!(
                &kotlin_error,
                CliError::CommandFailed { command, status: None }
                    if command.starts_with("generate kotlin for aarch64-linux-android:")
            ),
            "{kotlin_error:?}"
        );

        let header_error = run_c_header_generations(
            output.join("include"),
            "demo".to_string(),
            [TargetGeneration::new(
                "aarch64-linux-android",
                Generation::new("missing-header-target/Cargo.toml"),
            )],
        )
        .expect_err("failed C header matrix generation must identify its build target");
        assert!(
            matches!(
                &header_error,
                CliError::CommandFailed { command, status: None }
                    if command.starts_with("generate c header for aarch64-linux-android:")
            ),
            "{header_error:?}"
        );

        let csharp_error = run_csharp_generations(
            &config,
            Some(output.join("csharp")),
            "demo",
            [TargetGeneration::new(
                "linux-x64 [x86_64-unknown-linux-gnu]",
                Generation::new("missing-csharp-target/Cargo.toml"),
            )],
            false,
        )
        .expect_err("failed C# matrix generation must identify its build target");
        assert!(
            matches!(
                &csharp_error,
                CliError::CommandFailed { command, status: None }
                    if command.starts_with("generate csharp for linux-x64 [x86_64-unknown-linux-gnu]:")
            ),
            "{csharp_error:?}"
        );
    }
}
