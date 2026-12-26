use std::{
    fs, io,
    path::{Path, PathBuf},
};

use adversary_core::AdapterError;
use adversary_host::{self as host, RunnerConfig, config::CONFIG_SCHEMA, load_config};

use crate::project::{AdapterName, Project};

const VENDOR_DIR: &str = "vendor";
const MAX_VENDOR_ENTRIES: usize = 4096;
const DEFAULT_MANIFEST: &str = include_str!("../templates/Cargo.toml");
const RUNNER_FILES: &[(&str, &[u8])] = &[
    (
        "src/adapter.rs",
        include_bytes!("../templates/src/adapter.rs"),
    ),
    (
        "ADAPTER_REPORT.md",
        include_bytes!("../templates/ADAPTER_REPORT.md"),
    ),
    (
        "properties.json",
        include_bytes!("../templates/properties.json"),
    ),
    (".gitignore", b"/target/\n"),
];

/// Creates one runner using the shared setup in an initialized Git project.
pub fn add_adapter(project: &Project, name: &AdapterName) -> Result<PathBuf, AdapterError> {
    let shared = project.root().join(".adv");
    for path in [
        shared.clone(),
        shared.join(VENDOR_DIR),
        shared.join("vendor/adversary-core"),
    ] {
        require_shared_path(&path, fs::Metadata::is_dir)?;
    }
    for path in [
        "STARTUP.md",
        "rust-toolchain.toml",
        "vendor/adversary-core/Cargo.toml",
    ] {
        require_shared_path(&shared.join(path), fs::Metadata::is_file)?;
    }
    let adapters = shared.join("adapters");
    match fs::create_dir(&adapters) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            let metadata =
                fs::symlink_metadata(&adapters).map_err(|error| path_error(&adapters, error))?;
            if !metadata.is_dir() {
                return Err(path_error(
                    &adapters,
                    "adapter directory must be a real directory",
                ));
            }
        }
        Err(error) => return Err(path_error(&adapters, error)),
    }

    let destination = adapters.join(name.as_str());
    host::publish_scaffold(&destination, |stage| prepare(stage, &shared, name))?;
    Ok(destination)
}

fn prepare(stage: &Path, shared: &Path, name: &AdapterName) -> Result<(), AdapterError> {
    let mut adapter_inputs = vendor_inputs(shared)?;
    let (manifest, main) = runner_templates(&adapter_inputs)?;
    adapter_inputs.push("rust-toolchain.toml".into());
    for file in [
        "Cargo.toml",
        "adv.json",
        "properties.json",
        "src/main.rs",
        "src/adapter.rs",
    ] {
        adapter_inputs.push(format!("adapters/{}/{file}", name.as_str()));
    }
    adapter_inputs.sort_unstable();
    let config = RunnerConfig {
        schema: CONFIG_SCHEMA,
        target_root: "../../..".into(),
        runner_manifest: "Cargo.toml".into(),
        adapter_root: "../..".into(),
        adapter_inputs,
        lockfile: "Cargo.lock".into(),
        artifacts_dir: format!("../../artifacts/{}", name.as_str()).into(),
        target_config: serde_json::json!({}),
    };
    let config = serde_json::to_vec_pretty(&config)
        .map_err(|error| AdapterError::new(format!("cannot encode runner config: {error}")))?;
    write(stage, "Cargo.toml", manifest.as_bytes())?;
    write(stage, "adv.json", &config)?;
    write(stage, "src/main.rs", main.as_bytes())?;
    for (path, bytes) in RUNNER_FILES {
        write(stage, path, bytes)?;
    }
    // The final config names the published paths even while it is staged.
    load_config(&stage.join("adv.json"))?;
    let output = host::generate_runner_lockfile(stage).map_err(lockfile_error)?;
    if !output.status.success() {
        return Err(lockfile_error(
            String::from_utf8_lossy(&output.stderr).trim(),
        ));
    }
    let lockfile = stage.join("Cargo.lock");
    let metadata = fs::symlink_metadata(&lockfile).map_err(|error| path_error(&lockfile, error))?;
    if !metadata.is_file() || metadata.len() == 0 {
        return Err(path_error(
            &lockfile,
            "Cargo did not generate a regular, nonempty lockfile",
        ));
    }
    Ok(())
}

fn vendor_inputs(shared: &Path) -> Result<Vec<String>, AdapterError> {
    let vendor = shared.join(VENDOR_DIR);

    let mut directories = vec![vendor.clone()];
    let mut inputs = Vec::new();
    let mut entries_seen = 0;
    while let Some(directory) = directories.pop() {
        let entries = fs::read_dir(&directory).map_err(|error| path_error(&directory, error))?;
        for entry in entries {
            entries_seen += 1;
            if entries_seen > MAX_VENDOR_ENTRIES {
                return Err(path_error(
                    &vendor,
                    format!("more than {MAX_VENDOR_ENTRIES} vendor entries"),
                ));
            }
            let entry = entry.map_err(|error| path_error(&directory, error))?;
            let path = entry.path();
            // Other vendored dependencies belong to their own adapters.
            if directory == vendor
                && !matches!(
                    entry.file_name().to_str(),
                    Some("adversary-core" | "adversary-host" | "adversary-cli")
                )
            {
                continue;
            }
            let kind = entry
                .file_type()
                .map_err(|error| path_error(&path, error))?;
            if kind.is_dir() {
                if directory.parent() != Some(vendor.as_path()) || entry.file_name() != "target" {
                    directories.push(path);
                }
            } else if kind.is_file() {
                let relative = path
                    .strip_prefix(shared)
                    .expect("vendor input is under .adv");
                let relative = relative
                    .to_str()
                    .ok_or_else(|| path_error(&path, "expected a UTF-8 filename"))?;
                inputs.push(relative.replace(std::path::MAIN_SEPARATOR, "/"));
            } else {
                return Err(path_error(
                    &path,
                    "vendor inputs must be regular files or directories",
                ));
            }
        }
    }
    Ok(inputs)
}

fn require_shared_path(
    path: &Path,
    expected: fn(&fs::Metadata) -> bool,
) -> Result<(), AdapterError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if expected(&metadata) => Ok(()),
        Ok(_) => Err(path_error(
            path,
            "unexpected file type in the shared Adversary setup",
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Err(path_error(
            path,
            "shared Adversary setup is missing. Run `adv init` from the project root, or restore the missing file from your checkout.",
        )),
        Err(error) => Err(path_error(path, error)),
    }
}

fn write(stage: &Path, name: &str, bytes: &[u8]) -> Result<(), AdapterError> {
    let path = stage.join(name);
    let parent = path.parent().expect("scaffold file has a parent");
    fs::create_dir_all(parent).map_err(|error| path_error(parent, error))?;
    fs::write(&path, bytes).map_err(|error| path_error(&path, error))
}

fn path_error(path: &Path, error: impl std::fmt::Display) -> AdapterError {
    AdapterError::new(format!("{}: {error}", path.display()))
}

fn lockfile_error(error: impl std::fmt::Display) -> AdapterError {
    AdapterError::new(format!(
        "could not generate Cargo.lock offline: {error}\nFrom the project root, run `cd .adv` and `cargo fetch` to install the pinned toolchain and cache the shared dependencies, then retry."
    ))
}

fn runner_templates(inputs: &[String]) -> Result<(String, String), AdapterError> {
    let has = |path: &str| inputs.iter().any(|name| name == path);
    let main = include_str!("../templates/src/main.rs");
    let manifest = DEFAULT_MANIFEST.replace(r#"path = "vendor/"#, r#"path = "../../vendor/"#);
    if has("vendor/adversary-core/src/cli.rs") && !has("vendor/adversary-host/Cargo.toml") {
        // Older projects bundled the runner and host inside adversary-core.
        let legacy = manifest
            .lines()
            .filter(|line| !line.starts_with("adversary-cli ="))
            .collect::<Vec<_>>()
            .join("\n");
        return Ok((
            legacy,
            main.replace("adversary_cli::runner", "adversary_core::cli"),
        ));
    }
    for required in [
        "vendor/adversary-host/Cargo.toml",
        "vendor/adversary-host/src/lib.rs",
        "vendor/adversary-host/build.rs",
        "vendor/adversary-cli/src/lib.rs",
        "vendor/adversary-cli/Cargo.toml",
        "vendor/adversary-cli/src/runner.rs",
    ] {
        if !has(required) {
            return Err(AdapterError::new(format!(
                "shared Adversary setup is missing {required}"
            )));
        }
    }
    Ok((manifest, main.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_projects_use_their_bundled_runner_entry_point() {
        let inputs = vec!["vendor/adversary-core/src/cli.rs".to_owned()];
        let (manifest, main) = runner_templates(&inputs).unwrap();
        assert!(manifest.contains("../../vendor/adversary-core"));
        assert!(!manifest.contains("adversary-cli"));
        assert!(main.contains("adversary_core::cli::run"));
    }

    #[test]
    fn incomplete_split_layout_is_not_accepted_as_a_legacy_project() {
        let inputs = vec!["vendor/adversary-core/src/lib.rs".to_owned()];
        let error = runner_templates(&inputs).unwrap_err();
        assert!(error.message.contains("vendor/adversary-host/Cargo.toml"));
    }
}
