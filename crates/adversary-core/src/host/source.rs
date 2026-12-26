//! Capture clean Git state and regular file contents for source identity.
use std::{
    env, fs,
    path::{Path, PathBuf},
    process,
};

use super::{io_error, read_bounded_file};
use crate::{AdapterError, Provenance, ResolvedConfig};

const MAX_INPUT_BYTES: u64 = 16 * 1024 * 1024;

pub(crate) fn git(root: &Path, args: &[&str]) -> Result<String, AdapterError> {
    let output = process::Command::new("git")
        .arg("-C")
        .arg(root)
        // Avoid optional index refresh writes during inspection.
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(args)
        .output()
        .map_err(io_error("could not execute Git"))?;

    if !output.status.success() {
        return Err(AdapterError::new(format!(
            "Git provenance command failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    String::from_utf8(output.stdout).map_err(|error| AdapterError::new(error.to_string()))
}

pub fn git_worktree_root(directory: &Path) -> Result<PathBuf, AdapterError> {
    let root = git(directory, &["rev-parse", "--show-toplevel"])?;
    let root = root.strip_suffix('\n').unwrap_or(&root);
    Path::new(root)
        .canonicalize()
        .map_err(io_error("cannot locate Git root"))
}

#[cfg(feature = "cli-host")]
pub fn git_tracks_regular_file(root: &Path, path: &str) -> Result<bool, AdapterError> {
    let entries = git(
        root,
        &[
            "--literal-pathspecs",
            "ls-files",
            "--stage",
            "-z",
            "--",
            path,
        ],
    )?;
    Ok(entries.split_terminator('\0').any(|entry| {
        entry.split_once('\t').is_some_and(|(header, name)| {
            name == path && matches!(header.split(' ').next(), Some("100644" | "100755"))
        })
    }))
}

pub(crate) fn clean_target_commit(root: &Path) -> Result<String, AdapterError> {
    let actual_root = root
        .canonicalize()
        .map_err(|error| AdapterError::new(error.to_string()))?;

    let git_root = git_worktree_root(root)?;

    if actual_root != git_root {
        return Err(AdapterError::new(
            "target_root must be the Git repository root",
        ));
    }

    let status = git(
        root,
        &[
            "status",
            "--porcelain=v1",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ],
    )?;

    if !status.is_empty() {
        return Err(AdapterError::new(
            "target has modified or untracked files; clean-checkout provenance required",
        ));
    }

    let tracked = git(root, &["ls-files", "--stage"])?;

    if tracked.lines().any(|line| line.starts_with("160000 ")) {
        return Err(AdapterError::new(
            "submodule provenance is not supported yet",
        ));
    }

    let commit = git(root, &["rev-parse", "--verify", "HEAD^{commit}"])?;
    Ok(commit.trim().into())
}

pub(crate) fn read_input(path: &Path) -> Result<Vec<u8>, AdapterError> {
    let metadata =
        fs::symlink_metadata(path).map_err(|error| AdapterError::new(error.to_string()))?;

    if !metadata.file_type().is_file() {
        return Err(AdapterError::new(format!(
            "provenance input must be a regular file: {}",
            path.display()
        )));
    }

    let bytes = read_bounded_file(path, MAX_INPUT_BYTES, "", "")?;

    if bytes.len() as u64 > MAX_INPUT_BYTES {
        return Err(AdapterError::new(format!(
            "provenance input exceeds {MAX_INPUT_BYTES} bytes: {}",
            path.display()
        )));
    }

    Ok(bytes)
}

pub(crate) fn read_adapter_input(root: &Path, relative: &Path) -> Result<Vec<u8>, AdapterError> {
    // Reject symlinks in both the filename and intermediate directories.
    let mut path = root.to_path_buf();

    for component in relative.components() {
        path.push(component.as_os_str());

        let metadata = fs::symlink_metadata(&path)
            .map_err(|error| AdapterError::new(format!("inspect {}: {error}", path.display())))?;

        if metadata.file_type().is_symlink() {
            return Err(AdapterError::new(format!(
                "adapter input uses a symbolic link: {}",
                relative.display()
            )));
        }
    }

    read_input(&path)
}

fn expected_source() -> Result<Option<String>, AdapterError> {
    match env::var("ADVERSARY_EXPECTED_SOURCE") {
        Ok(value) => Ok(Some(value)),
        Err(env::VarError::NotPresent) => Ok(None),
        Err(error) => Err(AdapterError::new(format!(
            "cannot read wrapper source snapshot: {error}"
        ))),
    }
}

// Standalone description does not require a clean checkout.
pub fn check_wrapper_source(config: &ResolvedConfig) -> Result<(), AdapterError> {
    if let Some(encoded) = expected_source()? {
        compare_source(&config.capture_provenance()?, &encoded)?;
    }
    Ok(())
}

pub fn current_provenance(config: &ResolvedConfig) -> Result<Provenance, AdapterError> {
    let current = config.capture_provenance()?;
    if let Some(encoded) = expected_source()? {
        compare_source(&current, &encoded)?;
    }
    Ok(current)
}

fn compare_source(current: &Provenance, encoded: &str) -> Result<(), AdapterError> {
    let expected: Provenance = serde_json::from_str(encoded)
        .map_err(|error| AdapterError::new(format!("invalid wrapper source snapshot: {error}")))?;

    expected.validate()?;

    // Compare source inputs. The installed wrapper can have been
    // compiled with a different compiler or core version.
    // The runner records its own engine/toolchain identity.
    if current.target_commit != expected.target_commit
        || current.target_patch_sha256 != expected.target_patch_sha256
        || current.adapter_sha256 != expected.adapter_sha256
        || current.lock_sha256 != expected.lock_sha256
    {
        return Err(AdapterError::new(
            "runner source inputs differ from the wrapper build snapshot",
        ));
    }
    Ok(())
}
