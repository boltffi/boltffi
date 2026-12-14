use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use boltffi_backend::GeneratedOutput;
use boltffi_bindgen::generate::{Generation, GenerationError};
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use crate::cli::{CliError, Result};

const MANIFEST_VERSION: u8 = 1;

pub(crate) const KMP_MANIFEST_FILE: &str = ".boltffi-kmp-manifest.json";
pub(crate) const CSHARP_MANIFEST_FILE: &str = ".boltffi-csharp-manifest.json";

#[derive(Debug, Deserialize, Serialize)]
struct ManifestDocument {
    version: u8,
    files: Vec<String>,
}

/// Writes `output` into `output_directory` while tracking owned generated files
/// in `manifest_file` so stale files from previous runs are pruned without
/// deleting handwritten files or unrelated artifacts in the same tree.
pub(crate) fn write_manifest_managed_output(
    output: GeneratedOutput,
    output_directory: &Path,
    manifest_file: &str,
    target_label: &str,
) -> Result<()> {
    let next_files = collect_output_paths(&output, manifest_file, target_label)?;
    let manifest_path = output_directory.join(manifest_file);
    let previous_files = load_manifest(&manifest_path, manifest_file, target_label)?;

    let stale_files = previous_files
        .difference(&next_files)
        .cloned()
        .collect::<Vec<_>>();

    // Validate every stale candidate before mutating the filesystem so a
    // symlink or unexpected directory fails closed before any files change.
    for relative in &stale_files {
        validate_stale_target(output_directory, relative, target_label)?;
    }

    fs::create_dir_all(output_directory).map_err(|source| CliError::CreateDirectoryFailed {
        path: output_directory.to_path_buf(),
        source,
    })?;

    // Resolve path-prefix collisions in both directions (`file -> dir` and
    // `dir -> file`) before writing the new tree.
    let mut pre_removed = BTreeSet::new();
    for stale in &stale_files {
        let stale_prefix = format!("{stale}/");
        let collides_as_file_to_dir = next_files
            .iter()
            .any(|next| next.starts_with(&stale_prefix));
        let collides_as_dir_to_file = next_files
            .iter()
            .any(|next| stale.starts_with(&format!("{next}/")));
        if collides_as_file_to_dir || collides_as_dir_to_file {
            remove_stale_file(output_directory, stale, target_label)?;
            pre_removed.insert(stale.clone());
        }
    }
    for stale in &pre_removed {
        prune_empty_ancestors(output_directory, stale)?;
    }

    Generation::write_output(output, output_directory)
        .map_err(|error| generation_write_error(target_label, error))?;

    for stale in &stale_files {
        if !pre_removed.contains(stale) {
            remove_stale_file(output_directory, stale, target_label)?;
        }
    }

    for stale in &stale_files {
        prune_empty_ancestors(output_directory, stale)?;
    }

    write_manifest(&manifest_path, &next_files, target_label)
}

fn collect_output_paths(
    output: &GeneratedOutput,
    manifest_file: &str,
    target_label: &str,
) -> Result<BTreeSet<String>> {
    let mut files = BTreeSet::new();
    for file in output.files() {
        let normalized =
            normalize_output_relative_path(file.path().as_path(), manifest_file, target_label)?;
        if !files.insert(normalized.clone()) {
            return Err(CliError::CommandFailed {
                command: format!(
                    "generate {target_label}: backend emitted duplicate output path '{normalized}'"
                ),
                status: None,
            });
        }
    }
    Ok(files)
}

fn load_manifest(
    manifest_path: &Path,
    manifest_file: &str,
    target_label: &str,
) -> Result<BTreeSet<String>> {
    let metadata = match fs::symlink_metadata(manifest_path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(BTreeSet::new());
        }
        Err(source) => {
            return Err(CliError::ReadFailed {
                path: manifest_path.to_path_buf(),
                source,
            });
        }
    };

    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(CliError::CommandFailed {
            command: format!(
                "generate {target_label}: manifest '{}' must be a regular file",
                manifest_path.display()
            ),
            status: None,
        });
    }

    let bytes = fs::read(manifest_path).map_err(|source| CliError::ReadFailed {
        path: manifest_path.to_path_buf(),
        source,
    })?;
    let document = serde_json::from_slice::<ManifestDocument>(&bytes).map_err(|error| {
        CliError::CommandFailed {
            command: format!(
                "generate {target_label}: read generated-file manifest '{}': {error}",
                manifest_path.display()
            ),
            status: None,
        }
    })?;
    if document.version != MANIFEST_VERSION {
        return Err(CliError::CommandFailed {
            command: format!(
                "generate {target_label}: generated-file manifest '{}' has unsupported version {}",
                manifest_path.display(),
                document.version
            ),
            status: None,
        });
    }

    let mut files = BTreeSet::new();
    for entry in document.files {
        let normalized = parse_manifest_relative_path(&entry, manifest_file, target_label)?;
        if !files.insert(normalized.clone()) {
            return Err(CliError::CommandFailed {
                command: format!(
                    "generate {target_label}: generated-file manifest '{}' contains duplicate path '{normalized}'",
                    manifest_path.display()
                ),
                status: None,
            });
        }
    }
    Ok(files)
}

fn write_manifest(
    manifest_path: &Path,
    files: &BTreeSet<String>,
    target_label: &str,
) -> Result<()> {
    let payload = serde_json::to_vec_pretty(&ManifestDocument {
        version: MANIFEST_VERSION,
        files: files.iter().cloned().collect(),
    })
    .map_err(|error| CliError::CommandFailed {
        command: format!("generate {target_label}: serialize generated-file manifest: {error}"),
        status: None,
    })?;

    let parent = manifest_path
        .parent()
        .ok_or_else(|| CliError::CommandFailed {
            command: format!(
                "generate {target_label}: invalid manifest path '{}'",
                manifest_path.display()
            ),
            status: None,
        })?;

    let mut temp_file = NamedTempFile::new_in(parent).map_err(|source| CliError::WriteFailed {
        path: manifest_path.to_path_buf(),
        source,
    })?;
    temp_file
        .write_all(&payload)
        .map_err(|source| CliError::WriteFailed {
            path: manifest_path.to_path_buf(),
            source,
        })?;
    temp_file
        .persist(manifest_path)
        .map_err(|error| CliError::WriteFailed {
            path: manifest_path.to_path_buf(),
            source: error.error,
        })?;
    Ok(())
}

fn normalize_output_relative_path(
    path: &Path,
    manifest_file: &str,
    target_label: &str,
) -> Result<String> {
    let mut segments = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => {
                let text = part.to_str().ok_or_else(|| CliError::CommandFailed {
                    command: format!(
                        "generate {target_label}: non-UTF-8 output path '{}'",
                        path.display()
                    ),
                    status: None,
                })?;
                if text.is_empty() || text.contains('/') || text.contains('\\') {
                    return Err(CliError::CommandFailed {
                        command: format!(
                            "generate {target_label}: invalid output path '{}'",
                            path.display()
                        ),
                        status: None,
                    });
                }
                segments.push(text);
            }
            _ => {
                return Err(CliError::CommandFailed {
                    command: format!(
                        "generate {target_label}: output path '{}' must be relative without traversal",
                        path.display()
                    ),
                    status: None,
                });
            }
        }
    }
    if segments.is_empty() {
        return Err(CliError::CommandFailed {
            command: format!("generate {target_label}: empty output path"),
            status: None,
        });
    }
    let normalized = segments.join("/");
    if normalized == manifest_file {
        return Err(CliError::CommandFailed {
            command: format!(
                "generate {target_label}: output path collides with manifest '{manifest_file}'"
            ),
            status: None,
        });
    }
    Ok(normalized)
}

fn parse_manifest_relative_path(
    entry: &str,
    manifest_file: &str,
    target_label: &str,
) -> Result<String> {
    if entry.is_empty() || entry.contains('\\') || entry.contains('\0') {
        return Err(CliError::CommandFailed {
            command: format!("generate {target_label}: invalid manifest path '{entry}'"),
            status: None,
        });
    }
    let mut segments = Vec::new();
    for segment in entry.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(CliError::CommandFailed {
                command: format!("generate {target_label}: invalid manifest path '{entry}'"),
                status: None,
            });
        }
        let mut components = Path::new(segment).components();
        match (components.next(), components.next()) {
            (Some(Component::Normal(_)), None) => segments.push(segment),
            _ => {
                return Err(CliError::CommandFailed {
                    command: format!("generate {target_label}: invalid manifest path '{entry}'"),
                    status: None,
                });
            }
        }
    }
    let normalized = segments.join("/");
    if normalized == manifest_file {
        return Err(CliError::CommandFailed {
            command: format!(
                "generate {target_label}: manifest cannot claim itself ('{manifest_file}')"
            ),
            status: None,
        });
    }
    Ok(normalized)
}

fn relative_path_buf(normalized: &str) -> PathBuf {
    normalized.split('/').collect()
}

fn validate_stale_target(
    output_directory: &Path,
    normalized_relative: &str,
    target_label: &str,
) -> Result<()> {
    let mut cursor = output_directory.to_path_buf();
    let segments = normalized_relative.split('/').collect::<Vec<_>>();
    for (index, segment) in segments.iter().enumerate() {
        cursor.push(segment);
        let metadata = match fs::symlink_metadata(&cursor) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(source) => {
                return Err(CliError::ReadFailed {
                    path: cursor,
                    source,
                });
            }
        };
        let is_last = index + 1 == segments.len();
        if metadata.file_type().is_symlink() {
            return Err(CliError::CommandFailed {
                command: format!(
                    "generate {target_label}: refusing to traverse or remove symlink '{}'",
                    cursor.display()
                ),
                status: None,
            });
        }
        if is_last {
            if !metadata.is_file() {
                return Err(CliError::CommandFailed {
                    command: format!(
                        "generate {target_label}: refusing to remove non-file tracked path '{}'",
                        cursor.display()
                    ),
                    status: None,
                });
            }
        } else if !metadata.is_dir() {
            return Err(CliError::CommandFailed {
                command: format!(
                    "generate {target_label}: expected directory ancestor for '{}'",
                    cursor.display()
                ),
                status: None,
            });
        }
    }
    Ok(())
}

fn remove_stale_file(
    output_directory: &Path,
    normalized_relative: &str,
    target_label: &str,
) -> Result<()> {
    validate_stale_target(output_directory, normalized_relative, target_label)?;
    let full_path = output_directory.join(relative_path_buf(normalized_relative));
    match fs::remove_file(&full_path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(CliError::WriteFailed {
            path: full_path,
            source,
        }),
    }
}

fn prune_empty_ancestors(output_directory: &Path, normalized_relative: &str) -> Result<()> {
    let full_path = output_directory.join(relative_path_buf(normalized_relative));
    let mut current = full_path.parent();
    while let Some(dir) = current {
        if dir == output_directory || !dir.starts_with(output_directory) {
            break;
        }
        let metadata = match fs::symlink_metadata(dir) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                current = dir.parent();
                continue;
            }
            Err(source) => {
                return Err(CliError::ReadFailed {
                    path: dir.to_path_buf(),
                    source,
                });
            }
        };
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            break;
        }
        match fs::remove_dir(dir) {
            Ok(()) => current = dir.parent(),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::DirectoryNotEmpty | std::io::ErrorKind::NotFound
                ) =>
            {
                break;
            }
            Err(source) => {
                return Err(CliError::WriteFailed {
                    path: dir.to_path_buf(),
                    source,
                });
            }
        }
    }
    Ok(())
}

fn generation_write_error(target_label: &str, error: GenerationError) -> CliError {
    CliError::CommandFailed {
        command: format!("generate {target_label}: {error}"),
        status: None,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use boltffi_backend::{FilePath, GeneratedFile, GeneratedOutput};

    use super::{CSHARP_MANIFEST_FILE, KMP_MANIFEST_FILE, write_manifest_managed_output};

    fn output_with(files: &[(&str, &str)]) -> GeneratedOutput {
        GeneratedOutput::new(
            files
                .iter()
                .map(|(path, content)| {
                    GeneratedFile::new(FilePath::new(*path).expect("valid file path"), *content)
                })
                .collect(),
            Vec::new(),
        )
    }

    #[test]
    fn rejects_manifest_with_parent_traversal_before_mutating_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let outside = dir.path().join("outside.txt");
        let output_dir = dir.path().join("out");
        fs::create_dir_all(&output_dir).expect("create out");
        fs::write(&outside, "important").expect("write outside");
        fs::write(
            output_dir.join(KMP_MANIFEST_FILE),
            r#"{"version":1,"files":["../outside.txt"]}"#,
        )
        .expect("write malicious manifest");

        let err = write_manifest_managed_output(
            output_with(&[("src/commonMain/kotlin/Api.kt", "new")]),
            &output_dir,
            KMP_MANIFEST_FILE,
            "kmp",
        )
        .expect_err("traversal path in manifest must fail");

        assert!(err.to_string().contains("invalid manifest path"), "{err}");
        assert!(outside.exists());
        assert!(!output_dir.join("src/commonMain/kotlin/Api.kt").exists());
    }

    #[test]
    fn rejects_unsupported_manifest_version() {
        let dir = tempfile::tempdir().expect("tempdir");
        fs::write(
            dir.path().join(CSHARP_MANIFEST_FILE),
            r#"{"version":99,"files":[]}"#,
        )
        .expect("write future manifest");

        let err = write_manifest_managed_output(
            output_with(&[("Api.cs", "new")]),
            dir.path(),
            CSHARP_MANIFEST_FILE,
            "csharp",
        )
        .expect_err("unsupported manifest version must fail");

        assert!(err.to_string().contains("unsupported version"), "{err}");
    }

    #[test]
    fn handles_file_to_directory_transition_for_tracked_path() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_manifest_managed_output(
            output_with(&[("Api", "old-file")]),
            dir.path(),
            CSHARP_MANIFEST_FILE,
            "csharp",
        )
        .expect("first write");

        write_manifest_managed_output(
            output_with(&[("Api/Client.cs", "new-file")]),
            dir.path(),
            CSHARP_MANIFEST_FILE,
            "csharp",
        )
        .expect("second write should replace stale file with directory");

        assert_eq!(
            fs::read_to_string(dir.path().join("Api/Client.cs")).expect("read client"),
            "new-file"
        );
    }

    #[cfg(unix)]
    #[test]
    fn refuses_to_delete_symlink_replacing_tracked_file() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().expect("tempdir");
        let victim = dir.path().join("victim.txt");
        let output_dir = dir.path().join("out");
        fs::write(&victim, "keep").expect("write victim");

        write_manifest_managed_output(
            output_with(&[("Old.cs", "old")]),
            &output_dir,
            CSHARP_MANIFEST_FILE,
            "csharp",
        )
        .expect("first write");

        fs::remove_file(output_dir.join("Old.cs")).expect("remove Old.cs");
        symlink(&victim, output_dir.join("Old.cs")).expect("create symlink");

        let err = write_manifest_managed_output(
            output_with(&[("New.cs", "new")]),
            &output_dir,
            CSHARP_MANIFEST_FILE,
            "csharp",
        )
        .expect_err("symlink stale target must be rejected");

        assert!(err.to_string().contains("symlink"), "{err}");
        assert!(victim.exists());
        assert!(!output_dir.join("New.cs").exists());
    }
}
