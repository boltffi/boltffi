use std::process::Command;

use crate::cli::{CliError, Result};
use crate::toolchain::AndroidNdk;

#[derive(Debug)]
pub struct EnvironmentCheck {
    pub rust_version: Option<String>,
    pub installed_targets: Vec<String>,
    pub missing_targets: Vec<String>,
    pub tools: ToolsCheck,
}

#[derive(Debug)]
pub struct ToolsCheck {
    pub xcode_cli: bool,
    pub lipo: bool,
    pub xcodebuild: bool,
    pub android_ndk: Option<String>,
}

impl EnvironmentCheck {
    pub fn run_with_required_triples(required_triples: &[String]) -> Self {
        Self::run_with_required_triples_for_toolchain(required_triples, None)
    }

    pub fn run_with_required_triples_for_toolchain(
        required_triples: &[String],
        toolchain_selector: Option<&str>,
    ) -> Self {
        let rust_version = get_rust_version(toolchain_selector);
        let installed_targets = get_installed_targets(toolchain_selector);

        let missing_targets = required_triples
            .iter()
            .filter(|triple| {
                !installed_targets
                    .iter()
                    .any(|installed| installed == *triple)
            })
            .cloned()
            .collect();

        let tools = ToolsCheck {
            xcode_cli: check_tool_exists("xcode-select"),
            lipo: check_tool_exists("lipo"),
            xcodebuild: check_tool_exists("xcodebuild"),
            android_ndk: find_android_ndk(),
        };

        Self {
            rust_version,
            installed_targets,
            missing_targets,
            tools,
        }
    }

    pub fn is_ready_for_android(&self) -> bool {
        self.tools.android_ndk.is_some()
    }

    pub fn has_missing_targets(&self) -> bool {
        !self.missing_targets.is_empty()
    }

    pub fn fix_commands_for_toolchain(&self, toolchain_selector: Option<&str>) -> Vec<String> {
        let toolchain_flag = rustup_toolchain_name(toolchain_selector)
            .map(|toolchain| format!(" --toolchain {toolchain}"))
            .unwrap_or_default();
        self.missing_targets
            .iter()
            .map(|target| format!("rustup target add{toolchain_flag} {target}"))
            .collect()
    }
}

fn rustup_toolchain_name(toolchain_selector: Option<&str>) -> Option<&str> {
    toolchain_selector.map(|selector| selector.strip_prefix('+').unwrap_or(selector))
}

fn rustc_version_command(toolchain_selector: Option<&str>) -> Command {
    let mut command = Command::new("rustc");
    if let Some(selector) = toolchain_selector {
        command.arg(selector);
    }
    command.arg("--version");
    command
}

fn installed_targets_command(toolchain_selector: Option<&str>) -> Command {
    let mut command = Command::new("rustup");
    command.args(["target", "list", "--installed"]);
    if let Some(toolchain) = rustup_toolchain_name(toolchain_selector) {
        command.args(["--toolchain", toolchain]);
    }
    command
}

fn install_target_command(target: &str, toolchain_selector: Option<&str>) -> Command {
    let mut command = Command::new("rustup");
    command.args(["target", "add"]);
    if let Some(toolchain) = rustup_toolchain_name(toolchain_selector) {
        command.args(["--toolchain", toolchain]);
    }
    command.arg(target);
    command
}

fn get_rust_version(toolchain_selector: Option<&str>) -> Option<String> {
    rustc_version_command(toolchain_selector)
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| {
            String::from_utf8(output.stdout)
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
}

fn get_installed_targets(toolchain_selector: Option<&str>) -> Vec<String> {
    installed_targets_command(toolchain_selector)
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| {
            String::from_utf8(output.stdout).ok().map(|s| {
                s.lines()
                    .map(|line| line.trim().to_string())
                    .filter(|line| !line.is_empty())
                    .collect()
            })
        })
        .unwrap_or_default()
}

fn check_tool_exists(tool: &str) -> bool {
    which::which(tool).is_ok()
}

fn find_android_ndk() -> Option<String> {
    AndroidNdk::discover(None)
        .ok()
        .map(|ndk| ndk.root().display().to_string())
}

pub fn install_missing_targets_for_toolchain(
    targets: &[String],
    toolchain_selector: Option<&str>,
) -> Result<()> {
    let toolchain_flag = rustup_toolchain_name(toolchain_selector)
        .map(|toolchain| format!(" --toolchain {toolchain}"))
        .unwrap_or_default();
    targets.iter().try_for_each(|target| {
        let status = install_target_command(target, toolchain_selector)
            .status()
            .map_err(|_| CliError::CommandFailed {
                command: format!("rustup target add{toolchain_flag} {target}"),
                status: None,
            })?;

        if !status.success() {
            return Err(CliError::CommandFailed {
                command: format!("rustup target add{toolchain_flag} {target}"),
                status: status.code(),
            });
        }

        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::{
        EnvironmentCheck, ToolsCheck, install_target_command, installed_targets_command,
        rustc_version_command,
    };

    #[test]
    fn probe_and_install_commands_forward_selected_toolchain() {
        let rustc = rustc_version_command(Some("+1.95.0"));
        assert_eq!(rustc.get_program(), "rustc");
        assert_eq!(
            rustc.get_args().collect::<Vec<_>>(),
            vec!["+1.95.0", "--version"]
        );

        let list = installed_targets_command(Some("+1.95.0"));
        assert_eq!(list.get_program(), "rustup");
        assert_eq!(
            list.get_args().collect::<Vec<_>>(),
            vec!["target", "list", "--installed", "--toolchain", "1.95.0"]
        );

        let add = install_target_command("wasm32-unknown-unknown", Some("+1.95.0"));
        assert_eq!(add.get_program(), "rustup");
        assert_eq!(
            add.get_args().collect::<Vec<_>>(),
            vec![
                "target",
                "add",
                "--toolchain",
                "1.95.0",
                "wasm32-unknown-unknown"
            ]
        );

        let check = EnvironmentCheck {
            rust_version: Some("rustc 1.95.0".to_string()),
            installed_targets: Vec::new(),
            missing_targets: vec!["wasm32-unknown-unknown".to_string()],
            tools: ToolsCheck {
                xcode_cli: false,
                lipo: false,
                xcodebuild: false,
                android_ndk: None,
            },
        };
        assert_eq!(
            check.fix_commands_for_toolchain(Some("+1.95.0")),
            vec!["rustup target add --toolchain 1.95.0 wasm32-unknown-unknown"]
        );
        assert_eq!(
            check.fix_commands_for_toolchain(None),
            vec!["rustup target add wasm32-unknown-unknown"]
        );
    }
}
