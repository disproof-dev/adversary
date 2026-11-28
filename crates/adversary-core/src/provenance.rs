//! Identity of the engine build and its execution inputs.

use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Component, Path},
    process::Command,
};

use sha2::{Digest, Sha256};

use crate::{AdapterError, Provenance, canonical_json};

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

            let metadata = fs::symlink_metadata(&path).map_err(|error| {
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
        fs::canonicalize(root).map_err(|error| AdapterError::new(error.to_string()))?;

    let git_root = git(root, &["rev-parse", "--show-toplevel"])?;
    let git_root =
        fs::canonicalize(git_root.trim()).map_err(|error| AdapterError::new(error.to_string()))?;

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

fn git(root: &Path, args: &[&str]) -> Result<String, AdapterError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        // Avoid optional index refresh writes during inspection.
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(args)
        .output()
        .map_err(|error| AdapterError::new(format!("could not execute Git: {error}")))?;

    if !output.status.success() {
        return Err(AdapterError::new(format!(
            "Git provenance command failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }

    String::from_utf8(output.stdout).map_err(|error| AdapterError::new(error.to_string()))
}

fn read_input(path: &Path) -> Result<Vec<u8>, AdapterError> {
    let metadata =
        fs::symlink_metadata(path).map_err(|error| AdapterError::new(error.to_string()))?;

    if !metadata.file_type().is_file() {
        return Err(AdapterError::new(format!(
            "provenance input must be a regular file: {}",
            path.display()
        )));
    }

    let file = fs::File::open(path).map_err(|error| AdapterError::new(error.to_string()))?;

    let mut bytes = Vec::new();

    file.take(MAX_INPUT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| AdapterError::new(error.to_string()))?;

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
    use std::{
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };

    static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            loop {
                let sequence = NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed);
                let path = std::env::temp_dir().join(format!(
                    "adversary-provenance-{}-{sequence}",
                    std::process::id()
                ));

                match fs::create_dir(&path) {
                    Ok(()) => return Self(path),
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                        continue;
                    }
                    Err(error) => panic!("create test directory: {error}"),
                }
            }
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn clean_repository() -> TestDirectory {
        let directory = TestDirectory::new();
        let root = &directory.0;

        // An empty template avoids inheriting template hooks.
        git(root, &["init", "--template="]).unwrap();

        fs::write(root.join("target.rs"), "pub fn target() {}\n").unwrap();

        git(root, &["add", "--", "target.rs"]).unwrap();

        git(
            root,
            &[
                "-c",
                "user.name=Adversary Test",
                "-c",
                "user.email=adversary-test@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=.git/disabled-test-hooks",
                "commit",
                "-m",
                "Test fixture",
            ],
        )
        .unwrap();

        directory
    }

    fn adapter_inputs() -> TestDirectory {
        let directory = TestDirectory::new();

        fs::write(directory.0.join("adapter.rs"), "pub fn adapter() {}\n").unwrap();

        fs::write(
            directory.0.join("Cargo.toml"),
            "[package]\nname = \"test-adapter\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();

        fs::write(directory.0.join("Cargo.lock"), "# test lockfile bytes\n").unwrap();

        directory
    }

    #[test]
    fn adapter_hash_is_order_independent_and_content_sensitive() {
        let directory = adapter_inputs();
        let root = &directory.0;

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
        let root = &directory.0;

        fs::copy(root.join("adapter.rs"), root.join("renamed.rs")).unwrap();

        assert_ne!(
            hash_adapter_inputs(root, &["adapter.rs"]).unwrap(),
            hash_adapter_inputs(root, &["renamed.rs"]).unwrap()
        );
    }

    #[test]
    fn adapter_hash_rejects_invalid_or_missing_inputs() {
        let directory = adapter_inputs();
        let root = &directory.0;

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
        let lockfile = adapter.0.join("Cargo.lock");

        let captured = capture_provenance(&target.0, &adapter.0, &inputs, &lockfile).unwrap();

        let expected_commit = git(&target.0, &["rev-parse", "HEAD"]).unwrap();

        assert_eq!(captured.target_commit, expected_commit.trim());
        assert_eq!(
            captured.adapter_sha256,
            hash_adapter_inputs(&adapter.0, &inputs).unwrap()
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

        let changed = capture_provenance(&target.0, &adapter.0, &inputs, &lockfile).unwrap();

        assert_ne!(captured.lock_sha256, changed.lock_sha256);
        assert_eq!(captured.adapter_sha256, changed.adapter_sha256);
    }

    #[test]
    fn capture_rejects_modified_target_files() {
        let target = clean_repository();
        let adapter = adapter_inputs();

        fs::write(target.0.join("target.rs"), "pub fn modified_target() {}\n").unwrap();

        let error = capture_provenance(
            &target.0,
            &adapter.0,
            &["adapter.rs", "Cargo.toml"],
            &adapter.0.join("Cargo.lock"),
        )
        .unwrap_err();

        assert!(error.message.contains("modified or untracked"));
    }

    #[test]
    fn capture_rejects_untracked_target_files() {
        let target = clean_repository();
        let adapter = adapter_inputs();

        fs::write(target.0.join("unrecorded.rs"), "// untracked\n").unwrap();

        let error = capture_provenance(
            &target.0,
            &adapter.0,
            &["adapter.rs", "Cargo.toml"],
            &adapter.0.join("Cargo.lock"),
        )
        .unwrap_err();

        assert!(error.message.contains("modified or untracked"));
    }

    #[cfg(unix)]
    #[test]
    fn adapter_hash_rejects_file_and_directory_symlinks() {
        use std::os::unix::fs::symlink;

        let directory = adapter_inputs();
        let root = &directory.0;

        symlink("adapter.rs", root.join("linked.rs")).unwrap();

        assert!(hash_adapter_inputs(root, &["linked.rs"]).is_err());

        fs::create_dir(root.join("real")).unwrap();
        fs::write(root.join("real/input.rs"), "// input\n").unwrap();
        symlink("real", root.join("linked-directory")).unwrap();

        assert!(hash_adapter_inputs(root, &["linked-directory/input.rs"]).is_err());
    }
}
