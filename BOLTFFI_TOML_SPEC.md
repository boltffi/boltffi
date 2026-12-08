# `boltffi.toml` specification

`boltffi.toml` configures `boltffi` code generation and packaging. The CLI reads it from the current working directory.

This document is normative. It defines schema, defaults, validation rules, and command semantics. For walkthroughs and usage examples, see [BOLTFFI_TOML_GUIDE.md](BOLTFFI_TOML_GUIDE.md).

## Minimal example

```toml
[package]
name = "mylib"
```

Everything else is optional with defaults.

## Path and placeholder rules

Path fields are **project-root-relative** unless they are absolute paths or a section explicitly defines a different base path. This applies to `output`, `artifact_path`, and other path fields.

Placeholder references like `{package.crate}` follow these fallback rules:
- `{package.crate}` resolves to `package.crate` if set, otherwise `package.name`.
- `{package.version}` resolves to `package.version` if set, otherwise read from `Cargo.toml`.
- `{package.license}` and `{package.repository}` resolve to their respective fields, or empty string if unset.

## Top-level

### `experimental` (optional)

List of experimental targets or features that are explicitly enabled.

```toml
experimental = ["typescript.async_streams"]
```

- Type: array of strings
- Default: `[]`
- Format: `"target"` or `"target.feature"`
- CLI `--experimental` flag includes experimental targets for that command

Experimental targets:
- `dart`
- `kotlin_multiplatform`
- `ruby`

Experimental features:
- `typescript.async_streams`

### `[package]` (required)

- `name` (string): Logical name used for default module/class naming.
- `crate` (string, optional): Rust crate name to build if different from `name`.
- `version` (string, optional): Package version.
  - Default: read from `Cargo.toml`
- `description` (string, optional): Package description.
- `license` (string, optional): Package license identifier.
- `repository` (string, optional): Repository URL.

### `[cargo]` (optional)

Extra arguments for the `cargo` invocations `boltffi` runs.

- `global_args` (array of strings): Arguments for every cargo invocation.
  - Default: `[]`
- `command_args` (table of string arrays): Arguments keyed by `boltffi` command. `build` applies to `boltffi build` and `boltffi pack`; `build` and `generate` both apply to `boltffi generate`.
  - Default: `{}`

Each `[targets.<name>]` table listed below also accepts `cargo_args` (array of strings, default `[]`), applied wherever that target builds:

| Table | Commands |
|-------|----------|
| `[targets.apple]` | `generate swift`, `build apple`, `pack apple` |
| `[targets.android]` | `generate kotlin`, `build android`, `pack android` |
| `[targets.kotlin_multiplatform]` | `generate kmp`, `pack kmp` |
| `[targets.java]` | `generate java`, `pack java` |
| `[targets.wasm]` | `generate typescript`, `build wasm`, `pack wasm` |
| `[targets.dart]` | `generate dart`, `build dart`, `pack dart` |
| `[targets.python]` | `generate python`, `pack python` |
| `[targets.csharp]` | `generate csharp`, `pack csharp` |
| `[targets.c]` | `generate c`, `pack c` |
| `[targets.ruby]` | `generate ruby`, `pack ruby` |

`generate all`, `build all`, `pack all`, and `release` apply each target's `cargo_args` to that target only.

Some commands read a table other than the one their output suggests:

- `generate header` reads no target table and uses only the `[cargo]` arguments. `pack android` passes `[targets.android].cargo_args` to its header step.
- `generate kotlin` and `pack android` use `[targets.android]`.
- `pack kmp` builds its Android libraries with `[targets.kotlin_multiplatform].cargo_args`, not `[targets.android]`.
- `generate java` and `pack java` use `[targets.java]`, including for the Android output under `[targets.java.android]`.

`cargo_args` is read only from the top-level tables above. Unknown keys in target tables are ignored, so `cargo_args` under a nested table such as `[targets.android.kotlin]` has no effect.

Arguments are passed in this order: `global_args`, `command_args`, the target's `cargo_args`, then the CLI `--cargo-arg` values.

```toml
[cargo]
global_args = ["--locked"]

[targets.python]
enabled = true
cargo_args = ["--no-default-features", "--features=python"]
```

## Targets

All platform-specific configuration lives under `[targets.*]`. Each target can be independently enabled or disabled.

## Apple

### `[targets.apple]` (optional)

- `enabled` (bool): Whether this target is active.
  - Default: `true`
- `output` (path): Apple artifact root directory.
  - Default: `dist/apple`
- `deployment_target` (string): iOS deployment target (major.minor).
  - Default: `16.0`
- `include_macos` (bool): Whether `boltffi pack apple` also builds macOS targets.
  - Default: `false`
- `ios_architectures` (`["arm64"]`, optional): iOS device slices to build/package.
  - Default: `["arm64"]`
  - Set to `[]` to exclude device slices, as long as at least one Apple slice remains enabled overall
- `simulator_architectures` (`["arm64", "x86_64"]`, optional): iOS Simulator slices to build/package.
  - Default: `["arm64", "x86_64"]`
  - Set to `[]` to exclude simulator slices, as long as at least one Apple slice remains enabled overall
- `macos_architectures` (`["arm64", "x86_64"]`, optional): macOS slices to build/package when `include_macos = true`.
  - Default: `["arm64", "x86_64"]`
  - Set to `[]` to exclude macOS slices, as long as at least one Apple slice remains enabled overall
  - Ignored unless `include_macos = true`

### `[targets.apple.swift]` (optional)

- `module_name` (string, optional): Swift module name for generated bindings.
  - Default: `PascalCase(package.name)`
- `output` (path, optional): Where Swift bindings are generated.
  - Default: `{targets.apple.output}/Sources`
- `ffi_module_name` (string, optional): Name of the FFI module imported by Swift bindings.
  - Default: `{xcframework_name}FFI`
- `tools_version` (string, optional): SwiftPM tools version emitted in `Package.swift`.
  - Default: `5.9`
- `error_style` (`throwing` | `result`): Error surface style in generated Swift.
  - Default: `throwing`

### `[targets.apple.swift.type_mappings]` (optional)

Maps custom types to native Swift types. When a custom type has a mapping, the generated Swift code uses the native type instead of a typealias, with automatic conversion at the wire boundary.

Each mapping is a table with:
- `type` (string, required): The native Swift type to use (e.g., `UUID`, `URL`).
- `conversion` (string, required): The conversion strategy. One of:
  - `uuid_string`: String ↔ UUID (`UUID(uuidString:)` / `.uuidString`)
  - `url_string`: String ↔ URL (`URL(string:)` / `.absoluteString`)

Example:
```toml
[targets.apple.swift.type_mappings]
ItemId = { type = "UUID", conversion = "uuid_string" }
```

### `[targets.apple.xcframework]` (optional)

- `output` (path, optional): Where `{Name}.xcframework` and `{Name}.xcframework.zip` are written.
  - Default: `{targets.apple.output}`
- `name` (string, optional): xcframework base name.
  - Default: `{targets.apple.swift.module_name}`

### `[targets.apple.spm]` (optional)

- `output` (path, optional): Directory where `Package.swift` is written.
  - Default: `{targets.apple.output}`
- `distribution` (`local` | `remote`): Whether `Package.swift` points at a local `.xcframework` or a remote release `.zip`.
  - Default: `local`
- `repo_url` (string, conditional): Base URL for remote releases. Required when `distribution = "remote"`.
- `layout` (`bundled` | `split` | `ffi-only`): SwiftPM layout.
  - Default: `ffi-only`
- `package_name` (string, optional): SwiftPM package name override.
  - Default:
    - `layout = "split"`: `{module_name}FFI`
    - otherwise: `{module_name}`
- `wrapper_sources` (path, optional): Swift target sources path used by `layout = "bundled"`.
  - Interpretation: **relative to `targets.apple.spm.output`** when not absolute.
  - Default: `Sources`
- `skip_package_swift` (bool, optional): Skip generating `Package.swift`.
  - Default: `false`

Generated Apple packages include an `FFI/` C target for module discovery. Keep
this directory with `Package.swift`, including when publishing remote packages.
The target exposes the FFI module and depends on an internal `{ffi_module_name}Binary`
target. Static XCFramework headers contain `{ffi_module_name}.modulemap` so separate
libraries can share Xcode's build products directory. The generated package supplies
the discoverable module map to downstream Swift targets, including Xcode's explicit
module scanner. Consumers of a bare XCFramework or a hand-written manifest must
configure module discovery themselves.

### `[targets.apple.debug_symbols]` (optional)

Debug information for Apple slice libraries collected by `boltffi pack apple`.

- `enabled` (bool): Preserve and validate debug information in packaged Apple libraries.
  - Default: `false`
  - Validation: release-like packaging profiles must enable Cargo debuginfo or packaging fails
- `standalone_archive` (bool): Emit a companion debug-symbol archive alongside Apple packaging output.
  - Default: `true`
- `output` (path, optional): Directory where the debug-symbol archive is written.
  - Default: `{targets.apple.output}/symbols`
- `format` (`zip`): Archive format.
  - Default: `zip`
- `bundle` (`unstripped`): Bundle kind for the archived payloads.
  - Default: `unstripped`

## Android

### `[targets.android]` (optional)

- `enabled` (bool): Whether this target is active.
  - Default: `true`
- `output` (path): Android artifact root directory.
  - Default: `dist/android`
- `min_sdk` (integer): Android minSdkVersion used for packaging.
  - Default: `24`
- `ndk_version` (string, optional): NDK version hint (used by environment checks).
- `architectures` (array of strings, optional): Android ABIs to build and package.
  - Supported canonical values: `arm64`, `armv7`, `x86_64`, `x86`
  - Default: all four Android architectures above, in that order
  - Behavior: `boltffi build android`, `boltffi check`, `boltffi doctor`, and
    `boltffi pack android` all resolve against this configured list.
  - `boltffi pack android --no-build` requires one prebuilt Rust static library per configured
    architecture and ignores stale artifacts for unconfigured ABIs. With `--architecture`, it
    requires them only for the selected architectures.
  - `boltffi pack android --architecture <ARCH>` (repeatable) packs only the selected configured
    architectures and keeps the other configured ABIs already in jniLibs. Naming an unconfigured
    architecture is an error.

### `[targets.android.kotlin]` (optional)

- `package` (string, optional): Kotlin package for generated sources.
  - Default: `com.example.{package.name}` (with `-` normalized to `_`)
- `output` (path, optional): Output directory for Kotlin sources and JNI glue.
  - Default: `{targets.android.output}/kotlin`
- `module_name` (string, optional): Kotlin module/object name.
  - Default: `PascalCase(package.name)`
- `library_name` (string, optional): Native library name for `System.loadLibrary`.
  - Default: inferred from the configured package/crate name. The Android load name preserves
    hyphens to match `jniLibs`; the desktop JVM loader uses Cargo-normalized artifact names.
- `desktop_loader` (`bundled` | `system` | `none`): How generated Kotlin loads the native library on non-Android JVMs.
  - Default: `bundled`
  - `bundled`: extract bundled desktop natives when present, otherwise fall back to `System.loadLibrary`
  - `system`: call `System.loadLibrary` on desktop JVMs
  - `none`: skip desktop JVM loading and assume the host process has already loaded the native library
- `desktop_pack.enabled` (bool): Whether `boltffi pack android` also builds
  Kotlin-compatible desktop JNI libraries for the generated Kotlin bindings.
  - Default: `false`
  - Requires `desktop_loader = "bundled"` to produce desktop native resources.
  - Uses `[targets.java.jvm].host_targets` to select desktop host targets.
  - Output: `{desktop_pack.output}/<host-target>/`
- `desktop_pack.output` (path, optional): Directory for packaged desktop JNI libraries and any required Rust shared libraries
  - Default: `{targets.android.output}/desktopJniLibs`
  - Relative paths are resolved from the project root, absolute paths are used directly
  - Each host writes into its `<host-target>/` directory
  - Use an application resource directory or add this output directory to the JVM resource path
  - When the host selection narrows, cleanup removes only this package's native libraries and debug sidecars, other packages and application resources are preserved
- `api_style` (`top_level` | `module_object`): How functions are exposed.
  - Default: `top_level`
- `factory_style` (`constructors` | `companion_methods`): How factory constructors are exposed.
  - Default: `constructors`
- `error_style` (`throwing` | `result`): Error surface style in generated Kotlin.
  - Default: `throwing`

### `[targets.android.kotlin.type_mappings]` (optional)

Maps custom types to native Kotlin/Java types. Same structure as `[targets.apple.swift.type_mappings]`.

Example:
```toml
[targets.android.kotlin.type_mappings]
ItemId = { type = "java.util.UUID", conversion = "uuid_string" }
```

### `[targets.android.header]` (optional)

- `output` (path, optional): Where the generated C header is written (used by Android JNI builds).
  - Default: `{targets.android.output}/include`

### `[targets.android.pack]` (optional)

- `output` (path, optional): Where `boltffi pack android` writes the `jniLibs/` folder.
  - Default: `{targets.android.output}/jniLibs`

### `[targets.android.link]` (optional)

How `boltffi pack android` links each ABI's JNI library.

- `extra_args` (array of strings): Extra arguments for that link, e.g. `["-Wl,-z,max-page-size=16384"]`.
  - Default: `[]`
- `export_c_symbols` (bool): Export the library's `boltffi_*` C symbols beside its JNI entry points.
  Off, it exports only `Java_*`, `JNI_OnLoad` and `JNI_OnUnload`, and the linker drops whatever
  those don't reach.
  - Default: `true`

### `[targets.android.debug_symbols]` (optional)

Debug information for Android JNI libraries collected by `boltffi pack android`.

- `enabled` (bool): Preserve and validate debug information in packaged Android libraries.
  - Default: `false`
  - Validation: release-like packaging profiles must enable Cargo debuginfo or packaging fails
- `standalone_archive` (bool): Emit a companion debug-symbol archive alongside Android packaging output.
  - Default: `true`
- `output` (path, optional): Directory where the debug-symbol archive is written.
  - Default: `{targets.android.output}/symbols`
  - Archive: `{crate_artifact_name}.android.symbols.zip` when a run packs every configured
    architecture. A run with `--architecture` that packs only some of them writes
    `{crate_artifact_name}.android.<abi>.symbols.zip` per packed ABI and removes the combined
    archive.
- `format` (`zip`): Archive format.
  - Default: `zip`
- `bundle` (`unstripped`): Bundle kind for the archived payloads.
  - Default: `unstripped`

## Kotlin Multiplatform

### `[targets.kotlin_multiplatform]` (optional, experimental)

Generates a Kotlin Multiplatform module with `commonMain` declarations and JVM/Android actuals backed by the existing Kotlin/JNI generator. This target currently covers the same JVM-compatible binding surface that can be represented in common Kotlin. Kotlin/Native `cinterop` actuals for iOS/macOS are not generated yet.

- `enabled` (bool): Whether this target is active.
  - Default: `false`
- `output` (path): Kotlin Multiplatform module output directory.
  - Default: `dist/kotlin-multiplatform`
- `package` (string, optional): Kotlin package for generated common and platform sources.
  - Default: same as `[targets.android.kotlin].package`
- `module_name` (string, optional): Kotlin source/module class name.
  - Default: same as `[targets.android.kotlin].module_name`
- `preview_prune_unsupported` (bool): Experimental diagnostic mode that omits unsupported KMP APIs instead of failing generation.
  - Default: `false`
  - When `false`, any unsupported exported API for the selected KMP platform matrix fails generation.
  - When `true`, unsupported APIs are omitted, `boltffi-kmp-support.json` records the admitted and pruned surface, and `boltffi pack kmp` may package the pruned module only when the generated report matches the effective config.

Desktop JVM native resources for `boltffi pack kmp` use `[targets.java.jvm].host_targets`.
`targets.java.jvm.enabled` does not need to be true for KMP packaging to read this shared JVM
host matrix. When omitted, the host matrix defaults to `["current"]`.

## Java

### `[targets.java]` (optional)

- `package` (string, optional): Java package for generated sources.
  - Default: `com.example.{package.name}` (with `-` normalized to `_`)
- `module_name` (string, optional): Java class name for the public API.
  - Default: `PascalCase(package.name)`

### `[targets.java.jvm]` (optional)

Desktop JVM target configuration.

- `enabled` (bool): Whether JVM target is active.
  - Default: `false`
- `output` (path): Output directory for Java sources, JNI glue, and host native outputs.
  - Default: `dist/java`
- `host_targets` (array of strings, optional): Desired desktop native outputs.
  - Supported canonical values: `current`, `darwin-arm64`, `darwin-x86_64`, `linux-x86_64`, `linux-aarch64`, `windows-x86_64`
  - Supported aliases: `darwin-aarch64`, `darwin-x86-64`, `linux-x86-64`, `linux-arm64`, `windows-x86-64`
  - Default: `["current"]`
- `strip_symbols` (bool): Strip symbol tables from packaged desktop JNI libraries for custom named Cargo profiles used with `boltffi pack java`.
  - Default: `false`
  - Currently supported for Darwin and Linux desktop JNI packaging only.
  - Built-in `release` profile strips desktop JNI symbols automatically on Darwin and Linux.
  - Named profiles such as `--profile dist` strip only when this is set to `true`.
  - Diagnostic profiles such as `--profile asan` should normally leave this unset.
  - `windows-x86_64` does not support this option yet; enabling it there returns an error instead of silently doing nothing.
  - Phase 3 behavior: all configured values must resolve to the current host target after `current` expansion and deduping
  - Packaging layout: `boltffi pack java` writes the JNI library to `dist/java/native/<host-target>/` and also keeps a flat current-host `_jni` copy in `dist/java/`
  - `boltffi pack java --no-build` is unsupported in Phase 3; rerun without `--no-build`

### `[targets.java.jvm.debug_symbols]` (optional)

Debug information for desktop JNI libraries collected by `boltffi pack java`.

- `enabled` (bool): Preserve and validate debug information in packaged JVM libraries.
  - Default: `false`
  - Validation: release-like packaging profiles must enable Cargo debuginfo or packaging fails
- `standalone_archive` (bool): Emit a companion debug-symbol archive alongside JVM packaging output.
  - Default: `true`
- `output` (path, optional): Directory where the debug-symbol archive is written.
  - Default: `{targets.java.jvm.output}/symbols`
- `format` (`zip`): Archive format.
  - Default: `zip`
- `bundle` (`unstripped`): Bundle kind for the archived payloads.
  - Default: `unstripped`

### `[targets.java.android]` (optional)

Android target configuration for Java (not Kotlin).

- `enabled` (bool): Whether Android Java target is active.
  - Default: `false`
- `output` (path): Output directory for Java sources.
  - Default: `dist/java/android`
- `min_sdk` (integer): Android minSdkVersion.
  - Default: `24`

## WASM

### `[targets.wasm]` (optional)

- `enabled` (bool): Whether this target is active.
  - Default: `true`
- `triple` (string): Rust target triple.
  - Default: `wasm32-unknown-unknown`
- `profile` (`debug` | `release`): Build profile.
  - Default: `release`
- `output` (path): WASM artifact root directory.
  - Default: `dist/wasm`
- `artifact_path` (path, optional): Project-root-relative path to built `.wasm` file.
  - Default: `target/{triple}/{profile}/{package.crate}.wasm`

### `[targets.wasm.optimize]` (optional)

Controls `wasm-opt` optimization pass after build.

- `enabled` (bool): Whether to run `wasm-opt`.
  - Default: `true` for release, `false` for debug
- `level` (`0` | `1` | `2` | `3` | `4` | `s` | `z`): Optimization level.
  - Default: `s`
- `strip_debug` (bool): Remove debug information.
  - Default: `true`
- `on_missing` (`error` | `warn` | `skip`): Behavior when `wasm-opt` is not installed.
  - Default: `error`

### `[targets.wasm.typescript]` (optional)

- `output` (path, optional): Where TypeScript bindings are generated.
  - Default: `{targets.wasm.output}/pkg`
- `runtime_package` (string, optional): Import path for the BoltFFI runtime.
  - Default: `@boltffi/runtime`
- `module_name` (string, optional): Base name for generated files.
  - Default: normalized `{package.name}`
- `source_map` (bool, optional): Generate source maps.
  - Default: `true`

### `[targets.wasm.typescript.type_mappings]` (optional)

Maps custom types to native TypeScript types. Same structure as `[targets.apple.swift.type_mappings]`.

Example:
```toml
[targets.wasm.typescript.type_mappings]
ItemId = { type = "string", conversion = "uuid_string" }
```

### `[targets.wasm.npm]` (optional)

Controls npm package generation in `boltffi pack wasm`.

- `package_name` (string, required for pack): npm package name with optional scope.
- `output` (path, optional): Where the npm package is assembled.
  - Default: `{targets.wasm.typescript.output}`
- `targets` (array of `bundler` | `web` | `nodejs`): Which loader entrypoints to generate.
  - Default: all three
  - Validation: must be non-empty
- `generate_package_json` (bool): Generate `package.json`.
  - Default: `true`
- `generate_readme` (bool): Generate `README.md` scaffold.
  - Default: `true`
- `version` (string, optional): Package version.
  - Default: `{package.version}` or from `Cargo.toml`
- `license` (string, optional): Package license.
  - Default: `{package.license}`
- `repository` (string, optional): Package repository URL.
  - Default: `{package.repository}`

## Python

### `[targets.python]` (optional)

- `enabled` (bool), whether Python generation and packaging are active.
  - Default, `false`
- `output` (path), Python artifact root directory.
  - Default, `dist/python`
  - `boltffi generate python` writes the Python package sources, type stubs, `py.typed`, the generated CPython bridge source, `pyproject.toml`, and `setup.py` under this directory.
  - `boltffi pack python` stages the host Rust shared library into the package directory and writes wheels under `[targets.python.wheel].output`.
- `module_name` (string, optional), Python import package name.
  - Default, Cargo artifact name normalized as a Python module identifier.
  - Validation, must be a valid Python identifier and must not be a Python keyword.

### `[targets.python.wheel]` (optional)

- `output` (path, optional), directory where `boltffi pack python` writes `.whl` files.
  - Default, `{targets.python.output}/wheelhouse`
  - Validation, must not be the same as `targets.python.output`, contain it, or sit inside the generated Python package directory.
- `interpreters` (array of strings, optional), Python interpreter commands or paths used to build the wheel matrix.
  - Default, first available `python3` or `python` on the host.
  - Validation, must be non-empty when provided, must not contain empty values, and duplicate entries are rejected after trimming.
  - Each interpreter must have pip support and must resolve to Python 3.10 or newer.

`boltffi pack python --python <interpreter>` overrides `[targets.python.wheel].interpreters` for that command. Python packaging targets the current host interpreter ABI and rejects explicit Cargo target selection because the wheel tag and compiled CPython extension must match the selected host interpreter.

## C#

### `[targets.csharp]` (optional)

- `enabled` (bool): Whether C# generation and packaging are active.
  - Default: `false`
- `output` (path): C# artifact root directory.
  - Default: `dist/csharp`
  - `boltffi generate csharp` writes `.cs` files directly here.
  - `boltffi pack csharp` writes generated sources under `{output}/src`, native assets under `{output}/runtimes/<rid>/native`, and a generated project file at `{output}/BoltFFI.CSharp.csproj`.
- `namespace` (string, optional): C# namespace for generated sources.
  - Default: PascalCase of `{package.crate}` (or `{package.name}` when `package.crate` is unset).
  - Must be dot-separated C# identifiers, for example `CounterApp.Shared`.
- `module_class` (string, optional): C# class containing generated free functions and constants.
  - Default: PascalCase of the Rust crate name, preserving the existing API.
  - Must be a C# identifier and must not conflict with an exported type, generated companion/runtime type, or `NativeMethods`.
  - Its output filename must not differ from an exported type's filename only by case, so generation is safe on case-insensitive filesystems.
  - For a crate named `demo` exporting a `Demo` record, set `module_class = "DemoApi"` to generate `DemoApi.MakeDemo()` alongside the `Demo` record.
- `package_id` (string, optional): NuGet package ID.
  - Default: `{package.name}`
- `target_framework` (string, optional): Target framework for the generated NuGet package project.
  - Default: `net10.0`
  - Also selects what the generated C# may rely on. `net9.0` and newer generate for modern .NET with no polyfills. `net8.0`, `net5.0`–`net7.0`, `netcoreapp3.0`, `netcoreapp3.1`, and `netstandard2.1` avoid APIs added in newer .NET releases and emit `BoltFFI.Polyfills.cs` with only the compiler attributes that framework lacks, with no extra NuGet package references. `net461`, `net462`, `net47`, `net471`, `net472`, `net48`, `net481` and `netstandard2.0` generate for .NET Framework: the project references `Microsoft.Bcl.AsyncInterfaces`, `System.Memory`, `System.Threading.Tasks.Extensions` and `System.ValueTuple`, and `BoltFFI.Polyfills.cs` is emitted.
  - `net45`, `net451`, `net452` and `net46` generate for .NET Framework 4.5: the project references only `System.ValueTuple`, `BoltFFI.Polyfills.cs` is emitted, and streams are skipped because `IAsyncEnumerable` is unavailable. Skipped declarations are reported in the generation coverage summary, and `--deny-skipped` turns them into an error.
  - Other values are rejected.
- `target_frameworks` (array of strings, optional): Several target frameworks for one multi-targeted project, e.g. `["net461", "net8.0"]`. Mutually exclusive with `target_framework`.
  - Each entry accepts the same values as `target_framework`; entries must be unique.
  - The C# is generated once, for the most restrictive entry, so the same sources compile for every framework. Compatibility package references are added only for the .NET Framework entries.
- `package_output` (path, optional): Directory where `boltffi pack csharp` writes `.nupkg` files.
  - Default: `{targets.csharp.output}/packages`
- `runtime_identifiers` (array of strings, optional): Desired .NET native runtime asset outputs.
  - Supported canonical values: `current`, `osx-arm64`, `osx-x64`, `linux-x64`, `linux-arm64`, `win-x86`, `win-x64`, `win-arm64`
  - Supported aliases: `darwin-arm64`, `darwin-x86_64`, `linux-x86_64`, `linux-aarch64`, `windows-x86`, `win-i686`, `windows-x86_64`, `windows-arm64`, `windows-aarch64`, `win-aarch64`
  - Default: `["current"]`
  - Behavior: `current` resolves to the active host RID, repeated values are deduped after resolution, and native libraries are packaged under NuGet `runtimes/{rid}/native/`.
  - `--no-build`: skips cross-host build toolchain validation and reuses existing artifacts from `target/{rust-target-triple}/{profile}/`.
  - With `--no-build`, `win-x86` defaults to `i686-pc-windows-msvc`, `win-x64` defaults to `x86_64-pc-windows-msvc` and `win-arm64` defaults to `aarch64-pc-windows-msvc`; configure Cargo `build.target` to use another architecture-compatible Windows Rust target.

### `[targets.csharp.nuget]` (optional)

Controls NuGet metadata rendered into the generated `BoltFFI.CSharp.csproj` during `boltffi pack csharp`.

- `title` (string, optional): NuGet `Title`.
- `authors` (array of strings, optional): NuGet `Authors`, rendered as a semicolon-separated MSBuild value.
- `owners` (array of strings, optional): MSBuild `Owners`, rendered as a semicolon-separated value.
- `project_url` (string, optional): NuGet `PackageProjectUrl`.
- `repository_url` (string, optional): NuGet `RepositoryUrl`.
  - Default: `{package.repository}` or from `Cargo.toml`.
- `repository_type` (string, optional): NuGet `RepositoryType`, for example `git`.
- `license_expression` (string, optional): NuGet `PackageLicenseExpression`.
  - Default: `{package.license}` or from `Cargo.toml`.
- `icon` (path, optional): Source path to a package icon file.
  - Renders `PackageIcon` using the file name and includes the file at the NuGet package root.
- `readme` (path, optional): Source path to a package readme file.
  - Renders `PackageReadmeFile` using the file name and includes the file at the NuGet package root.
- `tags` (array of strings, optional): NuGet `PackageTags`, rendered as a semicolon-separated MSBuild value.
- `release_notes` (string, optional): NuGet `PackageReleaseNotes`.
- `require_license_acceptance` (bool, optional): NuGet `PackageRequireLicenseAcceptance`.

`[package].description` continues to render as NuGet `Description` when set, and `targets.csharp.package_id` continues to render as NuGet `PackageId`.

`boltffi pack csharp` rejects explicit Cargo `--target` passthrough args because the native asset matrix is controlled by `targets.csharp.runtime_identifiers`. Current-host packaging works on `osx-arm64`, `osx-x64`, `linux-x64`, `linux-arm64`, `win-x86`, `win-x64`, and `win-arm64`. Windows hosts can build every Windows architecture when the corresponding Rust target and Visual Studio C++ components are installed. Other unsupported host/target pairs fail during preflight.

## Apple SwiftPM layouts

`boltffi pack apple` always produces an xcframework (unless `--spm-only`) and can generate `Package.swift` (unless `--xcframework-only`).

**Swift output precedence:** When running `boltffi generate swift` standalone, bindings are written to `[targets.apple.swift].output`. When running `boltffi pack apple`, output location is layout-specific:
- `ffi-only`: write to `{spm.output}/Sources/BoltFFIGenerated/{module_name}.swift`
- `bundled`: write to `{spm.output}/{spm.wrapper_sources}/BoltFFIGenerated/{module_name}.swift`
- `split`: write to `{swift.output}/BoltFFIGenerated/{module_name}.swift`

### `layout = "ffi-only"`

Generates a standalone SwiftPM package containing:

- a binary target `{XcframeworkName}FFI`
- a Swift target `{module_name}` that depends on that binary target
- generated bindings in `{spm.output}/Sources/BoltFFIGenerated/{module_name}.swift`

### `layout = "bundled"`

Generates `Package.swift` that points the Swift target at your existing wrapper sources directory.

- Set `spm.wrapper_sources` to the wrapper target's source directory.
- Generated bindings go into `{spm.output}/{spm.wrapper_sources}/BoltFFIGenerated/{module_name}.swift`.

### `layout = "split"`

Generates a binary-only SwiftPM package intended to be depended on by a separate wrapper package.

- `Package.swift` exposes only the binary target `{XcframeworkName}FFI`.
- Generated Swift bindings are written to `{swift.output}/BoltFFIGenerated/{module_name}.swift` so you can include them in your wrapper target.
## C

### `[targets.c]` (experimental, optional)

Enable C with `--experimental` or `experimental = ["c"]` at the top level.

- `enabled` (bool): Whether C generation and packaging are active.
  - Default: `false`
- `output` (path): C package root.
  - Default: `dist/c`
  - `generate c` writes `{output}/boltffi.h`.
  - `pack c` writes the public header under `include/`, native binaries under
    `lib/`, CMake metadata under `lib/cmake/<library>/`, and pkg-config files
    under `lib/pkgconfig/`.

The header and build-system package name follow `package.crate_name`, falling
back to `package.name`. Native binaries retain the selected Cargo library target's
name. Metadata uses `package.version` or the selected Cargo package's version.

`pack c` requires both `cdylib` and `staticlib` crate types and builds for the
current host. It generates shared and static CMake targets and pkg-config files;
Meson can consume the pkg-config metadata. Static dependencies come from the Rust
build. `--no-build` reuses the header, artifacts, and cached link metadata from a
previous C package build.

See [C linking and ownership](https://www.boltffi.dev/docs/c) for consumption and
[experimental C limits](https://www.boltffi.dev/docs/experimental#c) for the
remaining API restrictions.

## Ruby

### `[targets.ruby]` (experimental, optional)

Enable Ruby with `--experimental` or `experimental = ["ruby"]` at the top level.

The generated gem requires Ruby 3.3 or later.

- `enabled` (bool): Whether Ruby generation and packaging are active.
  - Default: `false`
- `output` (path): Gem source root.
  - Default: `dist/ruby`
  - `generate ruby` deletes `{output}/ext/<stem>/`, then writes the extension
    sources and `extconf.rb` there. It writes the starter files `{output}/<gem>.gemspec`
    and `{output}/lib/<stem>.rb` only when they are missing. The gem author
    owns the starter files after that. One case differs: BoltFFI replaces a
    starter file from BoltFFI 0.32 and prints a warning. That file has the
    line `# Generated by BoltFFI. Do not edit.` in its header. The 0.32
    gemspec names a platform and leaves out the crate source, so a gem from
    that gemspec fails at install.
  - `pack ruby` also copies the crate folder into `{output}/ext/<stem>/crate/`.
    A later `generate ruby` deletes that copy, so run `pack ruby` before
    `gem build`.
- `gem_name` (string, optional): Gem name in RubyGems syntax.
  - Default: `{package.name}`
  - The extension stem `<stem>` is the gem name in `snake_case`. It names
    `lib/<stem>.rb`, `ext/<stem>/`, and the `Init_<stem>` entry point.
- `module_name` (string, optional): Ruby module that the extension defines,
  such as `MyLib::Native`.
  - Default: the Cargo package name in `UpperCamelCase`.
- Unknown keys in `[targets.ruby]` fail. BoltFFI 0.32 had a `version` key in
  this table. Remove that key. The starter gemspec holds the gem version.

The starter gemspec uses the Cargo package version without build metadata.
For example, `1.2.3-rc.1+ci` becomes `1.2.3-rc.1`. Edit the gemspec to change
the version. The starter gemspec fails at `gem build` when
`ext/<stem>/crate/Cargo.toml` is missing. Run `pack ruby` to copy the crate
source before `gem build`.

The gem carries no compiled Rust library, so `gem build` makes one source gem
for all platforms. `pack ruby` compiles the crate only to read its binding
metadata. The generated `extconf.rb` builds the copied crate with
`cargo rustc --locked --profile release --lib` when the gem installs. The
install needs cargo and a C compiler. The linker must accept
`--version-script` or `-exported_symbol`. The install shows the
stderr of cargo as the build runs. Set the
`BOLTFFI_CARGO_PROFILE` environment variable to use another Cargo profile, such
as `dev` for a debug build. Set `CARGO_TARGET_DIR` to an absolute path to keep
the Cargo build for the next install. A relative path resolves against the
extension folder. RubyGems runs `extconf.rb` in that folder, so a relative
path does not name a fixed folder. The build uses the Cargo feature
arguments of the `pack ruby` build: `--features`, `--no-default-features`, and
`--all-features`. It also uses the rustup toolchain of the `pack ruby` build,
such as `+nightly`.

`pack ruby` has no `--release` and no `--no-build` flag. Each flag fails with
a message that names the change. The gem builds the crate at install, so a
pack profile or a skipped build has no effect.

`pack ruby` requires the `staticlib` crate type and a `Cargo.lock` in the crate
folder. A workspace member has no `Cargo.lock` of its own, so it cannot use
`pack ruby` yet. `pack ruby` also refuses a Cargo `--target` or `build.target`,
because the gem builds for the install host. The copy runs before the
generation, so a failed copy leaves the earlier gem sources as they are.

The install build names the host target with `--target`. A `build.target` or
a `CARGO_BUILD_TARGET` on the install machine then has no effect on the gem.

An export can name a type through a Rust `type` alias or a remote path. The
macro expands such an export from the BoltFFI record store. The install build
runs in a new folder with a new build directory, which holds no store. So
`pack ruby` writes a portable store into the crate copy as
`boltffi-records.json`, and `extconf.rb` names that file in the
`BOLTFFI_RECORD_STORE` variable for the build. The portable store lists only the
crates inside the crate folder, as relative paths, so it names no folder of the
pack machine.

One limit applies. The store keeps each export type as the pack machine
resolved it, and the install build checks each type against the store. Some
aliases resolve to a different type on another target. For example,
`std::ffi::c_char` is `i8` on macOS arm64 and `u8` on Linux arm64. If the
install target resolves such a type differently, the install fails with a
compile error that names the type. Pack the gem on a machine with the same
type sizes as the install target, or name a fixed-size type such as `i8` in
the export signature.

The file list of the copy comes from `cargo package --list --allow-dirty` for
the crate and for each path dependency inside the crate folder. The list
follows `package.include`, `package.exclude`, and `.gitignore`. The copy skips
the `dist/` folder at the crate root and the Ruby output. A symlink in the
list gets the content of its target file, as `cargo package` does. The copied
root manifest drops `members`, `default-members`, and `exclude` from its
`[workspace]` table, because the copy carries only the crate and its path
dependencies. `[workspace.package]` and `[workspace.dependencies]` stay.

The copy also carries build settings. It copies the nearest
`rust-toolchain.toml` or `rust-toolchain` file and the
`.cargo/config.toml` or `.cargo/config` file from the crate folder and its
parent folders. The search stops after the repo root. The repo root is the
first parent folder with a `.git` entry. A search with no repo root stops
before the home folder. A file that the crate folder already has wins. The
install build then uses the same toolchain and Cargo config as the pack
build. Cargo merges every config file in the search, but the gem carries one
config. So if the search finds more than one Cargo config, `pack ruby` fails.
Move the settings into one file.

If a path dependency is outside the crate folder, `pack ruby` fails. The
copied manifest would hold an absolute path of the pack machine, and the gem
would build only on that machine. Pass
`--allow-external-path-dependencies` to allow that case. `pack ruby` then
prints a warning for each such dependency.

## Dart

### `[targets.dart]` (optional)
- `enabled` (bool): Whether Dart generation and packaging are active.
  - Default: `false`
- `output` (path): Generated Dart package root directory.
  - Default: `dist/dart`
- `native_targets` (array of strings, optional): Dart native build targets.
  - Default: `["android:arm64", "android:armv7", "android:x86_64", "ios:arm64", "ios_sim:arm64", "ios_sim:x86_64", "linux:arm64", "linux:x86_64", "macos:arm64", "macos:x86_64", "windows:x86_64", "windows:arm64"]`.
- `standalone` (bool): Emit a pubspec without `resolution: workspace`, for consumers that depend on the package through a bare path/git dependency outside any pub workspace.
  - Default: `false`
