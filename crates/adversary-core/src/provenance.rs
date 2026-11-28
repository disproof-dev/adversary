//! Identity of the engine build and its execution inputs.

use std::{
    collections::BTreeMap,
    path::{Component, Path},
};

use sha2::{Digest, Sha256};

use crate::{AdapterError, Provenance, canonical_json, host};

/// Compiler used to build adversary-core.
///
/// In our Cargo-built runner, the core and runner are built together.
/// This does not identify external binaries or separately built targets.
pub const BUILD_RUSTC: &str = env!("ADVERSARY_BUILD_RUSTC");

pub const ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");

const MAX_INPUT_BYTES: u64 = 16 * 1024 * 1024;

/// Captures source identities from the filesystem.
///
/// adapter_inputs must include every adapter source file, manifest,
/// build script, and configuration file that affects its behavior.
/// Paths are relative to adapter_root.
///
/// The caller must keep these inputs unchanged during build and execution.
/// This captures files; it does not prove an existing binary used them.
/// Target source inputs must be tracked: Git status ignores ignored files.
pub fn capture_provenance(
    target_root: &Path,
    adapter_root: &Path,
    adapter_inputs: &[&str],
    lockfile: &Path,
) -> Result<Provenance, AdapterError> {
    let target_commit = clean_target_commit(target_root)?;
    let adapter_sha256 = hash_adapter_inputs(adapter_root, adapter_inputs)?;
    let lock_sha256 = sha256_hex(&read_input(lockfile)?);

    if clean_target_commit(target_root)? != target_commit {
        return Err(AdapterError::new(
            "target commit changed during provenance capture",
        ));
    }

    let provenance = Provenance {
        engine_version: ENGINE_VERSION.into(),
        target_commit,
        // Clean-checkout mode has no source patch.
        target_patch_sha256: sha256_hex(b""),
        adapter_sha256,
        lock_sha256,
        toolchain: BUILD_RUSTC.into(),
    };

    provenance.validate()?;
    Ok(provenance)
}

/// Hashes a sorted manifest of relative paths and file-content hashes.
///
/// Input ordering does not affect the result. Renaming or modifying an
/// input does. Symbolic links below root and paths outside root are rejected.
pub fn hash_adapter_inputs(root: &Path, inputs: &[&str]) -> Result<String, AdapterError> {
    if inputs.is_empty() {
        return Err(AdapterError::new("adapter input list must not be empty"));
    }

    let mut manifest = BTreeMap::new();

    for &name in inputs {
        let relative = Path::new(name);

        // Require one portable spelling for each relative path.
        if name.is_empty()
            || name.contains('\\')
            || name
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == "..")
            || relative
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
        {
            return Err(AdapterError::new(format!(
                "invalid adapter input path: {name}"
            )));
        }

        if manifest.contains_key(name) {
            return Err(AdapterError::new(format!(
                "duplicate adapter input: {name}"
            )));
        }

        // Reject symlinks in both the filename and intermediate directories.
        let mut path = root.to_path_buf();

        for component in relative.components() {
            path.push(component.as_os_str());

            let metadata = host::symlink_metadata(&path).map_err(|error| {
                AdapterError::new(format!("inspect {}: {error}", path.display()))
            })?;

            if metadata.file_type().is_symlink() {
                return Err(AdapterError::new(format!(
                    "adapter input uses a symbolic link: {name}"
                )));
            }
        }

        manifest.insert(name, sha256_hex(&read_input(&path)?));
    }

    let mut bytes = b"adversary/adapter-inputs/v1\0".to_vec();
    bytes.extend(canonical_json(&manifest)?);
    Ok(sha256_hex(&bytes))
}

fn clean_target_commit(root: &Path) -> Result<String, AdapterError> {
    let actual_root =
        host::canonicalize(root).map_err(|error| AdapterError::new(error.to_string()))?;

    let git_root = host::git(root, &["rev-parse", "--show-toplevel"])?;
    let git_root = host::canonicalize(Path::new(git_root.trim()))
        .map_err(|error| AdapterError::new(error.to_string()))?;

    if actual_root != git_root {
        return Err(AdapterError::new(
            "target_root must be the Git repository root",
        ));
    }

    let status = host::git(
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

    let tracked = host::git(root, &["ls-files", "--stage"])?;

    if tracked.lines().any(|line| line.starts_with("160000 ")) {
        return Err(AdapterError::new(
            "submodule provenance is not supported yet",
        ));
    }

    let commit = host::git(root, &["rev-parse", "--verify", "HEAD^{commit}"])?;
    Ok(commit.trim().into())
}

fn read_input(path: &Path) -> Result<Vec<u8>, AdapterError> {
    let metadata =
        host::symlink_metadata(path).map_err(|error| AdapterError::new(error.to_string()))?;

    if !metadata.file_type().is_file() {
        return Err(AdapterError::new(format!(
            "provenance input must be a regular file: {}",
            path.display()
        )));
    }

    let bytes = host::read_bounded_file(path, MAX_INPUT_BYTES, "", "")?;

    if bytes.len() as u64 > MAX_INPUT_BYTES {
        return Err(AdapterError::new(format!(
            "provenance input exceeds {MAX_INPUT_BYTES} bytes: {}",
            path.display()
        )));
    }

    Ok(bytes)
}

fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;

    let digest = Sha256::digest(bytes);
    let mut result = String::with_capacity(64);

    for byte in digest.iter() {
        write!(&mut result, "{byte:02x}").expect("writing to a String cannot fail");
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{TemporaryDirectory, git, test_git};
    use std::fs;

    fn test_directory() -> TemporaryDirectory {
        TemporaryDirectory::new("adversary-provenance").unwrap()
    }

    fn clean_repository() -> TemporaryDirectory {
        let directory = test_directory();
        let root = directory.path();

        // An empty template avoids inheriting template hooks.
        git(root, &["init", "--template="]).unwrap();

        fs::write(root.join("target.rs"), "pub fn target() {}\n").unwrap();

        git(root, &["add", "--", "target.rs"]).unwrap();

        test_git::commit(root, "Test fixture");

        directory
    }

    fn adapter_inputs() -> TemporaryDirectory {
        let directory = test_directory();

        fs::write(directory.path().join("adapter.rs"), "pub fn adapter() {}\n").unwrap();

        fs::write(
            directory.path().join("Cargo.toml"),
            "[package]\nname = \"test-adapter\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();

        fs::write(
            directory.path().join("Cargo.lock"),
            "# test lockfile bytes\n",
        )
        .unwrap();

        directory
    }

    #[test]
    fn adapter_hash_is_order_independent_and_content_sensitive() {
        let directory = adapter_inputs();
        let root = directory.path();

        let first = hash_adapter_inputs(root, &["adapter.rs", "Cargo.toml"]).unwrap();

        let reordered = hash_adapter_inputs(root, &["Cargo.toml", "adapter.rs"]).unwrap();

        assert_eq!(first, reordered);

        fs::write(root.join("adapter.rs"), "pub fn changed_adapter() {}\n").unwrap();

        let changed = hash_adapter_inputs(root, &["adapter.rs", "Cargo.toml"]).unwrap();

        assert_ne!(first, changed);
    }

    #[test]
    fn adapter_hash_includes_relative_filenames() {
        let directory = adapter_inputs();
        let root = directory.path();

        fs::copy(root.join("adapter.rs"), root.join("renamed.rs")).unwrap();

        assert_ne!(
            hash_adapter_inputs(root, &["adapter.rs"]).unwrap(),
            hash_adapter_inputs(root, &["renamed.rs"]).unwrap()
        );
    }

    #[test]
    fn adapter_hash_rejects_invalid_or_missing_inputs() {
        let directory = adapter_inputs();
        let root = directory.path();

        assert!(hash_adapter_inputs(root, &[]).is_err());
        assert!(hash_adapter_inputs(root, &["adapter.rs", "adapter.rs"]).is_err());

        for name in [
            "",
            "../adapter.rs",
            "./adapter.rs",
            "/adapter.rs",
            "src//adapter.rs",
            "src\\adapter.rs",
            "missing.rs",
        ] {
            assert!(
                hash_adapter_inputs(root, &[name]).is_err(),
                "expected rejection for {name:?}"
            );
        }
    }

    #[test]
    fn capture_records_actual_commit_and_input_hashes() {
        let target = clean_repository();
        let adapter = adapter_inputs();
        let inputs = ["adapter.rs", "Cargo.toml"];
        let lockfile = adapter.path().join("Cargo.lock");

        let captured =
            capture_provenance(target.path(), adapter.path(), &inputs, &lockfile).unwrap();

        let expected_commit = git(target.path(), &["rev-parse", "HEAD"]).unwrap();

        assert_eq!(captured.target_commit, expected_commit.trim());
        assert_eq!(
            captured.adapter_sha256,
            hash_adapter_inputs(adapter.path(), &inputs).unwrap()
        );
        assert_eq!(
            captured.lock_sha256,
            sha256_hex(&fs::read(&lockfile).unwrap())
        );
        assert_eq!(
            captured.target_patch_sha256,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(captured.engine_version, ENGINE_VERSION);
        assert_eq!(captured.toolchain, BUILD_RUSTC);
        captured.validate().unwrap();

        fs::write(&lockfile, "# changed lockfile bytes\n").unwrap();

        let changed =
            capture_provenance(target.path(), adapter.path(), &inputs, &lockfile).unwrap();

        assert_ne!(captured.lock_sha256, changed.lock_sha256);
        assert_eq!(captured.adapter_sha256, changed.adapter_sha256);
    }

    #[test]
    fn capture_rejects_modified_target_files() {
        let target = clean_repository();
        let adapter = adapter_inputs();

        fs::write(
            target.path().join("target.rs"),
            "pub fn modified_target() {}\n",
        )
        .unwrap();

        let error = capture_provenance(
            target.path(),
            adapter.path(),
            &["adapter.rs", "Cargo.toml"],
            &adapter.path().join("Cargo.lock"),
        )
        .unwrap_err();

        assert!(error.message.contains("modified or untracked"));
    }

    #[test]
    fn capture_rejects_untracked_target_files() {
        let target = clean_repository();
        let adapter = adapter_inputs();

        fs::write(target.path().join("unrecorded.rs"), "// untracked\n").unwrap();

        let error = capture_provenance(
            target.path(),
            adapter.path(),
            &["adapter.rs", "Cargo.toml"],
            &adapter.path().join("Cargo.lock"),
        )
        .unwrap_err();

        assert!(error.message.contains("modified or untracked"));
    }

    #[cfg(unix)]
    #[test]
    fn adapter_hash_rejects_file_and_directory_symlinks() {
        use std::os::unix::fs::symlink;

        let directory = adapter_inputs();
        let root = directory.path();

        symlink("adapter.rs", root.join("linked.rs")).unwrap();

        assert!(hash_adapter_inputs(root, &["linked.rs"]).is_err());

        fs::create_dir(root.join("real")).unwrap();
        fs::write(root.join("real/input.rs"), "// input\n").unwrap();
        symlink("real", root.join("linked-directory")).unwrap();

        assert!(hash_adapter_inputs(root, &["linked-directory/input.rs"]).is_err());
    }
}
