use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use boltffi_backend::{
    CustomTypeMapping,
    target::{python::PackageModule, ruby::RubyCExtHost},
};
use boltffi_bindgen::target::Target;
use serde::{Deserialize, Serialize};

use crate::cargo::{Cargo, CargoMetadataPackage};
use crate::target::{Architecture, CSharpRuntimeIdentifier, JavaHostTarget, Platform, RustTarget};

pub mod cargo;
pub mod experimental;
pub mod symbols;
pub mod targets;

pub use cargo::{CargoConfig, PackageConfig};
pub use experimental::Experimental;
pub use symbols::{DebugSymbolsBundle, DebugSymbolsConfig, DebugSymbolsFormat};
pub use targets::{
    AndroidConfig, AndroidLinkConfig, AndroidPackConfig, AppleConfig, CConfig, CSharpConfig,
    DartConfig, DartWebConfig, HeaderConfig, JavaConfig, KotlinApiStyle, KotlinConfig,
    KotlinDesktopLoader, KotlinFactoryStyle, KotlinMultiplatformConfig, PythonConfig, RubyConfig,
    SpmConfig, SpmDistribution, SpmLayout, SwiftConfig, TargetSection, TargetsConfig, WasmConfig,
    WasmNpmTarget, WasmOptimizeLevel, WasmOptimizeOnMissing, WasmProfile, XcframeworkConfig,
};
#[cfg(test)]
pub use targets::{CSharpNugetConfig, JavaJvmConfig, PythonWheelConfig};

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub experimental: Vec<String>,
    #[serde(default)]
    pub cargo: CargoConfig,
    pub package: PackageConfig,
    #[serde(default)]
    pub targets: TargetsConfig,
}

#[derive(Debug, Deserialize, Serialize, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ErrorStyle {
    #[default]
    Throwing,
    Result,
}

#[derive(Debug, Deserialize, Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TypeConversion {
    UuidString,
    UrlString,
}

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq, Eq)]
pub struct TypeMapping {
    #[serde(rename = "type")]
    pub native_type: String,
    pub conversion: TypeConversion,
}

impl TypeMapping {
    fn custom_type_mapping(&self) -> CustomTypeMapping {
        match self.conversion {
            TypeConversion::UuidString => CustomTypeMapping::uuid_string(self.native_type.clone()),
            TypeConversion::UrlString => CustomTypeMapping::url_string(self.native_type.clone()),
        }
    }
}

pub fn read_toml_value(path: &Path) -> Result<toml::Value, ConfigError> {
    let content = std::fs::read_to_string(path).map_err(|err| ConfigError::Read {
        path: path.to_path_buf(),
        source: err,
    })?;

    toml::from_str(&content).map_err(|source| ConfigError::Parse {
        path: path.to_path_buf(),
        source: Box::new(source),
    })
}

pub fn merge_toml_value(base: &mut toml::Value, overlay: toml::Value) {
    match (base, overlay) {
        (toml::Value::Table(base_table), toml::Value::Table(overlay_table)) => {
            for (key, overlay_value) in overlay_table {
                match base_table.get_mut(&key) {
                    Some(base_value) => merge_toml_value(base_value, overlay_value),
                    None => {
                        base_table.insert(key, overlay_value);
                    }
                }
            }
        }
        (base_value, overlay_value) => *base_value = overlay_value,
    }
}

impl Config {
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        Self::load_with_overlay(path, None)
    }

    pub fn load_with_overlay(
        path: &Path,
        overlay_path: Option<&Path>,
    ) -> Result<Self, ConfigError> {
        let mut merged = read_toml_value(path)?;

        if let Some(overlay_path) = overlay_path {
            let overlay = read_toml_value(overlay_path)?;
            merge_toml_value(&mut merged, overlay);
        }

        let config: Config = merged.try_into().map_err(|source| match overlay_path {
            Some(overlay_path) => ConfigError::ParseMerged {
                base_path: path.to_path_buf(),
                overlay_path: overlay_path.to_path_buf(),
                source: Box::new(source),
            },
            None => ConfigError::Parse {
                path: path.to_path_buf(),
                source: Box::new(source),
            },
        })?;

        config.validate()?;
        Ok(config)
    }

    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        self.validate()?;
        let content = toml::to_string_pretty(self).map_err(ConfigError::Serialize)?;

        std::fs::write(path, content).map_err(|err| ConfigError::Write {
            path: path.to_path_buf(),
            source: err,
        })
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.is_apple_enabled()
            && self.apple_spm_distribution() == SpmDistribution::Remote
            && self.apple_spm_repo_url().is_none()
        {
            return Err(ConfigError::Validation(
                "targets.apple.spm.repo_url is required when distribution = \"remote\"".to_string(),
            ));
        }

        if self.is_wasm_enabled()
            && let Some(targets) = self.targets.wasm.npm.targets.as_ref()
            && targets.is_empty()
        {
            return Err(ConfigError::Validation(
                "targets.wasm.npm.targets must be non-empty when provided".to_string(),
            ));
        }

        if self.is_android_enabled()
            && let Some(architectures) = self.targets.android.architectures.as_ref()
        {
            if architectures.is_empty() {
                return Err(ConfigError::Validation(
                    "targets.android.architectures must be non-empty when provided".to_string(),
                ));
            }

            validate_unique(
                Some(architectures.as_slice()),
                "targets.android.architectures",
                Architecture::canonical_name,
            )?;
        }

        if self.is_apple_enabled() {
            validate_unique(
                self.targets.apple.ios_architectures.as_deref(),
                "targets.apple.ios_architectures",
                Architecture::canonical_name,
            )?;
            validate_unique(
                self.targets.apple.simulator_architectures.as_deref(),
                "targets.apple.simulator_architectures",
                Architecture::canonical_name,
            )?;
            if self.apple_include_macos() {
                validate_unique(
                    self.targets.apple.macos_architectures.as_deref(),
                    "targets.apple.macos_architectures",
                    Architecture::canonical_name,
                )?;
            }

            if self.apple_targets().is_empty() {
                return Err(ConfigError::Validation(
                    "Apple packaging requires at least one configured slice across targets.apple.ios_architectures, targets.apple.simulator_architectures, or enabled macOS architectures".to_string(),
                ));
            }
        }

        if (self.is_java_jvm_enabled() || self.is_kotlin_multiplatform_enabled())
            && let Some(host_targets) = self.targets.java.jvm.host_targets.as_ref()
            && host_targets.is_empty()
        {
            return Err(ConfigError::Validation(
                "targets.java.jvm.host_targets must be non-empty when provided".to_string(),
            ));
        }

        if self.is_python_enabled()
            && let Some(interpreters) = self.targets.python.wheel.interpreters.as_ref()
        {
            if interpreters.is_empty() {
                return Err(ConfigError::Validation(
                    "targets.python.wheel.interpreters must be non-empty when provided".to_string(),
                ));
            }

            let mut seen = HashSet::new();
            for interpreter in interpreters {
                let normalized = interpreter.trim();
                if normalized.is_empty() {
                    return Err(ConfigError::Validation(
                        "targets.python.wheel.interpreters must not contain empty values"
                            .to_string(),
                    ));
                }

                if !seen.insert(normalized.to_string()) {
                    return Err(ConfigError::Validation(format!(
                        "targets.python.wheel.interpreters contains duplicate interpreter '{}'",
                        normalized
                    )));
                }
            }
        }

        if self.is_python_enabled()
            && let Some(module_name) = self.targets.python.module_name.as_deref()
            && PackageModule::parse(module_name).is_err()
        {
            return Err(ConfigError::Validation(format!(
                "targets.python.module_name must be a valid Python identifier, got '{}'",
                module_name
            )));
        }

        if self.is_python_enabled()
            && let Some(python_requires) = self.targets.python.python_requires.as_deref()
            && python_requires.trim().is_empty()
        {
            return Err(ConfigError::Validation(
                "targets.python.python_requires must not be empty when provided".to_string(),
            ));
        }

        if self.is_python_enabled() {
            for (name, target) in &self.targets.python.scripts {
                if !is_console_script_name(name) {
                    return Err(ConfigError::Validation(format!(
                        "targets.python.scripts has invalid script name '{}'; names must start with an ASCII letter or digit and contain only ASCII letters, digits, '.', '_' or '-'",
                        name
                    )));
                }

                if !is_console_script_target(target) {
                    return Err(ConfigError::Validation(format!(
                        "targets.python.scripts.{} must name an entry point like 'package.module:function', got '{}'",
                        name, target
                    )));
                }
            }
        }

        if self.is_ruby_enabled() {
            RubyCExtHost::new()
                .gem_name(self.ruby_gem_name())
                .map_err(|error| {
                    ConfigError::Validation(format!("targets.ruby.gem_name: {error}"))
                })?
                .module_name(self.targets.ruby.module_name.as_deref())
                .map_err(|error| {
                    ConfigError::Validation(format!("targets.ruby.module_name: {error}"))
                })?;
        }

        if self.is_csharp_enabled() {
            if let Some(runtime_identifiers) = self.targets.csharp.runtime_identifiers.as_ref() {
                if runtime_identifiers.is_empty() {
                    return Err(ConfigError::Validation(
                        "targets.csharp.runtime_identifiers must be non-empty when provided"
                            .to_string(),
                    ));
                }

                let mut seen = HashSet::new();
                for runtime_identifier in runtime_identifiers {
                    if !seen.insert(*runtime_identifier) {
                        return Err(ConfigError::Validation(format!(
                            "targets.csharp.runtime_identifiers contains duplicate runtime identifier '{}'",
                            runtime_identifier.canonical_name()
                        )));
                    }
                }
            }

            if let Some(package_id) = self.targets.csharp.package_id.as_deref()
                && package_id.trim().is_empty()
            {
                return Err(ConfigError::Validation(
                    "targets.csharp.package_id must not be empty".to_string(),
                ));
            }

            if let Some(namespace) = self.targets.csharp.namespace.as_deref()
                && !is_valid_csharp_namespace(namespace)
            {
                return Err(ConfigError::Validation(format!(
                    "targets.csharp.namespace must be a dot-separated C# namespace, got '{}'",
                    namespace
                )));
            }

            if let Some(name) = self.targets.csharp.module_class.as_deref()
                && !is_valid_csharp_namespace_segment(name)
            {
                return Err(ConfigError::Validation(format!(
                    "targets.csharp.module_class must be a C# identifier, got '{name}'"
                )));
            }

            if let Some(target_framework) = self.targets.csharp.target_framework.as_deref()
                && target_framework.trim().is_empty()
            {
                return Err(ConfigError::Validation(
                    "targets.csharp.target_framework must not be empty".to_string(),
                ));
            }

            validate_optional_non_empty_string(
                self.targets.csharp.nuget.title.as_deref(),
                "targets.csharp.nuget.title",
            )?;
            validate_optional_non_empty_string(
                self.targets.csharp.nuget.project_url.as_deref(),
                "targets.csharp.nuget.project_url",
            )?;
            validate_optional_non_empty_string(
                self.targets.csharp.nuget.repository_url.as_deref(),
                "targets.csharp.nuget.repository_url",
            )?;
            validate_optional_non_empty_string(
                self.targets.csharp.nuget.repository_type.as_deref(),
                "targets.csharp.nuget.repository_type",
            )?;
            validate_optional_non_empty_string(
                self.targets.csharp.nuget.license_expression.as_deref(),
                "targets.csharp.nuget.license_expression",
            )?;
            validate_optional_non_empty_path(
                self.targets.csharp.nuget.icon.as_deref(),
                "targets.csharp.nuget.icon",
            )?;
            validate_optional_non_empty_path(
                self.targets.csharp.nuget.readme.as_deref(),
                "targets.csharp.nuget.readme",
            )?;
            validate_optional_non_empty_string(
                self.targets.csharp.nuget.release_notes.as_deref(),
                "targets.csharp.nuget.release_notes",
            )?;
            validate_optional_non_empty_strings(
                self.targets.csharp.nuget.authors.as_deref(),
                "targets.csharp.nuget.authors",
            )?;
            validate_optional_non_empty_strings(
                self.targets.csharp.nuget.owners.as_deref(),
                "targets.csharp.nuget.owners",
            )?;
            validate_optional_non_empty_strings(
                self.targets.csharp.nuget.tags.as_deref(),
                "targets.csharp.nuget.tags",
            )?;
        }

        Ok(())
    }

    pub fn library_name(&self) -> &str {
        self.package
            .crate_name
            .as_deref()
            .unwrap_or(&self.package.name)
    }

    pub fn crate_artifact_name(&self) -> String {
        self.library_name().replace('-', "_")
    }

    pub fn swift_module_name(&self) -> String {
        self.targets
            .apple
            .swift
            .module_name
            .clone()
            .unwrap_or_else(|| to_pascal_case(&self.package.name))
    }

    pub fn swift_bindings_file_stem(&self) -> String {
        let name = to_pascal_case(self.library_name());
        match name.is_empty() {
            true => "BoltFFI".to_string(),
            false => format!("{name}BoltFFI"),
        }
    }

    pub fn xcframework_name(&self) -> String {
        self.targets
            .apple
            .xcframework
            .name
            .clone()
            .unwrap_or_else(|| self.swift_module_name())
    }

    pub fn is_apple_enabled(&self) -> bool {
        self.targets.apple.enabled
    }

    pub fn is_android_enabled(&self) -> bool {
        self.targets.android.enabled
    }

    pub fn is_wasm_enabled(&self) -> bool {
        self.targets.wasm.enabled
    }

    pub fn is_dart_enabled(&self) -> bool {
        self.targets.dart.enabled
    }

    pub fn is_dart_web_enabled(&self) -> bool {
        self.targets.dart_web.enabled
    }

    pub fn builds_wasm(&self) -> bool {
        self.is_wasm_enabled() || (self.is_dart_enabled() && self.is_dart_web_enabled())
    }

    pub fn is_python_enabled(&self) -> bool {
        self.targets.python.enabled
    }

    pub fn is_csharp_enabled(&self) -> bool {
        self.targets.csharp.enabled
    }

    pub fn is_c_enabled(&self) -> bool {
        self.targets.c.enabled
    }

    pub fn is_ruby_enabled(&self) -> bool {
        self.targets.ruby.enabled
    }

    pub fn is_kotlin_multiplatform_enabled(&self) -> bool {
        self.targets.kotlin_multiplatform.enabled
    }

    pub fn apple_include_macos(&self) -> bool {
        self.targets.apple.include_macos
    }

    pub fn apple_ios_architectures(&self) -> &[Architecture] {
        self.targets
            .apple
            .ios_architectures
            .as_deref()
            .unwrap_or(Platform::Ios.architectures())
    }

    pub fn apple_simulator_architectures(&self) -> &[Architecture] {
        self.targets
            .apple
            .simulator_architectures
            .as_deref()
            .unwrap_or(Platform::IosSimulator.architectures())
    }

    pub fn apple_macos_architectures(&self) -> &[Architecture] {
        self.targets
            .apple
            .macos_architectures
            .as_deref()
            .unwrap_or(Platform::MacOs.architectures())
    }

    pub fn apple_ios_targets(&self) -> Vec<RustTarget> {
        RustTarget::for_architectures(Platform::Ios, self.apple_ios_architectures())
    }

    pub fn apple_simulator_targets(&self) -> Vec<RustTarget> {
        RustTarget::for_architectures(Platform::IosSimulator, self.apple_simulator_architectures())
    }

    pub fn apple_macos_targets(&self) -> Vec<RustTarget> {
        self.targets
            .apple
            .macos_architectures
            .as_deref()
            .map(|architectures| RustTarget::for_architectures(Platform::MacOs, architectures))
            .unwrap_or_else(|| RustTarget::ALL_MACOS.to_vec())
    }

    pub fn apple_targets(&self) -> Vec<RustTarget> {
        let mut targets = self.apple_ios_targets();
        targets.extend(self.apple_simulator_targets());
        if self.apple_include_macos() {
            targets.extend(self.apple_macos_targets());
        }
        targets
    }

    pub fn apple_deployment_target(&self) -> &str {
        &self.targets.apple.deployment_target
    }

    pub fn apple_output(&self) -> PathBuf {
        self.targets.apple.output.clone()
    }

    pub fn apple_swift_output(&self) -> PathBuf {
        self.targets
            .apple
            .swift
            .output
            .clone()
            .unwrap_or_else(|| self.targets.apple.output.join("Sources"))
    }

    pub fn apple_swift_ffi_module_name(&self) -> Option<&str> {
        self.targets.apple.swift.ffi_module_name.as_deref()
    }

    pub fn apple_swift_custom_mappings(
        &self,
    ) -> impl Iterator<Item = (String, CustomTypeMapping)> + '_ {
        self.targets
            .apple
            .swift
            .type_mappings
            .iter()
            .map(|(name, mapping)| (name.clone(), mapping.custom_type_mapping()))
    }

    pub fn apple_header_output(&self) -> PathBuf {
        self.targets.apple.output.join("include")
    }

    pub fn apple_xcframework_output(&self) -> PathBuf {
        self.targets
            .apple
            .xcframework
            .output
            .clone()
            .unwrap_or_else(|| self.targets.apple.output.clone())
    }

    pub fn apple_spm_output(&self) -> PathBuf {
        self.targets
            .apple
            .spm
            .output
            .clone()
            .unwrap_or_else(|| self.targets.apple.output.clone())
    }

    pub fn apple_debug_symbols_enabled(&self) -> bool {
        self.targets.apple.debug_symbols.enabled
    }

    pub fn apple_debug_symbols_archive_enabled(&self) -> bool {
        self.targets.apple.debug_symbols.archive_enabled()
    }

    pub fn apple_debug_symbols_output(&self) -> PathBuf {
        self.targets
            .apple
            .debug_symbols
            .output
            .clone()
            .unwrap_or_else(|| self.targets.apple.output.join("symbols"))
    }

    pub fn apple_debug_symbols_format(&self) -> DebugSymbolsFormat {
        self.targets.apple.debug_symbols.format
    }

    pub fn apple_debug_symbols_bundle(&self) -> DebugSymbolsBundle {
        self.targets.apple.debug_symbols.bundle
    }

    pub fn apple_spm_layout(&self) -> SpmLayout {
        self.targets.apple.spm.layout
    }

    pub fn apple_spm_wrapper_sources(&self) -> Option<&Path> {
        self.targets.apple.spm.wrapper_sources.as_deref()
    }

    pub fn android_min_sdk(&self) -> u32 {
        self.targets.android.min_sdk
    }

    pub fn android_ndk_version(&self) -> Option<&str> {
        self.targets.android.ndk_version.as_deref()
    }

    pub fn android_architectures(&self) -> &[Architecture] {
        self.targets
            .android
            .architectures
            .as_deref()
            .unwrap_or(Platform::Android.architectures())
    }

    pub fn android_targets(&self) -> Vec<RustTarget> {
        RustTarget::for_architectures(Platform::Android, self.android_architectures())
    }

    pub fn android_output(&self) -> PathBuf {
        self.targets.android.output.clone()
    }

    pub fn android_kotlin_package(&self) -> String {
        self.targets
            .android
            .kotlin
            .package
            .clone()
            .unwrap_or_else(|| {
                let normalized_name = self.package.name.replace('-', "_");
                format!("com.example.{}", normalized_name)
            })
    }

    pub fn android_kotlin_module_name(&self) -> String {
        self.targets
            .android
            .kotlin
            .module_name
            .clone()
            .unwrap_or_else(|| self.kotlin_class_name())
    }

    pub fn android_kotlin_library_name(&self) -> Option<&str> {
        self.targets.android.kotlin.library_name.as_deref()
    }

    pub fn resolved_android_kotlin_library_name(&self) -> String {
        self.android_kotlin_library_name()
            .unwrap_or_else(|| self.library_name())
            .to_string()
    }

    pub fn resolved_android_kotlin_desktop_library_name(&self) -> String {
        self.resolved_android_kotlin_library_name()
            .replace('-', "_")
    }

    pub fn android_kotlin_desktop_loader(&self) -> KotlinDesktopLoader {
        self.targets.android.kotlin.desktop_loader
    }

    pub fn android_kotlin_desktop_pack_enabled(&self) -> bool {
        self.targets.android.kotlin.desktop_pack.enabled
    }

    pub fn android_kotlin_api_style(&self) -> KotlinApiStyle {
        self.targets.android.kotlin.api_style
    }

    pub fn android_kotlin_factory_style(&self) -> KotlinFactoryStyle {
        self.targets.android.kotlin.factory_style
    }

    pub fn android_kotlin_output(&self) -> PathBuf {
        self.targets
            .android
            .kotlin
            .output
            .clone()
            .unwrap_or_else(|| self.targets.android.output.join("kotlin"))
    }

    pub fn android_header_output(&self) -> PathBuf {
        self.targets
            .android
            .header
            .output
            .clone()
            .unwrap_or_else(|| self.targets.android.output.join("include"))
    }

    pub fn android_pack_output(&self) -> PathBuf {
        self.targets
            .android
            .pack
            .output
            .clone()
            .unwrap_or_else(|| self.targets.android.output.join("jniLibs"))
    }

    pub fn android_kotlin_desktop_pack_output(&self) -> PathBuf {
        self.targets
            .android
            .kotlin
            .desktop_pack
            .output
            .clone()
            .unwrap_or_else(|| self.targets.android.output.join("desktopJniLibs"))
    }

    pub fn android_debug_symbols_enabled(&self) -> bool {
        self.targets.android.debug_symbols.enabled
    }

    pub fn android_debug_symbols_archive_enabled(&self) -> bool {
        self.targets.android.debug_symbols.archive_enabled()
    }

    pub fn android_debug_symbols_output(&self) -> PathBuf {
        self.targets
            .android
            .debug_symbols
            .output
            .clone()
            .unwrap_or_else(|| self.targets.android.output.join("symbols"))
    }

    pub fn android_debug_symbols_format(&self) -> DebugSymbolsFormat {
        self.targets.android.debug_symbols.format
    }

    pub fn android_debug_symbols_bundle(&self) -> DebugSymbolsBundle {
        self.targets.android.debug_symbols.bundle
    }

    pub fn android_extra_link_args(&self) -> &[String] {
        &self.targets.android.link.extra_args
    }

    pub fn android_export_c_symbols(&self) -> bool {
        self.targets.android.link.export_c_symbols
    }

    pub fn kotlin_class_name(&self) -> String {
        to_pascal_case(&self.package.name)
    }

    pub fn apple_spm_distribution(&self) -> SpmDistribution {
        self.targets.apple.spm.distribution
    }

    pub fn apple_spm_repo_url(&self) -> Option<&str> {
        self.targets.apple.spm.repo_url.as_deref()
    }

    pub fn apple_swift_tools_version(&self) -> Option<&str> {
        self.targets.apple.swift.tools_version.as_deref()
    }

    pub fn apple_spm_package_name(&self) -> Option<&str> {
        self.targets.apple.spm.package_name.as_deref()
    }

    pub fn apple_spm_skip_package_swift(&self) -> bool {
        self.targets.apple.spm.skip_package_swift
    }

    pub fn android_kotlin_custom_mappings(
        &self,
    ) -> impl Iterator<Item = (String, CustomTypeMapping)> + '_ {
        self.targets
            .android
            .kotlin
            .type_mappings
            .iter()
            .map(|(name, mapping)| (name.clone(), mapping.custom_type_mapping()))
    }

    pub fn kotlin_multiplatform_output(&self) -> PathBuf {
        self.targets.kotlin_multiplatform.output.clone()
    }

    /// Returns whether KMP generation may emit a pruned diagnostic surface.
    pub fn kotlin_multiplatform_preview_prune_unsupported(&self) -> bool {
        self.targets.kotlin_multiplatform.preview_prune_unsupported
    }

    pub fn kotlin_multiplatform_package(&self) -> String {
        self.targets
            .kotlin_multiplatform
            .package
            .clone()
            .unwrap_or_else(|| self.android_kotlin_package())
    }

    pub fn kotlin_multiplatform_module_name(&self) -> String {
        self.targets
            .kotlin_multiplatform
            .module_name
            .clone()
            .unwrap_or_else(|| self.android_kotlin_module_name())
    }

    pub fn is_java_jvm_enabled(&self) -> bool {
        self.targets.java.jvm.enabled
    }

    pub fn is_java_android_enabled(&self) -> bool {
        self.targets.java.android.enabled
    }

    pub fn is_enabled(&self, target: Target) -> bool {
        match target {
            Target::Swift => self.is_apple_enabled(),
            Target::Kotlin => self.is_android_enabled(),
            Target::KotlinMultiplatform => self.is_kotlin_multiplatform_enabled(),
            Target::Java => self.is_java_jvm_enabled(),
            Target::TypeScript => self.is_wasm_enabled(),
            Target::Header => self.is_apple_enabled() || self.is_android_enabled(),
            Target::Dart => self.is_dart_enabled(),
            Target::DartWeb => self.is_dart_web_enabled(),
            Target::Python => self.is_python_enabled(),
            Target::CSharp => self.is_csharp_enabled(),
            Target::C => self.is_c_enabled(),
            Target::Ruby => self.is_ruby_enabled(),
        }
    }

    pub fn should_process(&self, target: Target, experimental_flag: bool) -> bool {
        self.is_enabled(target)
            && (!Experimental::is_target_experimental(target)
                || experimental_flag
                || self.is_experimental_enabled(&Experimental::WholeTarget(target)))
    }

    pub fn cargo_args_for_commands(&self, command_names: &[&str]) -> Vec<String> {
        self.cargo
            .global_args
            .iter()
            .chain(command_names.iter().flat_map(|command_name| {
                self.cargo
                    .command_args
                    .get(*command_name)
                    .into_iter()
                    .flat_map(|args| args.iter())
            }))
            .cloned()
            .collect()
    }

    /// `cargo_args_for_commands`, then the `[targets.<section>]` `cargo_args`.
    pub fn cargo_args_for_target(
        &self,
        section: TargetSection,
        command_names: &[&str],
    ) -> Vec<String> {
        let mut args = self.cargo_args_for_commands(command_names);
        args.extend_from_slice(self.targets.cargo_args(section));
        args
    }

    fn is_experimental_enabled(&self, exp: &Experimental) -> bool {
        let key = match exp {
            Experimental::WholeTarget(target) => target.name().to_string(),
            Experimental::Feature { target, name } => format!("{}.{}", target.name(), name),
        };
        self.experimental.contains(&key)
    }

    pub fn java_package(&self) -> String {
        self.targets
            .java
            .package
            .clone()
            .unwrap_or_else(|| format!("com.example.{}", self.package.name.replace('-', "_")))
    }

    pub fn java_module_name(&self) -> String {
        self.targets
            .java
            .module_name
            .clone()
            .unwrap_or_else(|| to_pascal_case(&self.package.name))
    }

    pub fn java_min_version(&self) -> Option<u8> {
        self.targets.java.min_version
    }

    pub fn java_jvm_output(&self) -> PathBuf {
        self.targets.java.jvm.output.clone()
    }

    pub fn java_jvm_strip_symbols(&self) -> bool {
        self.targets.java.jvm.strip_symbols
    }

    pub fn java_jvm_debug_symbols_enabled(&self) -> bool {
        self.targets.java.jvm.debug_symbols.enabled
    }

    pub fn java_jvm_debug_symbols_archive_enabled(&self) -> bool {
        self.targets.java.jvm.debug_symbols.archive_enabled()
    }

    pub fn java_jvm_debug_symbols_output(&self) -> PathBuf {
        self.targets
            .java
            .jvm
            .debug_symbols
            .output
            .clone()
            .unwrap_or_else(|| self.targets.java.jvm.output.join("symbols"))
    }

    pub fn java_jvm_debug_symbols_format(&self) -> DebugSymbolsFormat {
        self.targets.java.jvm.debug_symbols.format
    }

    pub fn java_jvm_debug_symbols_bundle(&self) -> DebugSymbolsBundle {
        self.targets.java.jvm.debug_symbols.bundle
    }

    pub fn java_jvm_requested_host_targets(&self) -> &[JavaHostTarget] {
        self.targets
            .java
            .jvm
            .host_targets
            .as_deref()
            .unwrap_or(JavaHostTarget::DEFAULTS)
    }

    pub fn java_jvm_host_targets(&self) -> std::result::Result<Vec<JavaHostTarget>, String> {
        JavaHostTarget::resolve_requested(self.java_jvm_requested_host_targets())
    }

    pub fn java_android_output(&self) -> PathBuf {
        self.targets.java.android.output.clone()
    }

    pub fn java_android_min_sdk(&self) -> u32 {
        self.targets.java.android.min_sdk
    }

    pub fn python_output(&self) -> PathBuf {
        self.targets.python.output.clone()
    }

    pub fn python_module_name(&self) -> String {
        self.targets
            .python
            .module_name
            .clone()
            .unwrap_or_else(|| self.crate_artifact_name())
    }

    pub fn python_requires(&self) -> Option<String> {
        self.targets.python.python_requires.clone()
    }

    pub fn python_scripts(&self) -> &BTreeMap<String, String> {
        &self.targets.python.scripts
    }

    pub fn python_wheel_output(&self) -> PathBuf {
        self.targets
            .python
            .wheel
            .output
            .clone()
            .unwrap_or_else(|| self.python_output().join("wheelhouse"))
    }

    pub fn python_wheel_interpreters(&self) -> Option<&[String]> {
        self.targets.python.wheel.interpreters.as_deref()
    }

    pub fn csharp_output(&self) -> PathBuf {
        self.targets.csharp.output.clone()
    }

    pub fn c_output(&self) -> PathBuf {
        self.targets.c.output.clone()
    }

    pub fn csharp_module_class(&self) -> Option<&str> {
        self.targets.csharp.module_class.as_deref()
    }

    pub fn ruby_output(&self) -> PathBuf {
        self.targets.ruby.output.clone()
    }

    /// The gem name for generation and packaging: `targets.ruby.gem_name`,
    /// or `package.name`.
    pub fn ruby_gem_name(&self) -> &str {
        self.targets
            .ruby
            .gem_name
            .as_deref()
            .unwrap_or(&self.package.name)
    }

    pub fn csharp_namespace(&self) -> Option<&str> {
        self.targets.csharp.namespace.as_deref()
    }

    pub fn csharp_package_id(&self) -> String {
        self.targets
            .csharp
            .package_id
            .clone()
            .unwrap_or_else(|| self.package.name.clone())
    }

    pub fn csharp_target_framework(&self) -> String {
        self.targets
            .csharp
            .target_framework
            .clone()
            .unwrap_or_else(|| "net10.0".to_string())
    }

    pub fn csharp_package_output(&self) -> PathBuf {
        self.targets
            .csharp
            .package_output
            .clone()
            .unwrap_or_else(|| self.csharp_output().join("packages"))
    }

    pub fn csharp_requested_runtime_identifiers(&self) -> &[CSharpRuntimeIdentifier] {
        self.targets
            .csharp
            .runtime_identifiers
            .as_deref()
            .unwrap_or(CSharpRuntimeIdentifier::DEFAULTS)
    }

    pub fn csharp_runtime_identifiers(
        &self,
    ) -> std::result::Result<Vec<CSharpRuntimeIdentifier>, String> {
        CSharpRuntimeIdentifier::resolve_requested(self.csharp_requested_runtime_identifiers())
    }

    pub fn wasm_triple(&self) -> &str {
        &self.targets.wasm.triple
    }

    pub fn wasm_profile(&self) -> WasmProfile {
        self.targets.wasm.profile
    }

    pub fn wasm_output(&self) -> PathBuf {
        self.targets.wasm.output.clone()
    }

    pub fn wasm_artifact_path(&self, profile: WasmProfile) -> PathBuf {
        self.targets.wasm.artifact_path.clone().unwrap_or_else(|| {
            PathBuf::from("target")
                .join(self.wasm_triple())
                .join(profile.as_str())
                .join(format!("{}.wasm", self.crate_artifact_name()))
        })
    }

    pub fn wasm_has_artifact_path_override(&self) -> bool {
        self.targets.wasm.artifact_path.is_some()
    }

    pub fn wasm_optimize_enabled(&self, profile: WasmProfile) -> bool {
        self.targets
            .wasm
            .optimize
            .enabled
            .unwrap_or(matches!(profile, WasmProfile::Release))
    }

    pub fn wasm_optimize_level(&self) -> WasmOptimizeLevel {
        self.targets
            .wasm
            .optimize
            .level
            .unwrap_or(WasmOptimizeLevel::Size)
    }

    pub fn wasm_optimize_strip_debug(&self) -> bool {
        self.targets.wasm.optimize.strip_debug.unwrap_or(true)
    }

    pub fn wasm_optimize_on_missing(&self) -> WasmOptimizeOnMissing {
        self.targets
            .wasm
            .optimize
            .on_missing
            .unwrap_or(WasmOptimizeOnMissing::Error)
    }

    pub fn wasm_typescript_output(&self) -> PathBuf {
        self.targets
            .wasm
            .typescript
            .output
            .clone()
            .unwrap_or_else(|| self.targets.wasm.output.join("pkg"))
    }

    pub fn wasm_runtime_package(&self) -> String {
        self.targets
            .wasm
            .typescript
            .runtime_package
            .clone()
            .unwrap_or_else(|| "@boltffi/runtime".to_string())
    }

    pub fn wasm_runtime_version(&self) -> String {
        self.targets
            .wasm
            .typescript
            .runtime_version
            .clone()
            .unwrap_or_else(|| "*".to_string())
    }

    pub fn wasm_typescript_module_name(&self) -> String {
        self.targets
            .wasm
            .typescript
            .module_name
            .clone()
            .unwrap_or_else(|| normalize_module_name(&self.package.name))
    }

    pub fn wasm_source_map_enabled(&self) -> bool {
        self.targets.wasm.typescript.source_map.unwrap_or(true)
    }

    #[allow(dead_code)]
    pub fn wasm_typescript_type_mappings(&self) -> &HashMap<String, TypeMapping> {
        &self.targets.wasm.typescript.type_mappings
    }

    pub fn wasm_npm_package_name(&self) -> Option<&str> {
        self.targets.wasm.npm.package_name.as_deref()
    }

    pub fn wasm_npm_output(&self) -> PathBuf {
        self.targets
            .wasm
            .npm
            .output
            .clone()
            .unwrap_or_else(|| self.wasm_typescript_output())
    }

    pub fn wasm_npm_targets(&self) -> Vec<WasmNpmTarget> {
        self.targets.wasm.npm.targets.clone().unwrap_or_else(|| {
            vec![
                WasmNpmTarget::Bundler,
                WasmNpmTarget::Web,
                WasmNpmTarget::Nodejs,
            ]
        })
    }

    pub fn wasm_npm_generate_package_json(&self) -> bool {
        self.targets.wasm.npm.generate_package_json.unwrap_or(true)
    }

    pub fn wasm_npm_generate_readme(&self) -> bool {
        self.targets.wasm.npm.generate_readme.unwrap_or(true)
    }

    pub fn package_version(&self) -> Option<String> {
        self.package.version.clone().or_else(|| {
            cargo_package_field(self, |package| {
                Some(package.version.clone()).filter(|version| !version.is_empty())
            })
        })
    }

    pub fn wasm_npm_version(&self) -> Option<String> {
        self.targets
            .wasm
            .npm
            .version
            .clone()
            .or_else(|| self.package_version())
    }

    pub fn package_license(&self) -> Option<String> {
        self.package
            .license
            .clone()
            .or_else(|| cargo_package_field(self, |package| package.license.clone()))
    }

    pub fn wasm_npm_license(&self) -> Option<String> {
        self.targets
            .wasm
            .npm
            .license
            .clone()
            .or_else(|| self.package_license())
    }

    pub fn package_repository(&self) -> Option<String> {
        self.package
            .repository
            .clone()
            .or_else(|| cargo_package_field(self, |package| package.repository.clone()))
    }

    pub fn wasm_npm_repository(&self) -> Option<String> {
        self.targets
            .wasm
            .npm
            .repository
            .clone()
            .or_else(|| self.package_repository())
    }

    pub fn dart_output(&self) -> PathBuf {
        self.targets.dart.output.clone()
    }

    pub fn dart_native_targets(&self) -> &[RustTarget] {
        self.targets
            .dart
            .native_targets
            .as_deref()
            .unwrap_or(RustTarget::ALL_DART_NATIVE)
    }

    pub fn dart_targets(&self) -> Vec<RustTarget> {
        self.dart_native_targets().to_vec()
    }

    pub fn dart_standalone(&self) -> bool {
        self.targets.dart.standalone
    }

    pub fn dart_web_output(&self) -> PathBuf {
        self.targets.dart_web.output.clone()
    }

    pub fn dart_web_module_name(&self) -> String {
        // DartWebHost::new requires a plain identifier (letters/digits/
        // underscore), but a Cargo package name may contain hyphens --
        // normalize the default the same way the wasm/TypeScript module
        // name is, so a hyphenated package.name doesn't make dart_web
        // reject every default-configured project outright.
        self.targets
            .dart_web
            .module_name
            .clone()
            .unwrap_or_else(|| normalize_module_name(&self.package.name))
    }
}

/// Accepts console script names matching `[A-Za-z0-9][A-Za-z0-9._-]*`.
fn is_console_script_name(name: &str) -> bool {
    name.chars()
        .next()
        .is_some_and(|first| first.is_ascii_alphanumeric())
        && name.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-')
        })
}

/// Accepts entry point object references of the form `module(.module)*:attr(.attr)*`.
fn is_console_script_target(target: &str) -> bool {
    let dotted_identifiers = |path: &str| {
        path.split('.')
            .all(|segment| PackageModule::parse(segment).is_ok())
    };
    target.split_once(':').is_some_and(|(module, attribute)| {
        dotted_identifiers(module) && dotted_identifiers(attribute)
    })
}

fn normalize_module_name(input: &str) -> String {
    let normalized = input
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect::<String>();

    if normalized
        .chars()
        .next()
        .is_some_and(|character| character.is_ascii_digit())
    {
        format!("_{}", normalized)
    } else {
        normalized
    }
}

fn is_valid_csharp_namespace(namespace: &str) -> bool {
    namespace.trim() == namespace
        && !namespace.is_empty()
        && namespace.split('.').all(is_valid_csharp_namespace_segment)
}

fn is_valid_csharp_namespace_segment(segment: &str) -> bool {
    let mut characters = segment.chars();
    let Some(first_character) = characters.next() else {
        return false;
    };

    (first_character == '_' || first_character.is_alphabetic())
        && characters.all(|character| character == '_' || character.is_alphanumeric())
}

fn validate_unique<T, F>(
    values: Option<&[T]>,
    field_name: &str,
    canonical_name: F,
) -> Result<(), ConfigError>
where
    T: Copy + Eq + std::hash::Hash,
    F: Fn(T) -> &'static str,
{
    let Some(values) = values else {
        return Ok(());
    };

    let mut seen = HashSet::new();
    for value in values {
        if !seen.insert(*value) {
            return Err(ConfigError::Validation(format!(
                "{field_name} contains duplicate architecture '{}'",
                canonical_name(*value)
            )));
        }
    }

    Ok(())
}

fn validate_optional_non_empty_string(
    value: Option<&str>,
    field_name: &str,
) -> Result<(), ConfigError> {
    if let Some(value) = value
        && value.trim().is_empty()
    {
        return Err(ConfigError::Validation(format!(
            "{field_name} must not be empty"
        )));
    }

    Ok(())
}

fn validate_optional_non_empty_path(
    value: Option<&Path>,
    field_name: &str,
) -> Result<(), ConfigError> {
    if let Some(value) = value
        && value.as_os_str().is_empty()
    {
        return Err(ConfigError::Validation(format!(
            "{field_name} must not be empty"
        )));
    }

    Ok(())
}

fn validate_optional_non_empty_strings(
    values: Option<&[String]>,
    field_name: &str,
) -> Result<(), ConfigError> {
    let Some(values) = values else {
        return Ok(());
    };

    if values.is_empty() {
        return Err(ConfigError::Validation(format!(
            "{field_name} must be non-empty when provided"
        )));
    }

    if values.iter().any(|value| value.trim().is_empty()) {
        return Err(ConfigError::Validation(format!(
            "{field_name} must not contain empty values"
        )));
    }

    Ok(())
}

fn to_pascal_case(input: &str) -> String {
    input
        .split(['_', '-'])
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                None => String::new(),
                Some(first) => first.to_uppercase().chain(chars).collect(),
            }
        })
        .collect()
}

fn cargo_package_field(
    config: &Config,
    field: impl FnOnce(&CargoMetadataPackage) -> Option<String>,
) -> Option<String> {
    std::env::current_dir()
        .ok()
        .and_then(|working_directory| cargo_package_field_in(config, working_directory, field))
}

/// Reads a field of the package cargo resolves for this config, so
/// workspace-inherited values like `version.workspace = true` are honoured.
fn cargo_package_field_in(
    config: &Config,
    working_directory: PathBuf,
    field: impl FnOnce(&CargoMetadataPackage) -> Option<String>,
) -> Option<String> {
    let cargo = Cargo::in_working_directory(working_directory, &[]);
    let metadata = cargo.metadata().ok()?;
    let manifest_path = cargo.manifest_path().ok()?;
    let package_selector = cargo.effective_package_selector(config, &metadata, &manifest_path);
    metadata
        .find_package(&manifest_path, package_selector.as_deref())
        .ok()
        .and_then(field)
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("failed to read config from {path}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },

    #[error("failed to parse config from {path}: {source}")]
    Parse {
        path: PathBuf,
        source: Box<toml::de::Error>,
    },

    #[error("failed to parse merged config from {base_path} with overlay {overlay_path}: {source}")]
    ParseMerged {
        base_path: PathBuf,
        overlay_path: PathBuf,
        source: Box<toml::de::Error>,
    },

    #[error("invalid config: {0}")]
    Validation(String),

    #[error("failed to serialize config")]
    Serialize(#[source] toml::ser::Error),

    #[error("failed to write config to {path}")]
    Write {
        path: PathBuf,
        source: std::io::Error,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_config(input: &str) -> Config {
        let parsed: Config = toml::from_str(input).expect("toml parse failed");
        parsed.validate().expect("config validation failed");
        parsed
    }

    fn parse_config_with_overlay(base: &str, overlay: &str) -> Config {
        let mut merged: toml::Value = toml::from_str(base).expect("base toml parse failed");
        let overlay: toml::Value = toml::from_str(overlay).expect("overlay toml parse failed");
        merge_toml_value(&mut merged, overlay);

        let parsed: Config = merged.try_into().expect("merged config parse failed");
        parsed.validate().expect("merged config validation failed");
        parsed
    }

    #[test]
    fn parses_targets_apple_table() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.apple]
deployment_target = "16.0"
include_macos = false
"#,
        );

        assert_eq!(config.targets.apple.deployment_target, "16.0");
        assert!(!config.targets.apple.include_macos);
    }

    #[test]
    fn ignores_legacy_apple_header_output() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.apple.header]
output = "custom/include"
"#,
        );

        assert_eq!(
            config.apple_header_output(),
            PathBuf::from("dist/apple/include")
        );
    }

    #[test]
    fn defaults_apple_architectures_to_ios_and_simulator_defaults() {
        let config = parse_config(
            r#"
[package]
name = "mylib"
"#,
        );

        assert_eq!(
            config
                .apple_ios_architectures()
                .iter()
                .map(|architecture| architecture.canonical_name())
                .collect::<Vec<_>>(),
            vec!["arm64"]
        );
        assert_eq!(
            config
                .apple_simulator_architectures()
                .iter()
                .map(|architecture| architecture.canonical_name())
                .collect::<Vec<_>>(),
            vec!["arm64", "x86_64"]
        );
        assert_eq!(
            config
                .apple_targets()
                .iter()
                .map(|target| target.triple())
                .collect::<Vec<_>>(),
            vec![
                "aarch64-apple-ios",
                "aarch64-apple-ios-sim",
                "x86_64-apple-ios",
            ]
        );
    }

    #[test]
    fn includes_macos_targets_only_when_enabled() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.apple]
include_macos = true
"#,
        );

        assert_eq!(
            config
                .apple_targets()
                .iter()
                .map(|target| target.triple())
                .collect::<Vec<_>>(),
            vec![
                "aarch64-apple-ios",
                "aarch64-apple-ios-sim",
                "x86_64-apple-ios",
                "aarch64-apple-darwin",
                "x86_64-apple-darwin",
            ]
        );
    }

    #[test]
    fn ignores_macos_architectures_when_macos_is_disabled() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.apple]
macos_architectures = ["x86_64"]
"#,
        );

        assert_eq!(
            config
                .apple_targets()
                .iter()
                .map(|target| target.triple())
                .collect::<Vec<_>>(),
            vec![
                "aarch64-apple-ios",
                "aarch64-apple-ios-sim",
                "x86_64-apple-ios",
            ]
        );
    }

    #[test]
    fn allows_empty_macos_architectures_when_macos_is_disabled() {
        let parsed: Config = toml::from_str(
            r#"
[package]
name = "mylib"

[targets.apple]
include_macos = false
macos_architectures = []
"#,
        )
        .expect("toml parse failed");

        assert!(parsed.validate().is_ok());
    }

    #[test]
    fn allows_empty_apple_ios_architectures_when_other_apple_slices_remain() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.apple]
ios_architectures = []
"#,
        );

        assert!(config.apple_ios_architectures().is_empty());
        assert_eq!(
            config
                .apple_targets()
                .iter()
                .map(|target| target.triple())
                .collect::<Vec<_>>(),
            vec!["aarch64-apple-ios-sim", "x86_64-apple-ios"]
        );
    }

    #[test]
    fn rejects_empty_apple_target_matrix() {
        let parsed: Config = toml::from_str(
            r#"
[package]
name = "mylib"

[targets.apple]
ios_architectures = []
simulator_architectures = []
"#,
        )
        .expect("toml parse failed");

        assert!(matches!(
            parsed.validate(),
            Err(ConfigError::Validation(message))
                if message
                    == "Apple packaging requires at least one configured slice across targets.apple.ios_architectures, targets.apple.simulator_architectures, or enabled macOS architectures"
        ));
    }

    #[test]
    fn rejects_duplicate_apple_simulator_architectures() {
        let parsed: Config = toml::from_str(
            r#"
[package]
name = "mylib"

[targets.apple]
simulator_architectures = ["arm64", "arm64"]
"#,
        )
        .expect("toml parse failed");

        assert!(matches!(
            parsed.validate(),
            Err(ConfigError::Validation(message))
                if message
                    == "targets.apple.simulator_architectures contains duplicate architecture 'arm64'"
        ));
    }

    #[test]
    fn rejects_invalid_apple_ios_architectures() {
        let parsed = toml::from_str::<Config>(
            r#"
[package]
name = "mylib"

[targets.apple]
ios_architectures = ["x86_64"]
"#,
        );

        assert!(parsed.is_err());
    }

    #[test]
    fn defaults_android_architectures_to_all_supported_abis() {
        let config = parse_config(
            r#"
[package]
name = "mylib"
"#,
        );

        assert_eq!(
            config
                .android_architectures()
                .iter()
                .map(|architecture| architecture.canonical_name())
                .collect::<Vec<_>>(),
            vec!["arm64", "armv7", "x86_64", "x86"]
        );
    }

    #[test]
    fn rejects_noncanonical_android_architecture_aliases() {
        let parsed = toml::from_str::<Config>(
            r#"
[package]
name = "mylib"

[targets.android]
architectures = ["arm"]
"#,
        );

        assert!(parsed.is_err());
    }

    #[test]
    fn rejects_empty_android_architectures() {
        let parsed: Config = toml::from_str(
            r#"
[package]
name = "mylib"

[targets.android]
architectures = []
"#,
        )
        .expect("toml parse failed");

        assert!(matches!(
            parsed.validate(),
            Err(ConfigError::Validation(message))
                if message == "targets.android.architectures must be non-empty when provided"
        ));
    }

    #[test]
    fn rejects_duplicate_android_architectures() {
        let parsed: Config = toml::from_str(
            r#"
[package]
name = "mylib"

[targets.android]
architectures = ["armv7", "armv7"]
"#,
        )
        .expect("toml parse failed");

        assert!(matches!(
            parsed.validate(),
            Err(ConfigError::Validation(message))
                if message
                    == "targets.android.architectures contains duplicate architecture 'armv7'"
        ));
    }

    #[test]
    fn defaults_java_jvm_host_targets_to_current() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.java.jvm]
enabled = true
"#,
        );

        assert_eq!(
            config
                .java_jvm_requested_host_targets()
                .iter()
                .map(|target| target.canonical_name())
                .collect::<Vec<_>>(),
            vec!["current"]
        );
        assert_eq!(
            config
                .java_jvm_host_targets()
                .expect("resolved current host")
                .len(),
            1
        );
    }

    #[test]
    fn kmp_can_reuse_java_jvm_host_targets_without_enabling_java() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.kotlin_multiplatform]
enabled = true

[targets.java.jvm]
host_targets = ["linux-x86_64"]
"#,
        );

        assert!(!config.is_java_jvm_enabled());
        assert_eq!(
            config
                .java_jvm_requested_host_targets()
                .iter()
                .map(|target| target.canonical_name())
                .collect::<Vec<_>>(),
            vec!["linux-x86_64"]
        );
    }

    #[test]
    fn resolves_default_debug_symbols_outputs() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.java.jvm]
enabled = true

[targets.apple.debug_symbols]
enabled = true
"#,
        );

        assert!(config.apple_debug_symbols_archive_enabled());
        assert_eq!(
            config.apple_debug_symbols_output(),
            PathBuf::from("dist/apple/symbols")
        );
        assert_eq!(
            config.android_debug_symbols_output(),
            PathBuf::from("dist/android/symbols")
        );
        assert_eq!(
            config.java_jvm_debug_symbols_output(),
            PathBuf::from("dist/java/symbols")
        );
    }

    #[test]
    fn parses_target_debug_symbols_configuration() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.apple.debug_symbols]
enabled = true
output = "dist/apple/debug-artifacts"
format = "zip"
bundle = "unstripped"
standalone_archive = false

[targets.android.debug_symbols]
enabled = true
output = "dist/android/debug-artifacts"

[targets.java.jvm]
enabled = true

[targets.java.jvm.debug_symbols]
enabled = true
output = "dist/java/debug-artifacts"
"#,
        );

        assert!(config.apple_debug_symbols_enabled());
        assert!(config.android_debug_symbols_enabled());
        assert!(config.java_jvm_debug_symbols_enabled());
        assert_eq!(
            config.apple_debug_symbols_output(),
            PathBuf::from("dist/apple/debug-artifacts")
        );
        assert_eq!(
            config.android_debug_symbols_output(),
            PathBuf::from("dist/android/debug-artifacts")
        );
        assert_eq!(
            config.java_jvm_debug_symbols_output(),
            PathBuf::from("dist/java/debug-artifacts")
        );
        assert_eq!(config.apple_debug_symbols_format(), DebugSymbolsFormat::Zip);
        assert_eq!(
            config.apple_debug_symbols_bundle(),
            DebugSymbolsBundle::Unstripped
        );
        assert!(!config.apple_debug_symbols_archive_enabled());
        assert!(config.android_debug_symbols_archive_enabled());
        assert!(config.java_jvm_debug_symbols_archive_enabled());
    }

    #[test]
    fn parses_java_jvm_host_target_aliases() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.java.jvm]
enabled = true
host_targets = ["current", "darwin-aarch64", "linux-x86-64", "windows-x86-64"]
"#,
        );

        assert_eq!(
            config
                .java_jvm_requested_host_targets()
                .iter()
                .map(|target| target.canonical_name())
                .collect::<Vec<_>>(),
            vec!["current", "darwin-arm64", "linux-x86_64", "windows-x86_64"]
        );
    }

    #[test]
    fn rejects_empty_java_jvm_host_targets() {
        let parsed: Config = toml::from_str(
            r#"
[package]
name = "mylib"

[targets.java.jvm]
enabled = true
host_targets = []
"#,
        )
        .expect("toml parse failed");

        assert!(matches!(
            parsed.validate(),
            Err(ConfigError::Validation(message))
                if message == "targets.java.jvm.host_targets must be non-empty when provided"
        ));
    }

    #[test]
    fn rejects_empty_java_jvm_host_targets_when_kmp_enabled() {
        let parsed: Config = toml::from_str(
            r#"
[package]
name = "mylib"

[targets.kotlin_multiplatform]
enabled = true

[targets.java.jvm]
host_targets = []
"#,
        )
        .expect("toml parse failed");

        assert!(matches!(
            parsed.validate(),
            Err(ConfigError::Validation(message))
                if message == "targets.java.jvm.host_targets must be non-empty when provided"
        ));
    }

    #[test]
    fn resolves_current_java_host_targets_with_deduping() {
        let current_host = JavaHostTarget::current().expect("supported test host");
        let current_host_value = current_host.canonical_name();
        let config = parse_config(&format!(
            r#"
[package]
name = "mylib"

[targets.java.jvm]
enabled = true
host_targets = ["current", "{current_host_value}"]
"#
        ));

        assert_eq!(
            config
                .java_jvm_host_targets()
                .expect("resolved current host"),
            vec![current_host]
        );
    }

    #[test]
    fn preserves_explicit_cross_host_java_targets() {
        let current_host = JavaHostTarget::current().expect("supported test host");
        let explicit_other_host = [
            JavaHostTarget::DarwinArm64,
            JavaHostTarget::DarwinX86_64,
            JavaHostTarget::LinuxX86_64,
            JavaHostTarget::LinuxAarch64,
            JavaHostTarget::WindowsX86_64,
        ]
        .into_iter()
        .find(|target| *target != current_host)
        .expect("alternate host target");
        let config = parse_config(&format!(
            r#"
[package]
name = "mylib"

[targets.java.jvm]
enabled = true
host_targets = ["current", "{}"]
"#,
            explicit_other_host.canonical_name()
        ));

        assert_eq!(
            config
                .java_jvm_host_targets()
                .expect("resolved host targets"),
            vec![current_host, explicit_other_host]
        );
    }

    #[test]
    fn rejects_empty_wasm_npm_targets() {
        let parsed: Config = toml::from_str(
            r#"
[package]
name = "mylib"

[targets.wasm.npm]
targets = []
"#,
        )
        .expect("toml parse failed");

        assert!(parsed.validate().is_err());
    }

    #[test]
    fn rejects_remote_spm_without_repo_url() {
        let parsed: Config = toml::from_str(
            r#"
[package]
name = "mylib"

[targets.apple.spm]
distribution = "remote"
"#,
        )
        .expect("toml parse failed");

        assert!(parsed.validate().is_err());
    }

    #[test]
    fn allows_remote_spm_without_repo_url_when_apple_disabled() {
        let parsed: Config = toml::from_str(
            r#"
[package]
name = "mylib"

[targets.apple]
enabled = false

[targets.apple.spm]
distribution = "remote"
"#,
        )
        .expect("toml parse failed");

        assert!(parsed.validate().is_ok());
    }

    #[test]
    fn allows_empty_wasm_npm_targets_when_wasm_disabled() {
        let parsed: Config = toml::from_str(
            r#"
[package]
name = "mylib"

[targets.wasm]
enabled = false

[targets.wasm.npm]
targets = []
"#,
        )
        .expect("toml parse failed");

        assert!(parsed.validate().is_ok());
    }

    #[test]
    fn rejects_legacy_top_level_target_tables() {
        let parsed = toml::from_str::<Config>(
            r#"
[package]
name = "mylib"

[apple]
deployment_target = "16.0"
"#,
        );

        assert!(parsed.is_err());
    }

    #[test]
    fn merges_global_and_command_specific_cargo_args() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[cargo]
global_args = ["--locked"]

[cargo.command_args]
build = ["--features", "mobile"]
"#,
        );

        assert_eq!(
            config.cargo_args_for_commands(&["build"]),
            vec![
                "--locked".to_string(),
                "--features".to_string(),
                "mobile".to_string()
            ]
        );
    }

    #[test]
    fn merges_global_and_multiple_command_specific_cargo_args() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[cargo]
global_args = ["--locked"]

[cargo.command_args]
build = ["--features", "mobile"]
generate = ["--profile", "metadata"]
"#,
        );

        assert_eq!(
            config.cargo_args_for_commands(&["build", "generate"]),
            vec![
                "--locked".to_string(),
                "--features".to_string(),
                "mobile".to_string(),
                "--profile".to_string(),
                "metadata".to_string()
            ]
        );
    }

    #[test]
    fn returns_global_cargo_args_when_command_specific_is_missing() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[cargo]
global_args = ["--frozen"]
"#,
        );

        assert_eq!(
            config.cargo_args_for_commands(&["test"]),
            vec!["--frozen".to_string()]
        );
    }

    #[test]
    fn appends_target_cargo_args_after_global_and_command_args() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[cargo]
global_args = ["--locked"]

[cargo.command_args]
build = ["--profile", "ffi"]

[targets.python]
enabled = true
cargo_args = ["--no-default-features", "--features=python"]
"#,
        );

        assert_eq!(
            config.cargo_args_for_target(TargetSection::Python, &["build"]),
            vec![
                "--locked".to_string(),
                "--profile".to_string(),
                "ffi".to_string(),
                "--no-default-features".to_string(),
                "--features=python".to_string(),
            ]
        );
        assert_eq!(
            config.cargo_args_for_target(TargetSection::Android, &["build"]),
            vec![
                "--locked".to_string(),
                "--profile".to_string(),
                "ffi".to_string(),
            ]
        );
    }

    #[test]
    fn reads_cargo_args_from_every_target_table() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.apple]
cargo_args = ["apple"]

[targets.android]
cargo_args = ["android"]

[targets.kotlin_multiplatform]
cargo_args = ["kotlin_multiplatform"]

[targets.wasm]
cargo_args = ["wasm"]

[targets.java]
cargo_args = ["java"]

[targets.dart]
cargo_args = ["dart"]

[targets.python]
cargo_args = ["python"]

[targets.csharp]
cargo_args = ["csharp"]

[targets.c]
cargo_args = ["c"]

[targets.ruby]
cargo_args = ["ruby"]
"#,
        );

        [
            (TargetSection::Apple, "apple"),
            (TargetSection::Android, "android"),
            (TargetSection::KotlinMultiplatform, "kotlin_multiplatform"),
            (TargetSection::Wasm, "wasm"),
            (TargetSection::Java, "java"),
            (TargetSection::Dart, "dart"),
            (TargetSection::Python, "python"),
            (TargetSection::CSharp, "csharp"),
            (TargetSection::C, "c"),
            (TargetSection::Ruby, "ruby"),
        ]
        .into_iter()
        .for_each(|(section, expected)| {
            assert_eq!(
                config.cargo_args_for_target(section, &["build", "generate"]),
                vec![expected.to_string()],
                "{section:?}"
            );
        });
    }

    #[test]
    fn omits_empty_target_cargo_args_when_serializing() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.android]
cargo_args = ["--features=kotlin"]
"#,
        );

        let serialized = toml::to_string(&config).expect("serialize config");

        assert_eq!(serialized.matches("cargo_args").count(), 1, "{serialized}");
    }

    #[test]
    fn overlay_can_override_android_architectures_while_inheriting_other_fields() {
        let config = parse_config_with_overlay(
            r#"
[package]
name = "mylib"

[targets.android]
min_sdk = 26
output = "dist/android-release"
architectures = ["arm64", "armv7"]
"#,
            r#"
[targets.android]
architectures = ["arm64"]
"#,
        );

        assert_eq!(config.android_min_sdk(), 26);
        assert_eq!(
            config.android_output(),
            PathBuf::from("dist/android-release")
        );
        assert_eq!(
            config
                .android_architectures()
                .iter()
                .map(|architecture| architecture.canonical_name())
                .collect::<Vec<_>>(),
            vec!["arm64"]
        );
    }

    #[test]
    fn overlay_can_clear_ios_architectures_for_simulator_only_apple_packaging() {
        let config = parse_config_with_overlay(
            r#"
[package]
name = "mylib"

[targets.apple]
ios_architectures = ["arm64"]
simulator_architectures = ["arm64", "x86_64"]
"#,
            r#"
[targets.apple]
ios_architectures = []
"#,
        );

        assert!(config.apple_ios_architectures().is_empty());
        assert_eq!(
            config
                .apple_simulator_architectures()
                .iter()
                .map(|architecture| architecture.canonical_name())
                .collect::<Vec<_>>(),
            vec!["arm64", "x86_64"]
        );
        assert_eq!(
            config
                .apple_targets()
                .iter()
                .map(|target| target.triple())
                .collect::<Vec<_>>(),
            vec!["aarch64-apple-ios-sim", "x86_64-apple-ios"]
        );
    }

    #[test]
    fn overlay_can_override_java_host_targets_while_inheriting_other_fields() {
        let config = parse_config_with_overlay(
            r#"
[package]
name = "mylib"

[targets.android]
min_sdk = 29

[targets.java]
package = "com.example.base"

[targets.java.jvm]
enabled = true
host_targets = ["current", "linux-x86_64"]
"#,
            r#"
[targets.java.jvm]
host_targets = ["linux-x86_64"]
"#,
        );

        assert_eq!(config.android_min_sdk(), 29);
        assert_eq!(config.java_package(), "com.example.base");
        assert_eq!(
            config
                .java_jvm_requested_host_targets()
                .iter()
                .map(|target| target.canonical_name())
                .collect::<Vec<_>>(),
            vec!["linux-x86_64"]
        );
    }

    #[test]
    fn overlay_deep_merges_nested_tables() {
        let config = parse_config_with_overlay(
            r#"
[package]
name = "mylib"

[targets.apple.spm]
distribution = "remote"
repo_url = "https://example.com/base.git"
package_name = "BaseKit"
"#,
            r#"
[targets.apple.spm]
package_name = "OverlayKit"
"#,
        );

        assert_eq!(config.apple_spm_distribution(), SpmDistribution::Remote);
        assert_eq!(
            config.apple_spm_repo_url(),
            Some("https://example.com/base.git")
        );
        assert_eq!(config.apple_spm_package_name(), Some("OverlayKit"));
    }

    #[test]
    fn does_not_mark_python_as_experimental_target() {
        assert!(!Experimental::is_target_experimental(Target::Python));
    }

    #[test]
    fn does_not_mark_csharp_as_experimental_target() {
        assert!(!Experimental::is_target_experimental(Target::CSharp));
    }

    #[test]
    fn marks_kotlin_multiplatform_as_experimental_target() {
        assert!(Experimental::is_target_experimental(
            Target::KotlinMultiplatform
        ));
    }

    #[test]
    fn kotlin_multiplatform_should_process_requires_opt_in() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.kotlin_multiplatform]
enabled = true
"#,
        );

        assert!(!config.should_process(Target::KotlinMultiplatform, false));
        assert!(config.should_process(Target::KotlinMultiplatform, true));
    }

    #[test]
    fn kotlin_multiplatform_should_process_accepts_config_opt_in() {
        let config = parse_config(
            r#"
experimental = ["kotlin_multiplatform"]

[package]
name = "mylib"

[targets.kotlin_multiplatform]
enabled = true
"#,
        );

        assert!(config.should_process(Target::KotlinMultiplatform, false));
    }

    #[test]
    fn kotlin_multiplatform_module_name_defaults_to_android_kotlin_override() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.android.kotlin]
module_name = "AndroidBindings"
"#,
        );

        assert_eq!(config.kotlin_multiplatform_module_name(), "AndroidBindings");
    }

    #[test]
    fn kotlin_multiplatform_preview_prune_unsupported_defaults_to_false() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.kotlin_multiplatform]
enabled = true
"#,
        );

        assert!(!config.kotlin_multiplatform_preview_prune_unsupported());
    }

    #[test]
    fn resolved_android_kotlin_library_name_defaults_to_crate_name() {
        let config = parse_config(
            r#"
[package]
name = "my-lib"
"#,
        );

        assert_eq!(config.resolved_android_kotlin_library_name(), "my-lib");
        assert_eq!(
            config.resolved_android_kotlin_desktop_library_name(),
            "my_lib"
        );
    }

    #[test]
    fn resolved_android_kotlin_library_name_uses_override() {
        let config = parse_config(
            r#"
[package]
name = "my-lib"

[targets.android.kotlin]
library_name = "configured-library"
"#,
        );

        assert_eq!(
            config.resolved_android_kotlin_library_name(),
            "configured-library"
        );
        assert_eq!(
            config.resolved_android_kotlin_desktop_library_name(),
            "configured_library"
        );
    }

    #[test]
    fn python_should_process_without_opt_in() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.python]
enabled = true
"#,
        );

        assert!(config.should_process(Target::Python, false));
        assert!(config.should_process(Target::Python, true));
    }

    #[test]
    fn python_module_name_defaults_to_crate_artifact_name() {
        let config = parse_config(
            r#"
[package]
name = "my-lib"

[targets.python]
enabled = true
"#,
        );

        assert_eq!(config.python_module_name(), "my_lib");
        assert_eq!(
            config.python_wheel_output(),
            PathBuf::from("dist/python/wheelhouse")
        );
        assert_eq!(config.python_wheel_interpreters(), None);
    }

    #[test]
    fn dart_web_module_name_normalizes_a_hyphenated_default() {
        // DartWebHost::new only accepts a plain identifier (letters,
        // digits, underscore); a raw hyphenated package.name would make
        // dart_web reject the module name for every default-configured
        // project with a hyphenated Cargo package name.
        let config = parse_config(
            r#"
[package]
name = "my-lib"

[targets.dart_web]
enabled = true
"#,
        );

        assert_eq!(config.dart_web_module_name(), "my_lib");
    }

    #[test]
    fn dart_web_module_name_uses_the_configured_override_unnormalized() {
        let config = parse_config(
            r#"
[package]
name = "my-lib"

[targets.dart_web]
enabled = true
module_name = "custom_module"
"#,
        );

        assert_eq!(config.dart_web_module_name(), "custom_module");
    }

    #[test]
    fn swift_bindings_file_stem_normalizes_package_name() {
        let config = parse_config(
            r#"
[package]
name = "my-lib"
"#,
        );

        assert_eq!(config.swift_bindings_file_stem(), "MyLibBoltFFI");
    }

    #[test]
    fn python_wheel_configuration_supports_module_override_and_interpreter_matrix() {
        let config = parse_config(
            r#"
[package]
name = "my-lib"

[targets.python]
enabled = true
module_name = "demo_runtime"

[targets.python.wheel]
output = "dist/python/wheels"
interpreters = ["python3.11", "python3.12"]
"#,
        );

        assert_eq!(config.python_module_name(), "demo_runtime");
        assert_eq!(
            config.python_wheel_output(),
            PathBuf::from("dist/python/wheels")
        );
        assert_eq!(
            config.python_wheel_interpreters(),
            Some(["python3.11".to_string(), "python3.12".to_string()].as_slice())
        );
    }

    #[test]
    fn python_package_metadata_defaults_to_no_overrides() {
        let config = parse_config(
            r#"
[package]
name = "my-lib"

[targets.python]
enabled = true
"#,
        );

        assert_eq!(config.python_requires(), None);
        assert!(config.python_scripts().is_empty());
    }

    #[test]
    fn python_package_metadata_supports_python_requires_and_scripts() {
        let config = parse_config(
            r#"
[package]
name = "my-lib"

[targets.python]
enabled = true
python_requires = ">=3.14"

[targets.python.scripts]
my-lib = "my_lib.cli:main"
my-lib-admin = "my_lib.admin:run"
"#,
        );

        assert_eq!(config.python_requires().as_deref(), Some(">=3.14"));
        assert_eq!(
            config
                .python_scripts()
                .iter()
                .map(|(name, target)| (name.as_str(), target.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("my-lib", "my_lib.cli:main"),
                ("my-lib-admin", "my_lib.admin:run"),
            ]
        );
    }

    #[test]
    fn rejects_empty_python_requires() {
        let parsed: Config = toml::from_str(
            r#"
[package]
name = "my-lib"

[targets.python]
enabled = true
python_requires = " "
"#,
        )
        .expect("toml parse failed");

        assert!(matches!(
            parsed.validate(),
            Err(ConfigError::Validation(message))
                if message.contains("targets.python.python_requires must not be empty")
        ));
    }

    fn python_script_config(enabled: bool, name: &str, target: &str) -> Config {
        toml::from_str(&format!(
            r#"
[package]
name = "my-lib"

[targets.python]
enabled = {enabled}

[targets.python.scripts]
"{name}" = "{target}"
"#
        ))
        .expect("toml parse failed")
    }

    #[test]
    fn rejects_invalid_python_script_names() {
        for name in [
            "",
            "my lib",
            "my=lib",
            "-my-lib",
            ".my-lib",
            "my:lib",
            "my/lib",
            "mylib\u{e9}",
        ] {
            let result = python_script_config(true, name, "my_lib.cli:main").validate();

            assert!(
                matches!(
                    &result,
                    Err(ConfigError::Validation(message))
                        if message.contains(&format!("targets.python.scripts has invalid script name '{name}'"))
                ),
                "script name {name:?} should be rejected, got {result:?}"
            );
        }
    }

    #[test]
    fn rejects_invalid_python_script_targets() {
        for target in [
            "",
            " ",
            "my_lib",
            "my_lib:",
            ":main",
            "foo bar",
            "my_lib.cli:main extra",
            "a:b:c",
            "my_lib..cli:main",
            ".my_lib:main",
            "my_lib.cli:main.",
            "my-lib.cli:main",
            "1my_lib:main",
            "my_lib.class:main",
            "my_lib.cli:main [extra]",
        ] {
            let result = python_script_config(true, "my-lib", target).validate();

            assert!(
                matches!(
                    &result,
                    Err(ConfigError::Validation(message))
                        if message.contains("targets.python.scripts.my-lib must name an entry point")
                ),
                "script target {target:?} should be rejected, got {result:?}"
            );
        }
    }

    #[test]
    fn accepts_valid_python_script_names_and_targets() {
        for (name, target) in [
            ("my-lib", "my_lib:main"),
            ("my_lib.admin", "my_lib.cli:main"),
            ("2to3", "my_lib.tools.convert:Converter.run"),
            ("MyLib", "_private.module:_entry"),
        ] {
            let result = python_script_config(true, name, target).validate();

            assert!(
                result.is_ok(),
                "script {name:?} = {target:?} should be accepted, got {result:?}"
            );
        }
    }

    #[test]
    fn skips_python_script_validation_when_python_is_disabled() {
        let result = python_script_config(false, "my lib", "a:b:c").validate();

        assert!(
            result.is_ok(),
            "disabled Python target should not be validated, got {result:?}"
        );
    }

    #[test]
    fn rejects_empty_python_interpreter_matrix() {
        let parsed: Config = toml::from_str(
            r#"
[package]
name = "my-lib"

[targets.python]
enabled = true

[targets.python.wheel]
interpreters = []
"#,
        )
        .expect("toml parse failed");

        assert!(matches!(
            parsed.validate(),
            Err(ConfigError::Validation(message))
                if message.contains("targets.python.wheel.interpreters must be non-empty")
        ));
    }

    #[test]
    fn rejects_duplicate_python_interpreters() {
        let parsed: Config = toml::from_str(
            r#"
[package]
name = "my-lib"

[targets.python]
enabled = true

[targets.python.wheel]
interpreters = ["python3.13", "python3.13"]
"#,
        )
        .expect("toml parse failed");

        assert!(matches!(
            parsed.validate(),
            Err(ConfigError::Validation(message))
                if message.contains("targets.python.wheel.interpreters contains duplicate interpreter")
        ));
    }

    #[test]
    fn rejects_invalid_python_module_name_override() {
        let parsed: Config = toml::from_str(
            r#"
[package]
name = "my-lib"

[targets.python]
enabled = true
module_name = "demo-runtime"
"#,
        )
        .expect("toml parse failed");

        assert!(matches!(
            parsed.validate(),
            Err(ConfigError::Validation(message))
                if message.contains("targets.python.module_name must be a valid Python identifier")
        ));
    }

    #[test]
    fn rejects_invalid_ruby_names_on_load() {
        for (key, value) in [("gem_name", "../evil"), ("module_name", "my_lib")] {
            let parsed: Config = toml::from_str(&format!(
                "[package]\nname = \"my-lib\"\n\n[targets.ruby]\nenabled = true\n{key} = \"{value}\"\n"
            ))
            .expect("toml parse failed");

            assert!(
                matches!(
                    parsed.validate(),
                    Err(ConfigError::Validation(message))
                        if message.starts_with(&format!("targets.ruby.{key}: "))
                ),
                "{key}"
            );
        }
    }

    #[test]
    fn rejects_the_removed_ruby_version_key() {
        let error = toml::from_str::<Config>(
            "[package]\nname = \"my-lib\"\n\n[targets.ruby]\nenabled = true\nversion = \"1.0.0\"\n",
        )
        .expect_err("the removed targets.ruby.version key fails");

        assert!(error.to_string().contains("version"), "{error}");
    }

    #[test]
    fn accepts_legacy_python_pack_table_alias() {
        let config = parse_config(
            r#"
[package]
name = "my-lib"

[targets.python]
enabled = true

[targets.python.pack]
wheel_output = "dist/python/wheels"
interpreters = ["python3.11"]
"#,
        );

        assert_eq!(
            config.python_wheel_output(),
            PathBuf::from("dist/python/wheels")
        );
        assert_eq!(
            config.python_wheel_interpreters(),
            Some(["python3.11".to_string()].as_slice())
        );
    }

    #[test]
    fn csharp_configuration_defaults_for_packaging() {
        let config = parse_config(
            r#"
[package]
name = "my-lib"

[targets.csharp]
enabled = true
"#,
        );

        assert_eq!(config.csharp_output(), PathBuf::from("dist/csharp"));
        assert_eq!(
            config.csharp_package_output(),
            PathBuf::from("dist/csharp/packages")
        );
        assert_eq!(config.csharp_package_id(), "my-lib");
        assert_eq!(config.csharp_namespace(), None);
        assert_eq!(config.csharp_module_class(), None);
        assert_eq!(config.csharp_target_framework(), "net10.0");
        assert_eq!(
            config.csharp_requested_runtime_identifiers(),
            crate::target::CSharpRuntimeIdentifier::DEFAULTS
        );
        assert!(config.should_process(Target::CSharp, false));
    }

    #[test]
    fn csharp_configuration_supports_package_and_runtime_matrix() {
        let config = parse_config(
            r#"
[package]
name = "my-lib"

[targets.csharp]
enabled = true
output = "artifacts/csharp"
package_output = "artifacts/nuget"
package_id = "Company.MyLib"
namespace = "Company.MyLib.Bindings"
module_class = "MyLibApi"
target_framework = "net9.0"
runtime_identifiers = ["current", "linux-x64", "windows-aarch64"]
"#,
        );

        assert_eq!(config.csharp_output(), PathBuf::from("artifacts/csharp"));
        assert_eq!(
            config.csharp_package_output(),
            PathBuf::from("artifacts/nuget")
        );
        assert_eq!(config.csharp_package_id(), "Company.MyLib");
        assert_eq!(config.csharp_namespace(), Some("Company.MyLib.Bindings"));
        assert_eq!(config.csharp_module_class(), Some("MyLibApi"));
        assert_eq!(config.csharp_target_framework(), "net9.0");
        assert_eq!(
            config.csharp_requested_runtime_identifiers(),
            &[
                crate::target::CSharpRuntimeIdentifier::Current,
                crate::target::CSharpRuntimeIdentifier::LinuxX64,
                crate::target::CSharpRuntimeIdentifier::WinArm64,
            ]
        );
        assert!(config.should_process(Target::CSharp, false));
    }

    #[test]
    fn csharp_configuration_parses_windows_arm64_aliases() {
        for runtime_identifier in [
            "win-arm64",
            "windows-arm64",
            "windows-aarch64",
            "win-aarch64",
        ] {
            let config = parse_config(&format!(
                r#"
[package]
name = "my-lib"

[targets.csharp]
enabled = true
runtime_identifiers = ["{runtime_identifier}"]
"#,
            ));

            assert_eq!(
                config.csharp_requested_runtime_identifiers(),
                &[crate::target::CSharpRuntimeIdentifier::WinArm64]
            );
        }
    }

    #[test]
    fn csharp_configuration_supports_nuget_metadata() {
        let config = parse_config(
            r#"
[package]
name = "my-lib"
version = "1.2.3"
description = "Shared runtime"
license = "Apache-2.0"
repository = "https://github.com/company/my-lib"

[targets.csharp]
enabled = true
package_id = "Company.MyLib"

[targets.csharp.nuget]
title = "Company MyLib"
authors = ["Company Name", "Runtime Team"]
owners = ["Company Name"]
project_url = "https://company.example/my-lib"
repository_url = "https://github.com/company/my-lib-csharp"
repository_type = "git"
license_expression = "MIT"
icon = "assets/icon.png"
readme = "README.md"
tags = ["ffi", "rust", "native"]
release_notes = "Initial C# bindings package."
require_license_acceptance = false
"#,
        );

        let nuget = &config.targets.csharp.nuget;
        assert_eq!(nuget.title.as_deref(), Some("Company MyLib"));
        assert_eq!(
            nuget.authors.as_deref(),
            Some(["Company Name".to_string(), "Runtime Team".to_string()].as_slice())
        );
        assert_eq!(
            nuget.owners.as_deref(),
            Some(["Company Name".to_string()].as_slice())
        );
        assert_eq!(
            nuget.project_url.as_deref(),
            Some("https://company.example/my-lib")
        );
        assert_eq!(
            nuget.repository_url.as_deref(),
            Some("https://github.com/company/my-lib-csharp")
        );
        assert_eq!(nuget.repository_type.as_deref(), Some("git"));
        assert_eq!(nuget.license_expression.as_deref(), Some("MIT"));
        assert_eq!(nuget.icon.as_deref(), Some(Path::new("assets/icon.png")));
        assert_eq!(nuget.readme.as_deref(), Some(Path::new("README.md")));
        assert_eq!(
            nuget.tags.as_deref(),
            Some(["ffi".to_string(), "rust".to_string(), "native".to_string()].as_slice())
        );
        assert_eq!(
            nuget.release_notes.as_deref(),
            Some("Initial C# bindings package.")
        );
        assert_eq!(nuget.require_license_acceptance, Some(false));
    }

    #[test]
    fn rejects_empty_csharp_runtime_identifier_matrix() {
        let parsed: Config = toml::from_str(
            r#"
[package]
name = "my-lib"

[targets.csharp]
enabled = true
runtime_identifiers = []
"#,
        )
        .expect("toml parse failed");

        assert!(matches!(
            parsed.validate(),
            Err(ConfigError::Validation(message))
                if message.contains("targets.csharp.runtime_identifiers must be non-empty")
        ));
    }

    #[test]
    fn rejects_invalid_csharp_module_class() {
        for name in ["", "Demo.Api", "123Demo", "Demo Api"] {
            let mut config = parse_config("[package]\nname = \"demo\"");
            config.targets.csharp.enabled = true;
            config.targets.csharp.module_class = Some(name.to_owned());
            assert!(
                matches!(config.validate(), Err(ConfigError::Validation(message))
                if message.contains("targets.csharp.module_class must be a C# identifier"))
            );
        }
    }

    #[test]
    fn rejects_invalid_csharp_namespace() {
        let parsed: Config = toml::from_str(
            r#"
[package]
name = "my-lib"

[targets.csharp]
enabled = true
namespace = "CounterApp."
"#,
        )
        .expect("toml parse failed");

        assert!(matches!(
            parsed.validate(),
            Err(ConfigError::Validation(message))
                if message.contains("targets.csharp.namespace must be a dot-separated C# namespace")
        ));
    }

    #[test]
    fn rejects_duplicate_csharp_runtime_identifiers() {
        let parsed: Config = toml::from_str(
            r#"
[package]
name = "my-lib"

[targets.csharp]
enabled = true
runtime_identifiers = ["linux-x64", "linux-x64"]
"#,
        )
        .expect("toml parse failed");

        assert!(matches!(
            parsed.validate(),
            Err(ConfigError::Validation(message))
                if message.contains("targets.csharp.runtime_identifiers contains duplicate runtime identifier")
        ));
    }

    #[test]
    fn parses_android_link_extra_args() {
        let config = parse_config(
            r#"
[package]
name = "mylib"

[targets.android.link]
extra_args = ["-Wl,-z,max-page-size=16384"]
"#,
        );

        assert_eq!(
            config.android_extra_link_args(),
            &["-Wl,-z,max-page-size=16384".to_string()]
        );
    }

    #[test]
    fn android_link_exports_c_symbols_unless_turned_off() {
        let default = parse_config(
            r#"
[package]
name = "mylib"
"#,
        );
        assert!(default.android_export_c_symbols());

        let jni_only = parse_config(
            r#"
[package]
name = "mylib"

[targets.android.link]
export_c_symbols = false
"#,
        );
        assert!(!jni_only.android_export_c_symbols());
    }

    #[test]
    fn c_target_is_experimental_and_requires_opt_in() {
        assert!(Experimental::is_target_experimental(Target::C));
        let config = parse_config(
            r#"
[package]
name = "my-lib"

[targets.c]
enabled = true
"#,
        );
        assert!(!config.should_process(Target::C, false));
        assert!(config.should_process(Target::C, true));
        let config = parse_config(
            r#"
experimental = ["c"]

[package]
name = "my-lib"

[targets.c]
enabled = true
"#,
        );
        assert!(config.should_process(Target::C, false));
        assert_eq!(config.c_output(), PathBuf::from("dist/c"));
    }

    fn write_cargo_package(directory: &Path, manifest: &str) {
        std::fs::create_dir_all(directory.join("src")).expect("package source directory");
        std::fs::write(directory.join("Cargo.toml"), manifest).expect("cargo manifest");
        std::fs::write(directory.join("src/lib.rs"), "").expect("package source");
    }

    fn write_inheriting_workspace(root: &Path) {
        std::fs::write(
            root.join("Cargo.toml"),
            r#"[workspace]
members = ["crates/demo"]

[workspace.package]
version = "2.3.4"
license = "MIT OR Apache-2.0"
"#,
        )
        .expect("workspace manifest");
        write_cargo_package(
            &root.join("crates/demo"),
            r#"[package]
name = "demo"
version.workspace = true
license.workspace = true
edition = "2021"
"#,
        );
    }

    #[test]
    fn reads_workspace_inherited_package_fields_from_cargo_metadata() {
        let workspace = tempfile::tempdir().expect("temporary cargo workspace");
        write_inheriting_workspace(workspace.path());
        let config = parse_config(
            r#"
[package]
name = "demo"
"#,
        );
        let member = workspace.path().join("crates/demo");

        assert_eq!(
            cargo_package_field_in(&config, member.clone(), |package| Some(
                package.version.clone()
            )),
            Some("2.3.4".to_string())
        );
        assert_eq!(
            cargo_package_field_in(&config, member, |package| package.license.clone()),
            Some("MIT OR Apache-2.0".to_string())
        );
    }

    #[test]
    fn selects_the_configured_member_from_a_workspace_root() {
        let workspace = tempfile::tempdir().expect("temporary cargo workspace");
        write_inheriting_workspace(workspace.path());
        let config = parse_config(
            r#"
[package]
name = "demo"
"#,
        );

        assert_eq!(
            cargo_package_field_in(&config, workspace.path().to_path_buf(), |package| Some(
                package.version.clone()
            )),
            Some("2.3.4".to_string())
        );
    }

    #[test]
    fn ignores_version_keys_outside_the_package_table() {
        let project = tempfile::tempdir().expect("temporary cargo project");
        write_cargo_package(
            &project.path().join("dep"),
            r#"[package]
name = "dep"
version = "9.9.9"
edition = "2021"
"#,
        );
        write_cargo_package(
            project.path(),
            r#"[workspace]

[dependencies.dep]
version = "9.9.9"
path = "dep"

[package]
name = "demo"
version = "1.2.3"
edition = "2021"
"#,
        );
        let config = parse_config(
            r#"
[package]
name = "demo"
"#,
        );

        assert_eq!(
            cargo_package_field_in(&config, project.path().to_path_buf(), |package| Some(
                package.version.clone()
            )),
            Some("1.2.3".to_string())
        );
        assert_eq!(
            cargo_package_field_in(&config, project.path().to_path_buf(), |package| package
                .license
                .clone()),
            None
        );
    }
}
