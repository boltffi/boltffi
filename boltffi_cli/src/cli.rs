use std::{fmt, path::PathBuf};

use boltffi_bindgen::target::Target;
use clap::{Parser, Subcommand};

use crate::cargo::Cargo;
use crate::commands::build::{BuildCommandOptions, BuildPlatform};
use crate::commands::check::CheckOptions;
use crate::commands::doctor::{ConfigSummary, DoctorOptions};
use crate::commands::generate::{GenerateOptions, GenerateTarget, run_generate_with_output};
use crate::commands::init::InitOptions;
use crate::commands::pack::{
    PackAllOptions, PackAndroidOptions, PackAppleOptions, PackCOptions, PackCSharpOptions,
    PackCommand, PackDartOptions, PackDartWebOptions, PackExecutionOptions, PackJavaOptions,
    PackKmpOptions, PackPythonOptions, PackRubyOptions, PackWasmOptions,
    check_java_packaging_prereqs,
};
use crate::commands::verify::VerifyOptions;
use crate::commands::{run_build, run_check, run_doctor, run_init, run_pack, run_verify};
use crate::config::{Config, ConfigError, TargetSection};
use crate::pack::{PackError, resolve_build_cargo_args};
use crate::reporter;
use crate::target::Architecture;
use crate::toolchain::AndroidToolchainError;

#[derive(Parser)]
#[command(name = "boltffi")]
#[command(about = "BoltFFI - Rust FFI toolchain (Apple + Android + WASM)")]
#[command(
    after_help = "Examples:\n  boltffi init\n  boltffi check --apple\n  boltffi generate swift\n  boltffi generate kmp --experimental\n  boltffi build apple --release\n  boltffi build wasm --release\n  boltffi pack apple --layout bundled\n  boltffi pack wasm --release\n  boltffi pack csharp\n  boltffi --overlay boltffi.ci.toml pack android\n\nConfig:\n  boltffi reads ./boltffi.toml\n  Use --overlay PATH to load a merged overlay config on top of it\n  Settings live under [targets.apple.*], [targets.android.*], [targets.kotlin_multiplatform.*], [targets.wasm.*], [targets.java.*], [targets.dart.*], [targets.python.*], and [targets.csharp.*]\n"
)]
#[command(version)]
pub struct Cli {
    #[arg(short, long, action = clap::ArgAction::Count, global = true, help = "Increase verbosity (-v, -vv)")]
    pub verbose: u8,

    #[arg(short, long, global = true, help = "Suppress all output")]
    pub quiet: bool,

    #[arg(
        long = "cargo-arg",
        global = true,
        action = clap::ArgAction::Append,
        allow_hyphen_values = true,
        value_name = "ARG",
        help = "Pass an argument to cargo invocations (repeatable)"
    )]
    pub cargo_args: Vec<String>,

    #[arg(
        long,
        global = true,
        value_name = "PATH",
        help = "Optional overlay config file merged on top of the base config"
    )]
    pub overlay: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Subcommand)]
pub enum Commands {
    #[command(about = "Create boltffi.toml with sensible defaults")]
    Init {
        #[arg(long)]
        name: Option<String>,
    },

    #[command(
        about = "Check toolchain + required rust targets",
        long_about = "Check toolchain + required rust targets.\n\nIf no platform flags are provided, boltffi checks Apple, Android, and WASM.\n\nExamples:\n  boltffi check\n  boltffi check --apple\n  boltffi check --android\n  boltffi check --wasm\n  boltffi check --fix\n"
    )]
    Check {
        #[arg(long, help = "Install missing rust targets")]
        fix: bool,

        #[arg(long, help = "Check Apple (iOS/iOS-simulator) targets + Xcode tooling")]
        apple: bool,

        #[arg(long, help = "Check Android targets + NDK")]
        android: bool,

        #[arg(long, help = "Check WASM target")]
        wasm: bool,
    },

    #[command(
        about = "Print diagnostic environment info",
        long_about = "Print diagnostic environment info.\n\nExamples:\n  boltffi doctor\n  boltffi doctor --apple\n  boltffi doctor --android\n  boltffi doctor --wasm\n"
    )]
    Doctor {
        #[arg(long)]
        apple: bool,

        #[arg(long)]
        android: bool,

        #[arg(long)]
        wasm: bool,
    },

    #[command(
        about = "Generate bindings",
        long_about = "Generate bindings.\n\nExamples:\n  boltffi generate\n  boltffi generate swift\n  boltffi generate kotlin\n  boltffi generate kmp --experimental\n  boltffi generate python\n"
    )]
    Generate {
        #[arg(value_enum)]
        target: Option<GenerateTargetArg>,

        #[arg(
            short,
            long,
            help = "Override output directory (default comes from boltffi.toml)"
        )]
        output: Option<PathBuf>,

        #[arg(long, help = "Enable experimental targets/features")]
        experimental: bool,

        #[arg(
            long,
            help = "Fail instead of emitting a binding with declarations left out"
        )]
        deny_skipped: bool,
    },

    #[command(
        about = "Build rust libraries for targets",
        long_about = "Build rust libraries for targets.\n\nExamples:\n  boltffi build\n  boltffi build apple\n  boltffi build android --release\n  boltffi build wasm --release\n"
    )]
    Build {
        #[arg(value_enum)]
        platform: Option<BuildPlatformArg>,

        #[arg(long)]
        release: bool,
    },

    #[command(
        about = "Package platform artifacts (xcframework/SPM/jniLibs/KMP/npm/NuGet)",
        long_about = "Package platform artifacts.\n\nExamples:\n  boltffi pack apple\n  boltffi pack apple --layout bundled\n  boltffi pack android --release\n  boltffi pack kmp --experimental\n  boltffi pack wasm --release\n  boltffi pack python\n  boltffi pack csharp\n"
    )]
    Pack {
        #[arg(
            long,
            global = true,
            default_value = "true",
            default_missing_value = "true",
            num_args = 0..=1,
            action = clap::ArgAction::Set
        )]
        regenerate: bool,

        #[arg(
            long,
            global = true,
            help = "Fail instead of emitting a binding with declarations left out"
        )]
        deny_skipped: bool,

        #[command(subcommand)]
        target: PackTargetArg,
    },

    #[command(about = "Run check/build/generate/pack in order")]
    Release {
        #[arg(value_enum)]
        platform: Option<BuildPlatformArg>,
    },

    #[command(about = "Verify a generated binding file")]
    Verify {
        path: PathBuf,

        #[arg(long)]
        json: bool,
    },
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub(crate) enum GenerateTargetArg {
    #[value(help = "Generate Swift bindings")]
    Swift,
    #[value(help = "Generate Kotlin bindings + JNI glue")]
    Kotlin,
    #[value(
        alias = "kotlin-multiplatform",
        help = "Generate experimental Kotlin Multiplatform sources"
    )]
    Kmp,
    #[value(help = "Generate Java bindings + JNI glue")]
    Java,
    #[value(help = "Generate TypeScript bindings for WASM")]
    Typescript,
    #[value(help = "Generate experimental Dart bindings")]
    Dart,
    #[value(
        alias = "dart-web",
        help = "Generate experimental Dart-for-web (dart:js_interop) bindings"
    )]
    DartWeb,
    #[value(help = "Generate Python bindings")]
    Python,
    #[value(help = "Generate C# bindings")]
    Csharp,
    #[value(help = "Generate experimental C bindings (sync surface)")]
    C,
    #[value(help = "Generate experimental Ruby bindings (C extension)")]
    Ruby,
    #[value(help = "Generate all bindings")]
    All,
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub(crate) enum BuildPlatformArg {
    #[value(help = "Build Apple targets (iOS + iOS-simulator, and macOS if enabled)")]
    Apple,
    #[value(help = "Build Android targets")]
    Android,
    #[value(help = "Build wasm target")]
    Wasm,
    #[value(help = "Build dart target")]
    Dart,
    #[value(help = "Build all configured targets")]
    All,
}

#[derive(Subcommand)]
pub(crate) enum PackTargetArg {
    #[command(about = "Package all enabled targets")]
    All {
        #[arg(long)]
        release: bool,

        #[arg(long)]
        no_build: bool,

        #[arg(long, help = "Include experimental targets/features")]
        experimental: bool,

        #[arg(
            long = "python",
            action = clap::ArgAction::Append,
            value_name = "PYTHON",
            help = "Python interpreter executable or path for Python packaging (repeatable)"
        )]
        python_interpreters: Vec<String>,
    },

    #[command(
        about = "Build + package Apple artifacts",
        long_about = "Build + package Apple artifacts.\n\nOutputs:\n  - xcframework: {targets.apple.xcframework.output}/{Name}.xcframework\n  - SwiftPM:      {targets.apple.spm.output}/Package.swift\n\nLayout:\n  bundled  -> one package with wrapper target\n  ffi-only -> standalone FFI package with Swift target\n  split    -> binary-only package (Swift bindings generated to targets.apple.swift.output)\n"
    )]
    Apple {
        #[arg(long)]
        release: bool,

        #[arg(long)]
        version: Option<String>,

        #[arg(long)]
        no_build: bool,

        #[arg(long)]
        spm_only: bool,

        #[arg(long)]
        xcframework_only: bool,

        #[arg(long, value_enum)]
        layout: Option<PackLayoutArg>,
    },

    #[command(
        about = "Build + package Android artifacts",
        long_about = "Build + package Android artifacts.\n\nOutputs:\n  - Kotlin/JNI:             {targets.android.kotlin.output}\n  - jniLibs:                {targets.android.pack.output}, unless --desktop-only; with --architecture only the selected ABIs are relinked and the other configured ones are kept\n  - Kotlin desktop natives: {targets.android.kotlin.desktop_pack.output}, defaults to {targets.android.output}/desktopJniLibs, unless --skip-desktop\n  - Debug symbols:          {targets.android.debug_symbols.output}/<crate>.android.symbols.zip, or one <crate>.android.<abi>.symbols.zip per ABI when --architecture packs only some of the configured ABIs\n\nDesktop JVM apps need desktop JNI libraries on their resource path. Enable targets.android.kotlin.desktop_pack.enabled with the bundled desktop loader, then set targets.android.kotlin.desktop_pack.output to the app's JVM resource directory or add desktopJniLibs to that resource path.\n"
    )]
    Android {
        #[arg(long)]
        release: bool,

        #[arg(long)]
        no_build: bool,

        #[arg(
            long = "architecture",
            value_name = "ARCH",
            help = "Build only this architecture, repeatable; defaults to every configured one"
        )]
        architectures: Vec<Architecture>,

        #[arg(
            long,
            conflicts_with = "desktop_only",
            help = "Skip the Kotlin desktop natives, whatever the configuration says"
        )]
        skip_desktop: bool,

        #[arg(
            long,
            conflicts_with = "architectures",
            help = "Build only the Kotlin desktop natives, leaving the Android architectures alone"
        )]
        desktop_only: bool,

        #[arg(long, help = "Enable experimental targets/features")]
        experimental: bool,
    },

    #[command(
        alias = "kotlin-multiplatform",
        about = "Build + package Kotlin Multiplatform native resources",
        long_about = "Build + package Kotlin Multiplatform native resources.\n\nOutputs:\n  - KMP project:           {targets.kotlin_multiplatform.output}\n  - Android jniLibs:       {targets.kotlin_multiplatform.output}/src/androidMain/jniLibs\n  - JVM native resources:  {targets.kotlin_multiplatform.output}/src/jvmMain/resources/native\n"
    )]
    Kmp {
        #[arg(long)]
        release: bool,

        #[arg(long)]
        no_build: bool,

        #[arg(long, help = "Enable experimental targets/features")]
        experimental: bool,
    },

    #[command(
        about = "Build + package WASM artifacts",
        long_about = "Build + package WASM artifacts.\n\nOutputs:\n  - wasm binary: {targets.wasm.npm.output}/{module_name}_bg.wasm\n  - JS/TS files: {targets.wasm.npm.output}\n  - npm metadata: package.json/README.md (when enabled)\n"
    )]
    Wasm {
        #[arg(long)]
        release: bool,

        #[arg(long)]
        no_build: bool,
    },

    #[command(
        about = "Build + package Java artifacts",
        long_about = "Build + package Java artifacts.\n\nOutputs:\n  - Java bindings: {targets.java.jvm.output}\n"
    )]
    Java {
        #[arg(long)]
        release: bool,

        #[arg(long)]
        no_build: bool,
    },

    #[command(
        about = "Build + package Python artifacts",
        long_about = "Build + package Python artifacts.\n\nOutputs:\n  - Python source package: {targets.python.output}\n  - Wheel output:          defaults to {targets.python.output}/wheelhouse\n\nConfig:\n  - [targets.python].module_name overrides the generated package module\n  - [targets.python.wheel].output overrides the wheel directory\n  - [targets.python.wheel].interpreters or repeated --python values select the Python build matrix\n"
    )]
    Python {
        #[arg(long)]
        release: bool,

        #[arg(long)]
        no_build: bool,

        #[arg(long, hide = true)]
        experimental: bool,

        #[arg(
            long = "python",
            action = clap::ArgAction::Append,
            value_name = "PYTHON",
            help = "Python interpreter executable or path (repeatable)"
        )]
        python_interpreters: Vec<String>,
    },

    #[command(
        about = "Build + package Dart artifacts",
        long_about = "Build + package Dart artifacts.\n\nOutputs:\n  - Dart package: {targets.dart.output}\n"
    )]
    Dart {
        #[arg(long)]
        release: bool,

        #[arg(long)]
        no_build: bool,

        #[arg(long, help = "Enable experimental targets/features")]
        experimental: bool,
    },

    #[command(
        name = "dart-web",
        about = "Build + package experimental Dart-for-web (dart:js_interop) artifacts",
        long_about = "Build + package experimental Dart-for-web (dart:js_interop) artifacts.\n\nWraps `pack wasm`'s output (target::typescript's generated JS + the compiled wasm binary) rather than a separate build. Requires \"web\" in targets.wasm.npm.targets.\n\nOutputs:\n  - Dart file + loader + vendored JS/wasm: {targets.dart_web.output}\n"
    )]
    DartWeb {
        #[arg(long)]
        release: bool,

        #[arg(long)]
        no_build: bool,

        #[arg(long, help = "Enable experimental targets/features")]
        experimental: bool,
    },

    #[command(
        about = "Build + package C# artifacts",
        long_about = "Build + package C# artifacts.\n\nOutputs:\n  - C# package project: {targets.csharp.output}\n  - NuGet package:      {targets.csharp.package_output}\n  - Native assets:      runtimes/<rid>/native inside the .nupkg\n"
    )]
    Csharp {
        #[arg(long)]
        release: bool,

        #[arg(long)]
        no_build: bool,
    },
    #[command(
        about = "Build + package C artifacts (experimental)",
        long_about = "Build + package C artifacts.\n\nOutputs:\n  - Header: {targets.c.output}/include/<library>.h\n  - Host libraries: {targets.c.output}/lib/\n  - CMake package: {targets.c.output}/lib/cmake/<library>/\n  - pkg-config files: {targets.c.output}/lib/pkgconfig/"
    )]
    C {
        #[arg(long)]
        release: bool,

        #[arg(long)]
        no_build: bool,

        #[arg(long, help = "Enable experimental targets/features")]
        experimental: bool,
    },
    #[command(
        about = "Package Ruby gem sources with the Rust crate source (experimental)",
        long_about = "Package Ruby gem sources with the Rust crate source.\n\nOutputs:\n  - Gem sources: {targets.ruby.output}\n  - Crate source: {targets.ruby.output}/ext/<stem>/crate/\n\nThe gem carries no compiled Rust library. It builds the crate with cargo when it installs.\nRun `gem build <gem>.gemspec` in the output directory to build the gem.\n"
    )]
    Ruby {
        #[arg(long, help = "Enable experimental targets/features")]
        experimental: bool,

        #[arg(
            long,
            help = "Allow path dependencies outside the crate folder; the gem then builds only on this machine"
        )]
        allow_external_path_dependencies: bool,

        #[arg(long, hide = true)]
        release: bool,

        #[arg(long, hide = true)]
        no_build: bool,
    },
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub(crate) enum PackLayoutArg {
    #[value(help = "Single SwiftPM package with wrapper target + generated sources")]
    Bundled,
    #[value(help = "Binary-only SwiftPM package; generate Swift sources outside package")]
    Split,
    #[value(help = "Standalone FFI SwiftPM package (binary target + generated Swift target)")]
    FfiOnly,
}

pub(crate) fn execute_command(
    command: Commands,
    reporter: &reporter::Reporter,
    cargo_args: Vec<String>,
    config_paths: &ConfigPaths,
) -> Result<()> {
    match command {
        Commands::Init { name } => {
            let options = resolve_init_options(name, config_paths)?;
            run_init(options).map(|_| ())
        }

        Commands::Check {
            fix,
            apple,
            android,
            wasm,
        } => {
            let explicit_target_selected = apple || android || wasm;
            let config = load_config_if_present(config_paths)?;
            let check_apple = if explicit_target_selected {
                apple
            } else {
                true
            };
            let check_android = if explicit_target_selected {
                android
            } else {
                true
            };
            let check_wasm = if explicit_target_selected { wasm } else { true };
            let mut all_ready = true;
            for options in check_plans(
                config.as_ref(),
                fix,
                check_apple,
                check_android,
                check_wasm,
                &cargo_args,
            ) {
                if !run_check(options)? {
                    all_ready = false;
                }
            }
            if !all_ready {
                return Err(CliError::EnvironmentCheckFailed);
            }
            Ok(())
        }

        Commands::Doctor {
            apple,
            android,
            wasm,
        } => {
            let explicit_target_selected = apple || android || wasm;
            let doctor_config =
                resolve_doctor_config(load_config_if_present(config_paths), config_paths);
            let diagnostic_config = match &doctor_config.summary {
                ConfigSummary::Loaded(config) => Some(config.as_ref()),
                ConfigSummary::Missing | ConfigSummary::Invalid(_) => None,
            };
            let apple_targets = configured_apple_targets_for_diagnostics(diagnostic_config);
            let android_targets = configured_android_targets_for_diagnostics(diagnostic_config);
            let wasm_target_triple =
                configured_wasm_target_triple_for_diagnostics(diagnostic_config);
            let options = DoctorOptions {
                apple: if explicit_target_selected {
                    apple
                } else {
                    true
                },
                apple_targets,
                android: if explicit_target_selected {
                    android
                } else {
                    true
                },
                android_targets,
                wasm: if explicit_target_selected { wasm } else { true },
                wasm_target_triple,
                config_summary: doctor_config.summary,
                config_path: PathBuf::from("boltffi.toml"),
                overlay_path: config_paths.overlay.clone(),
                config_warning: doctor_config.warning,
            };
            run_doctor(options)
        }

        Commands::Generate {
            target,
            output,
            experimental,
            deny_skipped,
        } => {
            let config = load_config(config_paths)?;
            let options = GenerateOptions {
                target: target
                    .map(|t| match t {
                        GenerateTargetArg::Swift => GenerateTarget::Swift,
                        GenerateTargetArg::Kotlin => GenerateTarget::Kotlin,
                        GenerateTargetArg::Kmp => GenerateTarget::KotlinMultiplatform,
                        GenerateTargetArg::Java => GenerateTarget::Java,
                        GenerateTargetArg::Typescript => GenerateTarget::Typescript,
                        GenerateTargetArg::Dart => GenerateTarget::Dart,
                        GenerateTargetArg::DartWeb => GenerateTarget::DartWeb,
                        GenerateTargetArg::Python => GenerateTarget::Python,
                        GenerateTargetArg::Csharp => GenerateTarget::CSharp,
                        GenerateTargetArg::C => GenerateTarget::C,
                        GenerateTargetArg::Ruby => GenerateTarget::Ruby,
                        GenerateTargetArg::All => GenerateTarget::All,
                    })
                    .unwrap_or(GenerateTarget::All),
                output,
                experimental,
                cargo_args: cargo_args.clone(),
                deny_skipped,
            };
            run_generate_with_output(&config, options)
        }

        Commands::Build { platform, release } => {
            let config = load_config(config_paths)?;
            let options = BuildCommandOptions {
                platform: platform
                    .map(|p| match p {
                        BuildPlatformArg::Apple => BuildPlatform::Apple,
                        BuildPlatformArg::Android => BuildPlatform::Android,
                        BuildPlatformArg::Wasm => BuildPlatform::Wasm,
                        BuildPlatformArg::Dart => BuildPlatform::Dart,
                        BuildPlatformArg::All => BuildPlatform::All,
                    })
                    .unwrap_or(BuildPlatform::All),
                release,
                cargo_args,
            };
            run_build(&config, options).map(|_| ())
        }

        Commands::Pack {
            regenerate,
            deny_skipped,
            target,
        } => {
            let config = load_config(config_paths)?;
            let command = match target {
                PackTargetArg::All {
                    release,
                    no_build,
                    experimental,
                    python_interpreters,
                } => PackCommand::All(PackAllOptions {
                    execution: pack_execution_options(
                        release,
                        regenerate,
                        no_build,
                        deny_skipped,
                        cargo_args.clone(),
                    ),
                    experimental,
                    python_interpreters,
                }),
                PackTargetArg::Apple {
                    release,
                    version,
                    no_build,
                    spm_only,
                    xcframework_only,
                    layout,
                } => PackCommand::Apple(PackAppleOptions {
                    execution: pack_execution_options(
                        release,
                        regenerate,
                        no_build,
                        deny_skipped,
                        cargo_args.clone(),
                    ),
                    version,
                    spm_only,
                    xcframework_only,
                    layout: layout.map(|l| match l {
                        PackLayoutArg::Bundled => crate::config::SpmLayout::Bundled,
                        PackLayoutArg::Split => crate::config::SpmLayout::Split,
                        PackLayoutArg::FfiOnly => crate::config::SpmLayout::FfiOnly,
                    }),
                }),
                PackTargetArg::Android {
                    release,
                    no_build,
                    architectures,
                    skip_desktop,
                    desktop_only,
                    experimental: _,
                } => PackCommand::Android(PackAndroidOptions {
                    execution: pack_execution_options(
                        release,
                        regenerate,
                        no_build,
                        deny_skipped,
                        cargo_args.clone(),
                    ),
                    architectures,
                    skip_desktop,
                    desktop_only,
                }),
                PackTargetArg::Kmp {
                    release,
                    no_build,
                    experimental,
                } => PackCommand::Kmp(PackKmpOptions {
                    execution: pack_execution_options(
                        release,
                        regenerate,
                        no_build,
                        deny_skipped,
                        cargo_args.clone(),
                    ),
                    experimental,
                }),
                PackTargetArg::Wasm { release, no_build } => PackCommand::Wasm(PackWasmOptions {
                    execution: pack_execution_options(
                        release,
                        regenerate,
                        no_build,
                        deny_skipped,
                        cargo_args.clone(),
                    ),
                    require_npm_metadata: true,
                }),
                PackTargetArg::Java { release, no_build } => PackCommand::Java(PackJavaOptions {
                    execution: pack_execution_options(
                        release,
                        regenerate,
                        no_build,
                        deny_skipped,
                        cargo_args.clone(),
                    ),
                    experimental: false,
                }),
                PackTargetArg::Python {
                    release,
                    no_build,
                    experimental: _,
                    python_interpreters,
                } => PackCommand::Python(PackPythonOptions {
                    execution: pack_execution_options(
                        release,
                        regenerate,
                        no_build,
                        deny_skipped,
                        cargo_args.clone(),
                    ),
                    python_interpreters,
                }),
                PackTargetArg::Dart {
                    release,
                    no_build,
                    experimental,
                } => PackCommand::Dart(PackDartOptions {
                    execution: pack_execution_options(
                        release,
                        regenerate,
                        no_build,
                        deny_skipped,
                        cargo_args,
                    ),
                    experimental,
                }),
                PackTargetArg::DartWeb {
                    release,
                    no_build,
                    experimental,
                } => PackCommand::DartWeb(PackDartWebOptions {
                    execution: pack_execution_options(
                        release,
                        regenerate,
                        no_build,
                        deny_skipped,
                        cargo_args.clone(),
                    ),
                    experimental,
                }),
                PackTargetArg::Csharp { release, no_build } => {
                    PackCommand::CSharp(PackCSharpOptions {
                        execution: pack_execution_options(
                            release,
                            regenerate,
                            no_build,
                            deny_skipped,
                            cargo_args,
                        ),
                    })
                }
                PackTargetArg::C {
                    release,
                    no_build,
                    experimental,
                } => PackCommand::C(PackCOptions {
                    execution: pack_execution_options(
                        release,
                        regenerate,
                        no_build,
                        deny_skipped,
                        cargo_args,
                    ),
                    experimental,
                }),
                PackTargetArg::Ruby {
                    experimental,
                    allow_external_path_dependencies,
                    release,
                    no_build,
                } => PackCommand::Ruby(PackRubyOptions {
                    execution: pack_execution_options(
                        release,
                        regenerate,
                        no_build,
                        deny_skipped,
                        cargo_args,
                    ),
                    experimental,
                    allow_external_path_dependencies,
                }),
            };
            run_pack(&config, command, reporter)
        }

        Commands::Release { platform } => {
            let config = load_config(config_paths)?;
            run_release(&config, platform, reporter, cargo_args)
        }

        Commands::Verify { path, json } => {
            let options = VerifyOptions { path, json };
            run_verify(options).map(|verified| {
                if !verified {
                    std::process::exit(1);
                }
            })
        }
    }
}

fn pack_execution_options(
    release: bool,
    regenerate: bool,
    no_build: bool,
    deny_skipped: bool,
    cargo_args: Vec<String>,
) -> PackExecutionOptions {
    PackExecutionOptions {
        wasm_prepared: false,
        release,
        regenerate,
        no_build,
        deny_skipped,
        cargo_args,
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ConfigPaths {
    overlay: Option<PathBuf>,
}

impl From<&Cli> for ConfigPaths {
    fn from(cli: &Cli) -> Self {
        Self {
            overlay: cli.overlay.clone(),
        }
    }
}

impl fmt::Display for ConfigPaths {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.overlay {
            Some(overlay) => write!(f, "boltffi.toml with overlay {}", overlay.display()),
            None => f.write_str("boltffi.toml"),
        }
    }
}

fn load_config(config_paths: &ConfigPaths) -> Result<Config> {
    let config_path = PathBuf::from("boltffi.toml");

    if !config_path.exists() {
        return Err(CliError::ConfigNotFound(config_path));
    }

    match config_paths.overlay.as_deref() {
        Some(overlay_path) => Config::load_with_overlay(&config_path, Some(overlay_path)),
        None => Config::load(&config_path),
    }
    .map_err(Into::into)
}

fn load_config_if_present(config_paths: &ConfigPaths) -> Result<Option<Config>> {
    let config_path = PathBuf::from("boltffi.toml");

    if !config_path.exists() {
        if config_paths.overlay.is_some() {
            return Err(CliError::ConfigNotFound(config_path));
        }
        return Ok(None);
    }

    match config_paths.overlay.as_deref() {
        Some(overlay_path) => Config::load_with_overlay(&config_path, Some(overlay_path)),
        None => Config::load(&config_path),
    }
    .map(Some)
    .map_err(Into::into)
}

fn configured_apple_targets_for_diagnostics(
    config: Option<&Config>,
) -> Vec<crate::target::RustTarget> {
    config
        .filter(|config| config.is_apple_enabled())
        .map(|config| config.apple_targets())
        .unwrap_or_else(|| crate::target::RustTarget::ALL_IOS.to_vec())
}

fn configured_android_targets_for_diagnostics(
    config: Option<&Config>,
) -> Vec<crate::target::RustTarget> {
    config
        .filter(|config| config.is_android_enabled())
        .map(|config| config.android_targets())
        .unwrap_or_else(|| crate::target::RustTarget::ALL_ANDROID.to_vec())
}

fn configured_wasm_target_triple_for_diagnostics(config: Option<&Config>) -> Option<String> {
    config.map(|config| config.wasm_triple().to_string())
}

struct DoctorConfig {
    summary: ConfigSummary,
    warning: Option<String>,
}

fn resolve_init_options(name: Option<String>, config_paths: &ConfigPaths) -> Result<InitOptions> {
    if config_paths.overlay.is_some() {
        return Err(CliError::CommandFailed {
            command: "--overlay is not supported with init".to_string(),
            status: None,
        });
    }

    Ok(InitOptions {
        name,
        path: std::env::current_dir().unwrap_or_default(),
    })
}

fn resolve_doctor_config(
    config_result: Result<Option<Config>>,
    config_paths: &ConfigPaths,
) -> DoctorConfig {
    match config_result {
        Ok(Some(config)) => DoctorConfig {
            summary: ConfigSummary::Loaded(Box::new(config)),
            warning: None,
        },
        Ok(None) => DoctorConfig {
            summary: ConfigSummary::Missing,
            warning: None,
        },
        Err(CliError::ConfigNotFound(_)) => DoctorConfig {
            summary: ConfigSummary::Missing,
            warning: Some(format!(
                "failed to load config {} ({}); using default Apple/Android/WASM target checks",
                config_paths,
                CliError::ConfigNotFound(PathBuf::from("boltffi.toml"))
            )),
        },
        Err(error) => DoctorConfig {
            summary: ConfigSummary::Invalid(error.to_string()),
            warning: Some(format!(
                "failed to load config {} ({}); using default Apple/Android/WASM target checks",
                config_paths, error
            )),
        },
    }
}

fn run_release(
    config: &Config,
    platform: Option<BuildPlatformArg>,
    reporter: &reporter::Reporter,
    cargo_args: Vec<String>,
) -> Result<()> {
    reporter.section("🚀", "Running full release pipeline");

    let check_plans = release_check_plans(config, platform, &cargo_args);

    println!("[1/4] Checking environment...");
    let mut env_ok = true;
    for check_options in check_plans {
        if !run_check(check_options)? {
            env_ok = false;
        }
    }

    if !env_ok {
        return Err(CliError::EnvironmentCheckFailed);
    }

    if release_requires_java_environment_validation(config, platform)
        && let Err(error) = check_java_packaging_prereqs(config, true, &cargo_args)
    {
        println!("JVM packaging preflight failed: {error}");
        return Err(error);
    }
    println!();

    println!("[2/4] Building...");
    let build_options = BuildCommandOptions {
        platform: platform
            .map(|p| match p {
                BuildPlatformArg::Apple => BuildPlatform::Apple,
                BuildPlatformArg::Android => BuildPlatform::Android,
                BuildPlatformArg::Wasm => BuildPlatform::Wasm,
                BuildPlatformArg::Dart => BuildPlatform::Dart,
                BuildPlatformArg::All => BuildPlatform::All,
            })
            .unwrap_or(BuildPlatform::All),
        release: true,
        cargo_args: cargo_args.clone(),
    };
    run_build(config, build_options)?;
    println!();

    println!("[3/4] Generating bindings...");
    for target in release_generate_targets(config, platform) {
        run_generate_with_output(
            config,
            GenerateOptions {
                target,
                output: None,
                experimental: false,
                cargo_args: cargo_args.clone(),
                deny_skipped: false,
            },
        )?;
    }
    println!();

    println!("[4/4] Packaging...");

    for command in release_pack_commands(config, platform, &cargo_args) {
        run_pack(config, command, reporter)?;
    }

    println!();
    println!("Release complete!");

    Ok(())
}

fn release_pack_commands(
    config: &Config,
    platform: Option<BuildPlatformArg>,
    cargo_args: &[String],
) -> Vec<PackCommand> {
    let mut commands = Vec::new();

    match platform {
        Some(BuildPlatformArg::Apple) => {
            if config.is_apple_enabled() {
                commands.push(PackCommand::Apple(PackAppleOptions {
                    execution: pack_execution_options(
                        true,
                        false,
                        true,
                        false,
                        cargo_args.to_vec(),
                    ),
                    version: None,
                    spm_only: false,
                    xcframework_only: false,
                    layout: None,
                }));
            }
        }
        Some(BuildPlatformArg::Android) => {
            if config.is_android_enabled() {
                commands.push(PackCommand::Android(PackAndroidOptions {
                    execution: pack_execution_options(
                        true,
                        false,
                        true,
                        false,
                        cargo_args.to_vec(),
                    ),
                    architectures: Vec::new(),
                    skip_desktop: false,
                    desktop_only: false,
                }));
            }
        }
        Some(BuildPlatformArg::Wasm) => {
            if config.is_wasm_enabled() {
                commands.push(PackCommand::Wasm(PackWasmOptions {
                    execution: pack_execution_options(
                        true,
                        false,
                        true,
                        false,
                        cargo_args.to_vec(),
                    ),
                    require_npm_metadata: true,
                }));
            }
        }
        Some(BuildPlatformArg::Dart) => {
            if config.is_dart_enabled() {
                commands.push(PackCommand::Dart(PackDartOptions {
                    execution: pack_execution_options(
                        true,
                        false,
                        true,
                        false,
                        cargo_args.to_vec(),
                    ),
                    experimental: true,
                }));
            }
        }
        Some(BuildPlatformArg::All) | None => {
            if config.is_apple_enabled() {
                commands.push(PackCommand::Apple(PackAppleOptions {
                    execution: pack_execution_options(
                        true,
                        false,
                        true,
                        false,
                        cargo_args.to_vec(),
                    ),
                    version: None,
                    spm_only: false,
                    xcframework_only: false,
                    layout: None,
                }));
            }
            if config.is_android_enabled() {
                commands.push(PackCommand::Android(PackAndroidOptions {
                    execution: pack_execution_options(
                        true,
                        false,
                        true,
                        false,
                        cargo_args.to_vec(),
                    ),
                    architectures: Vec::new(),
                    skip_desktop: false,
                    desktop_only: false,
                }));
            }
            if config.should_process(Target::KotlinMultiplatform, false) {
                commands.push(PackCommand::Kmp(PackKmpOptions {
                    execution: pack_execution_options(
                        true,
                        true,
                        false,
                        false,
                        cargo_args.to_vec(),
                    ),
                    experimental: false,
                }));
            }
            if config.is_wasm_enabled() {
                commands.push(PackCommand::Wasm(PackWasmOptions {
                    execution: pack_execution_options(
                        true,
                        false,
                        true,
                        false,
                        cargo_args.to_vec(),
                    ),
                    require_npm_metadata: true,
                }));
            }
            if config.should_process(Target::Python, false) {
                commands.push(PackCommand::Python(PackPythonOptions {
                    execution: pack_execution_options(
                        true,
                        false,
                        false,
                        false,
                        cargo_args.to_vec(),
                    ),
                    python_interpreters: Vec::new(),
                }));
            }
            if config.should_process(Target::Java, false) {
                commands.push(PackCommand::Java(PackJavaOptions {
                    execution: pack_execution_options(
                        true,
                        true,
                        false,
                        false,
                        cargo_args.to_vec(),
                    ),
                    experimental: false,
                }));
            }

            if config.should_process(Target::Dart, false) {
                commands.push(PackCommand::Dart(PackDartOptions {
                    execution: pack_execution_options(
                        true,
                        false,
                        false,
                        false,
                        cargo_args.to_vec(),
                    ),
                    experimental: false,
                }));
            }

            // When `dart` is also enabled, `pack dart` already folds the web
            // half in via `unify_native_and_web` -- packing it again
            // standalone here would rebuild/repack the wasm module a second
            // time and produce a redundant `dart_web.output` directory
            // alongside the unified package.
            if config.should_process(Target::DartWeb, false)
                && !config.should_process(Target::Dart, false)
            {
                commands.push(PackCommand::DartWeb(PackDartWebOptions {
                    execution: pack_execution_options(
                        true,
                        false,
                        false,
                        false,
                        cargo_args.to_vec(),
                    ),
                    experimental: false,
                }));
            }

            if config.is_csharp_enabled() {
                commands.push(PackCommand::CSharp(PackCSharpOptions {
                    execution: pack_execution_options(
                        true,
                        true,
                        false,
                        false,
                        cargo_args.to_vec(),
                    ),
                }));
            }
        }
    }

    let mut wasm_prepared = false;
    for command in &mut commands {
        match command {
            PackCommand::Wasm(_) => wasm_prepared = true,
            PackCommand::Dart(options) => options.execution.wasm_prepared = wasm_prepared,
            PackCommand::DartWeb(options) => options.execution.wasm_prepared = wasm_prepared,
            _ => {}
        }
    }
    commands
}

fn toolchain_selector_from_cargo_args(cargo_args: &[String]) -> Option<String> {
    Cargo::in_working_directory(PathBuf::new(), cargo_args)
        .toolchain_selector()
        .map(str::to_owned)
}

fn check_plans(
    config: Option<&Config>,
    fix: bool,
    apple: bool,
    android: bool,
    wasm: bool,
    cli_cargo_args: &[String],
) -> Vec<CheckOptions> {
    let Some(config) = config else {
        return vec![CheckOptions {
            fix,
            apple,
            apple_targets: configured_apple_targets_for_diagnostics(None),
            android,
            android_targets: configured_android_targets_for_diagnostics(None),
            wasm,
            wasm_target_triple: wasm
                .then(|| configured_wasm_target_triple_for_diagnostics(None))
                .flatten(),
            toolchain_selector: toolchain_selector_from_cargo_args(cli_cargo_args),
        }];
    };

    let mut plans = Vec::new();
    if apple {
        push_or_merge_check_plan_with_fix(
            &mut plans,
            config,
            fix,
            section_toolchain_selector(config, TargetSection::Apple, cli_cargo_args),
            true,
            false,
            false,
        );
    }
    if android {
        push_or_merge_check_plan_with_fix(
            &mut plans,
            config,
            fix,
            section_toolchain_selector(config, TargetSection::Android, cli_cargo_args),
            false,
            true,
            false,
        );
    }
    if wasm {
        push_or_merge_check_plan_with_fix(
            &mut plans,
            config,
            fix,
            section_toolchain_selector(config, TargetSection::Wasm, cli_cargo_args),
            false,
            false,
            true,
        );
    }
    plans
}

fn section_toolchain_selector(
    config: &Config,
    section: TargetSection,
    cli_cargo_args: &[String],
) -> Option<String> {
    let effective_args = resolve_build_cargo_args(config, section, cli_cargo_args);
    toolchain_selector_from_cargo_args(&effective_args)
}

fn generate_section_toolchain_selector(
    config: &Config,
    section: TargetSection,
    cli_cargo_args: &[String],
) -> Option<String> {
    let effective_args: Vec<String> = config
        .cargo_args_for_target(section, &["build", "generate"])
        .into_iter()
        .chain(cli_cargo_args.iter().cloned())
        .collect();
    toolchain_selector_from_cargo_args(&effective_args)
}

fn push_or_merge_check_plan(
    plans: &mut Vec<CheckOptions>,
    config: &Config,
    toolchain_selector: Option<String>,
    apple: bool,
    android: bool,
    wasm: bool,
) {
    push_or_merge_check_plan_with_fix(
        plans,
        config,
        false,
        toolchain_selector,
        apple,
        android,
        wasm,
    );
}

fn push_or_merge_check_plan_with_fix(
    plans: &mut Vec<CheckOptions>,
    config: &Config,
    fix: bool,
    toolchain_selector: Option<String>,
    apple: bool,
    android: bool,
    wasm: bool,
) {
    if let Some(existing) = plans
        .iter_mut()
        .find(|plan| plan.toolchain_selector == toolchain_selector)
    {
        existing.fix |= fix;
        existing.apple |= apple;
        existing.android |= android;
        existing.wasm |= wasm;
        if existing.wasm && existing.wasm_target_triple.is_none() {
            existing.wasm_target_triple = Some(config.wasm_triple().to_string());
        }
        return;
    }

    plans.push(CheckOptions {
        fix,
        apple,
        apple_targets: configured_apple_targets_for_diagnostics(Some(config)),
        android,
        android_targets: configured_android_targets_for_diagnostics(Some(config)),
        wasm,
        wasm_target_triple: wasm.then(|| config.wasm_triple().to_string()),
        toolchain_selector,
    });
}

fn release_check_plans(
    config: &Config,
    platform: Option<BuildPlatformArg>,
    cargo_args: &[String],
) -> Vec<CheckOptions> {
    let mut plans = Vec::new();

    match platform {
        Some(BuildPlatformArg::Apple) => {
            push_or_merge_check_plan(
                &mut plans,
                config,
                section_toolchain_selector(config, TargetSection::Apple, cargo_args),
                config.is_apple_enabled(),
                false,
                false,
            );
        }
        Some(BuildPlatformArg::Android) => {
            push_or_merge_check_plan(
                &mut plans,
                config,
                section_toolchain_selector(config, TargetSection::Android, cargo_args),
                false,
                config.is_android_enabled(),
                false,
            );
        }
        Some(BuildPlatformArg::Wasm) => {
            push_or_merge_check_plan(
                &mut plans,
                config,
                section_toolchain_selector(config, TargetSection::Wasm, cargo_args),
                false,
                false,
                config.is_wasm_enabled(),
            );
        }
        Some(BuildPlatformArg::Dart) => {
            push_or_merge_check_plan(
                &mut plans,
                config,
                section_toolchain_selector(config, TargetSection::Dart, cargo_args),
                false,
                false,
                false,
            );
            if config.is_dart_enabled() && config.is_dart_web_enabled() {
                push_or_merge_check_plan(
                    &mut plans,
                    config,
                    section_toolchain_selector(config, TargetSection::Wasm, cargo_args),
                    false,
                    false,
                    true,
                );
            }
        }
        Some(BuildPlatformArg::All) | None => {
            if config.is_apple_enabled() {
                push_or_merge_check_plan(
                    &mut plans,
                    config,
                    section_toolchain_selector(config, TargetSection::Apple, cargo_args),
                    true,
                    false,
                    false,
                );
            }
            if config.is_android_enabled() {
                push_or_merge_check_plan(
                    &mut plans,
                    config,
                    section_toolchain_selector(config, TargetSection::Android, cargo_args),
                    false,
                    true,
                    false,
                );
            }
            if config.is_wasm_enabled()
                || (config.is_dart_enabled() && config.is_dart_web_enabled())
                || config.should_process(Target::DartWeb, false)
            {
                push_or_merge_check_plan(
                    &mut plans,
                    config,
                    section_toolchain_selector(config, TargetSection::Wasm, cargo_args),
                    false,
                    false,
                    true,
                );
            }
            for (enabled, section) in [
                (
                    config.should_process(Target::Dart, false),
                    TargetSection::Dart,
                ),
                (
                    config.should_process(Target::Java, false),
                    TargetSection::Java,
                ),
                (
                    config.should_process(Target::Python, false),
                    TargetSection::Python,
                ),
                (
                    config.should_process(Target::CSharp, false),
                    TargetSection::CSharp,
                ),
            ] {
                if enabled {
                    push_or_merge_check_plan(
                        &mut plans,
                        config,
                        section_toolchain_selector(config, section, cargo_args),
                        false,
                        false,
                        false,
                    );
                }
            }
            for (enabled, section) in [
                (
                    config.should_process(Target::KotlinMultiplatform, false),
                    TargetSection::KotlinMultiplatform,
                ),
                (config.should_process(Target::C, false), TargetSection::C),
                (
                    config.should_process(Target::Ruby, false),
                    TargetSection::Ruby,
                ),
            ] {
                if enabled {
                    push_or_merge_check_plan(
                        &mut plans,
                        config,
                        generate_section_toolchain_selector(config, section, cargo_args),
                        false,
                        false,
                        false,
                    );
                }
            }
            if plans.is_empty() {
                let shared_args: Vec<String> = config
                    .cargo_args_for_commands(&["build"])
                    .into_iter()
                    .chain(cargo_args.iter().cloned())
                    .collect();
                push_or_merge_check_plan(
                    &mut plans,
                    config,
                    toolchain_selector_from_cargo_args(&shared_args),
                    false,
                    false,
                    false,
                );
            }
        }
    }

    plans
}

fn release_generate_targets(
    config: &Config,
    platform: Option<BuildPlatformArg>,
) -> Vec<GenerateTarget> {
    match platform {
        Some(BuildPlatformArg::Apple) => config
            .should_process(Target::Swift, false)
            .then_some(GenerateTarget::Swift)
            .into_iter()
            .collect(),
        Some(BuildPlatformArg::Android) => config
            .should_process(Target::Kotlin, false)
            .then_some(GenerateTarget::Kotlin)
            .into_iter()
            .collect(),
        Some(BuildPlatformArg::Wasm) => config
            .should_process(Target::TypeScript, false)
            .then_some(GenerateTarget::Typescript)
            .into_iter()
            .collect(),
        Some(BuildPlatformArg::Dart) => {
            let mut targets = Vec::new();
            if config.should_process(Target::Dart, false) {
                targets.push(GenerateTarget::Dart);
            }
            if config.is_dart_enabled()
                && config.is_dart_web_enabled()
                && config.should_process(Target::TypeScript, false)
            {
                targets.push(GenerateTarget::Typescript);
            }
            if config.should_process(Target::Dart, false)
                && config.should_process(Target::DartWeb, false)
            {
                targets.push(GenerateTarget::DartWeb);
            }
            targets
        }
        Some(BuildPlatformArg::All) | None => vec![GenerateTarget::All],
    }
}

fn release_requires_java_environment_validation(
    config: &Config,
    platform: Option<BuildPlatformArg>,
) -> bool {
    matches!(platform, Some(BuildPlatformArg::All) | None)
        && config.should_process(Target::Java, false)
}

#[cfg(test)]
mod tests {
    use super::{
        BuildPlatformArg, Cli, Commands, ConfigPaths, GenerateTargetArg, PackTargetArg,
        configured_android_targets_for_diagnostics, configured_apple_targets_for_diagnostics,
        configured_wasm_target_triple_for_diagnostics, load_config_if_present, release_check_plans,
        release_generate_targets, release_pack_commands,
        release_requires_java_environment_validation, resolve_doctor_config, resolve_init_options,
    };
    use crate::commands::doctor::ConfigSummary;
    use crate::commands::generate::GenerateTarget;
    use crate::commands::pack::PackCommand;
    use crate::target::{Architecture, Platform, RustTarget};
    use crate::{cli::CliError, config::Config};
    use clap::Parser;
    use std::path::PathBuf;

    fn parse_config(input: &str) -> Config {
        let parsed: Config = toml::from_str(input).expect("toml parse failed");
        parsed.validate().expect("config validation failed");
        parsed
    }

    #[test]
    fn diagnostics_ignore_disabled_apple_target_configuration() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.apple]
enabled = false
include_macos = true
ios_architectures = ["arm64"]
simulator_architectures = ["arm64"]
macos_architectures = ["arm64"]
"#,
        );

        assert_eq!(
            configured_apple_targets_for_diagnostics(Some(&config)),
            RustTarget::ALL_IOS.to_vec()
        );
    }

    #[test]
    fn diagnostics_ignore_disabled_android_target_configuration() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.android]
enabled = false
architectures = ["arm64"]
"#,
        );

        assert_eq!(
            configured_android_targets_for_diagnostics(Some(&config)),
            RustTarget::ALL_ANDROID.to_vec()
        );
    }

    #[test]
    fn diagnostics_preserve_wasm_triple_when_target_is_disabled() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.wasm]
enabled = false
triple = "wasm32-wasip1"
"#,
        );

        assert_eq!(
            configured_wasm_target_triple_for_diagnostics(Some(&config)),
            Some("wasm32-wasip1".to_string())
        );
    }

    #[test]
    fn doctor_falls_back_to_defaults_when_config_load_fails() {
        let config_paths = ConfigPaths {
            overlay: Some(PathBuf::from("boltffi.ci.toml")),
        };
        let resolved = resolve_doctor_config(
            Err(crate::config::ConfigError::Validation("bad config".to_string()).into()),
            &config_paths,
        );

        assert!(matches!(resolved.summary, ConfigSummary::Invalid(_)));
        assert!(resolved.warning.as_deref().is_some_and(|warning| {
            warning.contains("using default Apple/Android/WASM target checks")
        }));
    }

    #[test]
    fn missing_base_config_fails_when_overlay_is_requested() {
        let config_paths = ConfigPaths {
            overlay: Some(PathBuf::from("boltffi.ci.toml")),
        };

        let error =
            load_config_if_present(&config_paths).expect_err("overlay without base should fail");

        assert!(
            matches!(error, CliError::ConfigNotFound(path) if path == std::path::Path::new("boltffi.toml"))
        );
    }

    #[test]
    fn doctor_warns_when_overlay_is_requested_without_base_config() {
        let config_paths = ConfigPaths {
            overlay: Some(PathBuf::from("boltffi.ci.toml")),
        };
        let resolved = resolve_doctor_config(
            Err(CliError::ConfigNotFound(PathBuf::from("boltffi.toml"))),
            &config_paths,
        );

        assert!(matches!(resolved.summary, ConfigSummary::Missing));
        assert!(resolved.warning.as_deref().is_some_and(|warning| {
            warning.contains("boltffi.toml with overlay boltffi.ci.toml")
                && warning.contains("config file not found")
        }));
    }

    #[test]
    fn init_uses_current_directory() {
        let config_paths = ConfigPaths { overlay: None };

        let options = resolve_init_options(Some("mylib".to_string()), &config_paths)
            .expect("init options should resolve");

        assert_eq!(options.path, std::env::current_dir().unwrap_or_default());
    }

    #[test]
    fn init_rejects_overlay_config() {
        let config_paths = ConfigPaths {
            overlay: Some(PathBuf::from("boltffi.ci.toml")),
        };

        let error = match resolve_init_options(None, &config_paths) {
            Ok(_) => panic!("overlay should fail"),
            Err(error) => error,
        };
        assert!(matches!(
            error,
            CliError::CommandFailed { command, status: None }
                if command == "--overlay is not supported with init"
        ));
    }

    #[test]
    fn release_all_includes_java_packaging_without_no_build() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.apple]
enabled = true

[targets.android]
enabled = true

[targets.wasm]
enabled = true

[targets.java.jvm]
enabled = true
"#,
        );

        let commands = release_pack_commands(&config, Some(BuildPlatformArg::All), &[]);

        assert_eq!(commands.len(), 4);
        assert!(matches!(
            &commands[0],
            PackCommand::Apple(options) if options.execution.no_build
        ));
        assert!(matches!(
            &commands[1],
            PackCommand::Android(options) if options.execution.no_build
        ));
        assert!(matches!(
            &commands[2],
            PackCommand::Wasm(options) if options.execution.no_build
        ));
        assert!(matches!(
            &commands[3],
            PackCommand::Java(options)
                if !options.execution.no_build
                    && options.execution.release
                    && options.execution.regenerate
                    && !options.experimental
        ));
    }

    #[test]
    fn release_platform_filter_does_not_add_java_for_non_all_platforms() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.apple]
enabled = true

[targets.java.jvm]
enabled = true
"#,
        );

        let commands = release_pack_commands(&config, Some(BuildPlatformArg::Apple), &[]);

        assert_eq!(commands.len(), 1);
        assert!(matches!(
            &commands[0],
            PackCommand::Apple(options) if options.execution.no_build
        ));
    }

    #[test]
    fn release_all_includes_java_when_enabled() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.java.jvm]
enabled = true
"#,
        );

        let commands = release_pack_commands(&config, Some(BuildPlatformArg::All), &[]);

        assert!(
            commands
                .iter()
                .any(|command| matches!(command, PackCommand::Java(_)))
        );
        assert!(release_requires_java_environment_validation(
            &config,
            Some(BuildPlatformArg::All)
        ));
    }

    #[test]
    fn release_dart_prepares_wasm_without_a_prior_wasm_pack() {
        let config = parse_config(
            "experimental = [\"dart\", \"dart_web\"]\n[package]\nname = \"mylib\"\n[targets.dart]\nenabled = true\n[targets.dart_web]\nenabled = true\n",
        );
        let commands = release_pack_commands(&config, Some(BuildPlatformArg::Dart), &[]);
        assert!(
            matches!(&commands[..], [PackCommand::Dart(options)] if !options.execution.wasm_prepared)
        );
    }

    #[test]
    fn release_all_does_not_pack_dart_web_standalone_when_dart_is_also_enabled() {
        // `pack dart` already folds the web half in via
        // `unify_native_and_web` when both targets are enabled -- a
        // standalone `PackCommand::DartWeb` alongside it would rebuild and
        // repack the wasm module a second time for no reason.
        let config = parse_config(
            r#"
experimental = ["dart", "dart_web"]

[package]
name = "mylib"

[targets.dart]
enabled = true

[targets.dart_web]
enabled = true
"#,
        );

        let commands = release_pack_commands(&config, Some(BuildPlatformArg::All), &[]);

        assert!(
            commands
                .iter()
                .any(|command| matches!(command, PackCommand::Dart(options) if options.execution.wasm_prepared))
        );
        assert!(
            !commands
                .iter()
                .any(|command| matches!(command, PackCommand::DartWeb(_)))
        );
    }

    #[test]
    fn release_all_packs_dart_web_standalone_when_dart_is_not_enabled() {
        let config = parse_config(
            r#"
experimental = ["dart_web"]

[package]
name = "mylib"

[targets.dart_web]
enabled = true
"#,
        );

        let commands = release_pack_commands(&config, Some(BuildPlatformArg::All), &[]);

        assert!(
            commands
                .iter()
                .any(|command| matches!(command, PackCommand::DartWeb(options) if options.execution.wasm_prepared))
        );
    }

    #[test]
    fn release_all_includes_kmp_packaging_when_enabled_and_experimental() {
        let config = parse_config(
            r#"
experimental = ["kotlin_multiplatform"]

[package]
name = "mylib"

[targets.kotlin_multiplatform]
enabled = true
"#,
        );

        let commands = release_pack_commands(&config, Some(BuildPlatformArg::All), &[]);

        assert!(commands.iter().any(|command| matches!(
            command,
            PackCommand::Kmp(options)
                if options.execution.release
                    && options.execution.regenerate
                    && !options.execution.no_build
                    && !options.experimental
        )));
    }

    #[test]
    fn release_all_does_not_include_kmp_without_experimental_opt_in() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.kotlin_multiplatform]
enabled = true
"#,
        );

        let commands = release_pack_commands(&config, Some(BuildPlatformArg::All), &[]);

        assert!(
            !commands
                .iter()
                .any(|command| matches!(command, PackCommand::Kmp(_)))
        );
    }

    #[test]
    fn release_all_includes_python_packaging_when_enabled() {
        let config = parse_config(
            r#"
	[package]
	name = "mylib"

[targets.python]
enabled = true
"#,
        );

        let commands = release_pack_commands(&config, Some(BuildPlatformArg::All), &[]);

        assert!(commands.iter().any(|command| matches!(
            command,
            PackCommand::Python(options)
                if options.execution.release
                    && !options.execution.regenerate
                    && !options.execution.no_build
        )));
    }

    #[test]
    fn release_all_includes_csharp_packaging_when_enabled() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.csharp]
enabled = true
"#,
        );

        let commands = release_pack_commands(&config, Some(BuildPlatformArg::All), &[]);

        assert!(commands.iter().any(|command| matches!(
            command,
            PackCommand::CSharp(options)
                if options.execution.release
                    && options.execution.regenerate
                    && !options.execution.no_build
        )));
    }

    #[test]
    fn cli_parses_generate_python_target() {
        let cli = Cli::try_parse_from(["boltffi", "generate", "python"])
            .expect("cli parse should succeed");

        assert!(matches!(
            cli.command,
            Commands::Generate {
                target: Some(GenerateTargetArg::Python),
                experimental: false,
                ..
            }
        ));
    }

    #[test]
    fn cli_parses_generate_csharp_target_without_experimental_flag() {
        let cli = Cli::try_parse_from(["boltffi", "generate", "csharp"])
            .expect("cli parse should succeed");

        assert!(matches!(
            cli.command,
            Commands::Generate {
                target: Some(GenerateTargetArg::Csharp),
                experimental: false,
                ..
            }
        ));
    }

    #[test]
    fn cli_parses_generate_kmp_target() {
        let cli = Cli::try_parse_from(["boltffi", "generate", "kmp", "--experimental"])
            .expect("cli parse should succeed");

        assert!(matches!(
            cli.command,
            Commands::Generate {
                target: Some(GenerateTargetArg::Kmp),
                experimental: true,
                ..
            }
        ));
    }

    /// `pack` is what builds the artifact, so a coverage gate that only `generate`
    /// accepts does not guard the thing that ships. Every target takes the flag,
    /// on either side of the subcommand, and defaults to off.
    #[test]
    fn cli_parses_deny_skipped_on_every_pack_target() {
        for target in [
            "all", "apple", "android", "kmp", "wasm", "python", "csharp", "java", "dart", "c",
        ] {
            let default = Cli::try_parse_from(["boltffi", "pack", target])
                .unwrap_or_else(|error| panic!("pack {target} should parse: {error}"));
            assert!(
                matches!(
                    default.command,
                    Commands::Pack {
                        deny_skipped: false,
                        ..
                    }
                ),
                "pack {target} should default to emitting a truncated binding",
            );

            for argv in [
                vec!["boltffi", "pack", target, "--deny-skipped"],
                vec!["boltffi", "pack", "--deny-skipped", target],
            ] {
                let cli = Cli::try_parse_from(&argv)
                    .unwrap_or_else(|error| panic!("{argv:?} should parse: {error}"));
                assert!(
                    matches!(
                        cli.command,
                        Commands::Pack {
                            deny_skipped: true,
                            ..
                        }
                    ),
                    "{argv:?} should deny skipped declarations",
                );
            }
        }
    }

    #[test]
    fn cli_parses_pack_c_target() {
        let cli = Cli::try_parse_from(["boltffi", "pack", "c", "--experimental", "--release"])
            .expect("cli parse should succeed");
        assert!(matches!(
            cli.command,
            Commands::Pack {
                target: PackTargetArg::C {
                    experimental: true,
                    release: true,
                    ..
                },
                ..
            }
        ));
    }

    #[test]
    fn cli_parses_pack_android_architecture_selection() {
        let cli = Cli::try_parse_from([
            "boltffi",
            "pack",
            "android",
            "--architecture",
            "arm64",
            "--architecture",
            "x86_64",
            "--architecture",
            "x86-64",
            "--skip-desktop",
        ])
        .expect("cli parse should succeed");

        let Commands::Pack {
            target:
                PackTargetArg::Android {
                    architectures,
                    skip_desktop,
                    desktop_only,
                    ..
                },
            ..
        } = cli.command
        else {
            panic!("expected pack android");
        };
        assert_eq!(
            architectures,
            vec![
                Architecture::Arm64,
                Architecture::X86_64,
                Architecture::X86_64
            ]
        );
        assert!(skip_desktop);
        assert!(!desktop_only);
    }

    #[test]
    fn cli_rejects_desktop_only_combined_with_an_android_slice() {
        for conflicting in ["--skip-desktop", "--architecture=arm64"] {
            let error =
                Cli::try_parse_from(["boltffi", "pack", "android", "--desktop-only", conflicting])
                    .err()
                    .unwrap_or_else(|| panic!("--desktop-only {conflicting} should be rejected"));
            assert_eq!(error.kind(), clap::error::ErrorKind::ArgumentConflict);
        }
    }

    /// `--architecture` takes the spelling `targets.android.architectures` uses,
    /// so a value copied out of the configuration always parses.
    #[test]
    fn cli_architecture_values_match_the_configuration_spelling() {
        use clap::ValueEnum;

        for architecture in Platform::Android.architectures() {
            let configured = toml::Value::try_from(architecture)
                .expect("serialize architecture")
                .as_str()
                .expect("architecture serializes as a string")
                .to_string();
            assert_eq!(
                Architecture::from_str(&configured, false),
                Ok(*architecture),
                "`--architecture {configured}` should parse"
            );
        }
    }

    /// `Architecture` is shared by every platform, so a variant added for another
    /// one has to be skipped explicitly or it shows up under `--architecture`.
    #[test]
    fn cli_architecture_values_are_exactly_the_android_architectures() {
        use clap::ValueEnum;
        use std::collections::HashSet;

        assert_eq!(
            Architecture::value_variants()
                .iter()
                .copied()
                .collect::<HashSet<_>>(),
            Platform::Android
                .architectures()
                .iter()
                .copied()
                .collect::<HashSet<_>>()
        );
    }

    #[test]
    fn cli_rejects_non_android_architecture() {
        assert!(
            Cli::try_parse_from(["boltffi", "pack", "android", "--architecture", "wasm32"])
                .is_err()
        );
    }

    #[test]
    fn cli_parses_generate_c_target() {
        let cli = Cli::try_parse_from(["boltffi", "generate", "c", "--experimental"])
            .expect("cli parse should succeed");

        assert!(matches!(
            cli.command,
            Commands::Generate {
                target: Some(GenerateTargetArg::C),
                experimental: true,
                ..
            }
        ));
    }

    #[test]
    fn cli_parses_pack_python_target() {
        let cli =
            Cli::try_parse_from(["boltffi", "pack", "python"]).expect("cli parse should succeed");

        assert!(matches!(
            cli.command,
            Commands::Pack {
                deny_skipped: _,
                target: PackTargetArg::Python { .. },
                ..
            }
        ));
    }

    #[test]
    fn cli_parses_pack_csharp_target() {
        let cli =
            Cli::try_parse_from(["boltffi", "pack", "csharp"]).expect("cli parse should succeed");

        assert!(matches!(
            cli.command,
            Commands::Pack {
                deny_skipped: _,
                target: PackTargetArg::Csharp { .. },
                ..
            }
        ));
    }

    #[test]
    fn cli_parses_regeneration_selection_for_every_pack_target() {
        [
            "all", "apple", "android", "kmp", "wasm", "java", "python", "dart", "csharp", "c",
        ]
        .into_iter()
        .for_each(|target| {
            let default = Cli::try_parse_from(["boltffi", "pack", target])
                .unwrap_or_else(|error| panic!("pack {target} should parse: {error}"));
            let enabled = Cli::try_parse_from(["boltffi", "pack", target, "--regenerate"])
                .unwrap_or_else(|error| panic!("pack {target} --regenerate should parse: {error}"));
            let disabled =
                Cli::try_parse_from(["boltffi", "pack", target, "--regenerate", "false"])
                    .unwrap_or_else(|error| {
                        panic!("pack {target} --regenerate false should parse: {error}")
                    });

            assert!(matches!(
                default.command,
                Commands::Pack {
                    regenerate: true,
                    ..
                }
            ));
            assert!(matches!(
                enabled.command,
                Commands::Pack {
                    regenerate: true,
                    ..
                }
            ));
            assert!(matches!(
                disabled.command,
                Commands::Pack {
                    regenerate: false,
                    ..
                }
            ));
        });
    }

    #[test]
    fn cli_rejects_removed_java_legacy_flag() {
        assert!(Cli::try_parse_from(["boltffi", "pack", "java", "--legacy"]).is_err());
    }

    #[test]
    fn cli_parses_pack_android_experimental_flag() {
        let cli = Cli::try_parse_from(["boltffi", "pack", "android", "--experimental"])
            .expect("cli parse should succeed");

        assert!(matches!(
            cli.command,
            Commands::Pack {
                deny_skipped: _,
                target: PackTargetArg::Android {
                    experimental: true,
                    ..
                },
                ..
            }
        ));
    }

    #[test]
    fn cli_parses_pack_kmp_experimental_flag() {
        let cli = Cli::try_parse_from(["boltffi", "pack", "kmp", "--experimental"])
            .expect("cli parse should succeed");

        assert!(matches!(
            cli.command,
            Commands::Pack {
                deny_skipped: _,
                target: PackTargetArg::Kmp {
                    experimental: true,
                    ..
                },
                ..
            }
        ));
    }

    #[test]
    fn cli_parses_pack_python_experimental_flag() {
        let cli = Cli::try_parse_from(["boltffi", "pack", "python", "--experimental"])
            .expect("cli parse should succeed");

        assert!(matches!(
            cli.command,
            Commands::Pack {
                deny_skipped: _,
                target: PackTargetArg::Python {
                    experimental: true,
                    ..
                },
                ..
            }
        ));
    }

    #[test]
    fn cli_parses_pack_python_interpreter_matrix() {
        let cli = Cli::try_parse_from([
            "boltffi",
            "pack",
            "python",
            "--python",
            "python3.12",
            "--python",
            "python3.13",
        ])
        .expect("cli parse should succeed");

        assert!(matches!(
            cli.command,
            Commands::Pack {
                deny_skipped: _,
                target: PackTargetArg::Python {
                    python_interpreters,
                    ..
                },
                ..
            } if python_interpreters == vec!["python3.12".to_string(), "python3.13".to_string()]
        ));
    }

    #[test]
    fn release_all_requires_java_environment_validation_when_enabled() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.java.jvm]
enabled = true
"#,
        );

        assert!(release_requires_java_environment_validation(
            &config,
            Some(BuildPlatformArg::All)
        ));
        assert!(release_requires_java_environment_validation(&config, None));
    }

    #[test]
    fn release_platform_filter_skips_java_environment_validation_for_non_all_platforms() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.java.jvm]
enabled = true
"#,
        );

        assert!(!release_requires_java_environment_validation(
            &config,
            Some(BuildPlatformArg::Apple)
        ));
        assert!(!release_requires_java_environment_validation(
            &config,
            Some(BuildPlatformArg::Android)
        ));
        assert!(!release_requires_java_environment_validation(
            &config,
            Some(BuildPlatformArg::Wasm)
        ));
    }

    #[test]
    fn release_check_options_scope_to_requested_platform() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.apple]
enabled = true

[targets.android]
enabled = true

[targets.wasm]
enabled = true

[targets.dart]
enabled = true

[targets.dart_web]
enabled = false
"#,
        );

        let wasm_plans = release_check_plans(&config, Some(BuildPlatformArg::Wasm), &[]);
        assert_eq!(wasm_plans.len(), 1);
        assert!(!wasm_plans[0].apple);
        assert!(!wasm_plans[0].android);
        assert!(wasm_plans[0].wasm);

        let android_plans = release_check_plans(&config, Some(BuildPlatformArg::Android), &[]);
        assert_eq!(android_plans.len(), 1);
        assert!(!android_plans[0].apple);
        assert!(android_plans[0].android);
        assert!(!android_plans[0].wasm);

        let apple_plans = release_check_plans(&config, Some(BuildPlatformArg::Apple), &[]);
        assert_eq!(apple_plans.len(), 1);
        assert!(apple_plans[0].apple);
        assert!(!apple_plans[0].android);
        assert!(!apple_plans[0].wasm);

        let dart_plans = release_check_plans(&config, Some(BuildPlatformArg::Dart), &[]);
        assert_eq!(dart_plans.len(), 1);
        assert!(!dart_plans[0].apple);
        assert!(!dart_plans[0].android);
        assert!(!dart_plans[0].wasm);

        let all_plans = release_check_plans(&config, None, &[]);
        assert_eq!(all_plans.len(), 1);
        assert!(all_plans[0].apple);
        assert!(all_plans[0].android);
        assert!(all_plans[0].wasm);
    }

    #[test]
    fn release_check_options_include_wasm_for_unified_dart_web() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.apple]
enabled = false

[targets.android]
enabled = false

[targets.wasm]
enabled = false

[targets.dart]
enabled = true

[targets.dart_web]
enabled = true
"#,
        );

        let dart_plans = release_check_plans(&config, Some(BuildPlatformArg::Dart), &[]);
        assert_eq!(dart_plans.len(), 1);
        assert!(!dart_plans[0].apple);
        assert!(!dart_plans[0].android);
        assert!(dart_plans[0].wasm);
        assert!(dart_plans[0].wasm_target_triple.is_some());
    }

    #[test]
    fn release_check_plans_check_dart_native_and_wasm_with_separate_toolchains() {
        let config = parse_config(
            r#"
experimental = ["dart", "dart_web"]

[package]
name = "mylib"

[targets.apple]
enabled = false

[targets.android]
enabled = false

[targets.wasm]
enabled = true
cargo_args = ["+wasm-toolchain"]

[targets.dart]
enabled = true
cargo_args = ["+native-toolchain"]

[targets.dart_web]
enabled = true
"#,
        );

        let dart_plans = release_check_plans(&config, Some(BuildPlatformArg::Dart), &[]);
        assert_eq!(dart_plans.len(), 2);
        assert_eq!(
            dart_plans[0].toolchain_selector.as_deref(),
            Some("+native-toolchain")
        );
        assert!(!dart_plans[0].wasm);
        assert_eq!(
            dart_plans[1].toolchain_selector.as_deref(),
            Some("+wasm-toolchain")
        );
        assert!(dart_plans[1].wasm);
        assert!(dart_plans[1].wasm_target_triple.is_some());
    }

    #[test]
    fn release_check_options_preserve_selected_toolchain() {
        let host_only_config = parse_config(
            r#"
[package]
name = "mylib"

[targets.apple]
enabled = false

[targets.android]
enabled = false

[targets.wasm]
enabled = false

[targets.python]
enabled = true
"#,
        );

        let cli_args = vec!["+1.95.0".to_string(), "--locked".to_string()];
        let host_plans = release_check_plans(&host_only_config, None, &cli_args);
        assert_eq!(host_plans.len(), 1);
        assert_eq!(host_plans[0].toolchain_selector.as_deref(), Some("+1.95.0"));

        let target_scoped_config = parse_config(
            r#"
[package]
name = "mylib"

[targets.apple]
enabled = true
cargo_args = ["+nightly"]

[targets.android]
enabled = false

[targets.wasm]
enabled = false
"#,
        );
        let apple_plans =
            release_check_plans(&target_scoped_config, Some(BuildPlatformArg::Apple), &[]);
        assert_eq!(apple_plans.len(), 1);
        assert_eq!(
            apple_plans[0].toolchain_selector.as_deref(),
            Some("+nightly")
        );

        let c_only_config = parse_config(
            r#"
experimental = ["c"]

[package]
name = "mylib"

[targets.apple]
enabled = false

[targets.android]
enabled = false

[targets.wasm]
enabled = false

[targets.c]
enabled = true
cargo_args = ["+c-toolchain"]
"#,
        );
        let c_plans = release_check_plans(&c_only_config, None, &[]);
        assert_eq!(c_plans.len(), 1);
        assert_eq!(
            c_plans[0].toolchain_selector.as_deref(),
            Some("+c-toolchain")
        );

        let ruby_only_config = parse_config(
            r#"
experimental = ["ruby"]

[package]
name = "mylib"

[targets.apple]
enabled = false

[targets.android]
enabled = false

[targets.wasm]
enabled = false

[targets.ruby]
enabled = true
cargo_args = ["+ruby-toolchain"]
"#,
        );
        let ruby_plans = release_check_plans(&ruby_only_config, None, &[]);
        assert_eq!(ruby_plans.len(), 1);
        assert_eq!(
            ruby_plans[0].toolchain_selector.as_deref(),
            Some("+ruby-toolchain")
        );
    }

    #[test]
    fn release_generate_targets_scope_to_requested_platform() {
        let config = parse_config(
            r#"
experimental = ["dart", "dart_web"]

[package]
name = "mylib"

[targets.apple]
enabled = true

[targets.android]
enabled = true

[targets.wasm]
enabled = true

[targets.dart]
enabled = true

[targets.dart_web]
enabled = true
"#,
        );

        let apple_targets = release_generate_targets(&config, Some(BuildPlatformArg::Apple));
        assert!(matches!(apple_targets.as_slice(), [GenerateTarget::Swift]));

        let android_targets = release_generate_targets(&config, Some(BuildPlatformArg::Android));
        assert!(matches!(
            android_targets.as_slice(),
            [GenerateTarget::Kotlin]
        ));

        let wasm_targets = release_generate_targets(&config, Some(BuildPlatformArg::Wasm));
        assert!(matches!(
            wasm_targets.as_slice(),
            [GenerateTarget::Typescript]
        ));

        let dart_targets = release_generate_targets(&config, Some(BuildPlatformArg::Dart));
        assert!(matches!(
            dart_targets.as_slice(),
            [
                GenerateTarget::Dart,
                GenerateTarget::Typescript,
                GenerateTarget::DartWeb
            ]
        ));

        let all_targets = release_generate_targets(&config, None);
        assert!(matches!(all_targets.as_slice(), [GenerateTarget::All]));
    }

    #[test]
    fn check_plans_group_multi_platform_checks_by_target_toolchain() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.apple]
enabled = true
cargo_args = ["+apple-toolchain"]

[targets.android]
enabled = true
cargo_args = ["+apple-toolchain"]

[targets.wasm]
enabled = true
cargo_args = ["+wasm-toolchain"]
"#,
        );

        let split_plans = super::check_plans(Some(&config), true, true, false, true, &[]);
        assert_eq!(split_plans.len(), 2);
        assert!(split_plans[0].fix);
        assert!(split_plans[0].apple);
        assert!(!split_plans[0].android);
        assert!(!split_plans[0].wasm);
        assert_eq!(
            split_plans[0].toolchain_selector.as_deref(),
            Some("+apple-toolchain")
        );
        assert!(split_plans[1].fix);
        assert!(!split_plans[1].apple);
        assert!(!split_plans[1].android);
        assert!(split_plans[1].wasm);
        assert_eq!(
            split_plans[1].toolchain_selector.as_deref(),
            Some("+wasm-toolchain")
        );

        let merged_plans = super::check_plans(Some(&config), false, true, true, false, &[]);
        assert_eq!(merged_plans.len(), 1);
        assert!(!merged_plans[0].fix);
        assert!(merged_plans[0].apple);
        assert!(merged_plans[0].android);
        assert!(!merged_plans[0].wasm);
        assert_eq!(
            merged_plans[0].toolchain_selector.as_deref(),
            Some("+apple-toolchain")
        );

        let cli_override = vec!["+review-local".to_string()];
        let no_config_plans = super::check_plans(None, true, true, false, true, &cli_override);
        assert_eq!(no_config_plans.len(), 1);
        assert!(no_config_plans[0].fix);
        assert!(no_config_plans[0].apple);
        assert!(no_config_plans[0].wasm);
        assert_eq!(
            no_config_plans[0].toolchain_selector.as_deref(),
            Some("+review-local")
        );
    }

    #[test]
    fn check_plans_preserve_diagnostic_fallbacks_for_disabled_targets() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.apple]
enabled = false
ios_architectures = []
simulator_architectures = []
include_macos = false

[targets.android]
enabled = false
architectures = []
"#,
        );

        let plans = super::check_plans(Some(&config), false, true, true, false, &[]);
        assert_eq!(plans.len(), 1);
        assert_eq!(
            plans[0].apple_targets,
            crate::target::RustTarget::ALL_IOS.to_vec()
        );
        assert_eq!(
            plans[0].android_targets,
            crate::target::RustTarget::ALL_ANDROID.to_vec()
        );
    }

    #[test]
    fn release_check_plans_use_generate_args_for_kmp_only_release() {
        let config = parse_config(
            r#"
experimental = ["kotlin_multiplatform"]

[package]
name = "mylib"

[cargo.command_args]
generate = ["+1.95.0"]

[targets.apple]
enabled = false

[targets.android]
enabled = false

[targets.wasm]
enabled = false

[targets.kotlin_multiplatform]
enabled = true
"#,
        );

        let plans = super::release_check_plans(&config, None, &[]);
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].toolchain_selector.as_deref(), Some("+1.95.0"));
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CliError {
    #[error(transparent)]
    LibraryCargoArgs(#[from] boltffi_bindgen::cargo::LibraryCargoArgsError),

    #[error("config error: {0}")]
    Config(Box<ConfigError>),

    #[error("config file not found: {0}")]
    ConfigNotFound(PathBuf),

    #[error("environment check failed")]
    EnvironmentCheckFailed,

    #[error("command failed: {command}")]
    CommandFailed {
        command: String,
        status: Option<i32>,
    },

    #[error("failed to create directory {path}")]
    CreateDirectoryFailed {
        path: PathBuf,
        source: std::io::Error,
    },

    #[error("failed to copy file from {from} to {to}")]
    CopyFailed {
        from: PathBuf,
        to: PathBuf,
        source: std::io::Error,
    },

    #[error("failed to read file {path}")]
    ReadFailed {
        path: PathBuf,
        source: std::io::Error,
    },

    #[error("failed to write file {path}")]
    WriteFailed {
        path: PathBuf,
        source: std::io::Error,
    },

    #[error("file not found: {0}")]
    FileNotFound(PathBuf),

    #[error("unsupported language: {0}")]
    UnsupportedLanguage(String),

    #[error("verification error: {0}")]
    VerifyError(String),

    #[error(transparent)]
    Pack(#[from] PackError),

    #[error(transparent)]
    Wasm(#[from] crate::pack::wasm::Error),

    #[error(transparent)]
    AndroidToolchain(#[from] AndroidToolchainError),
}

impl From<ConfigError> for CliError {
    fn from(error: ConfigError) -> Self {
        Self::Config(Box::new(error))
    }
}

pub type Result<T> = std::result::Result<T, CliError>;
