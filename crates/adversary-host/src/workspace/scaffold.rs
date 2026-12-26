//! Validate shared inputs and stage the named runner before claiming its destination.
use crate::project::AdapterName;
use crate::{AdapterError, host, load_config};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

const VENDOR_DIR: &str = "vendor";
const MAX_VENDOR_ENTRIES: usize = 4096;

pub struct RunnerFiles {
    pub manifest: String,
    pub main: String,
    pub config: Vec<u8>,
    pub adapter: &'static [u8],
    pub report: &'static [u8],
    pub catalog: &'static [u8],
}

pub fn publish(
    shared: &Path,
    name: &AdapterName,
    render: impl FnOnce(Vec<String>) -> Result<RunnerFiles, AdapterError>,
) -> Result<PathBuf, AdapterError> {
    for path in [
        shared.to_owned(),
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
    host::publish_scaffold(&destination, |stage| {
        let inputs = vendor_inputs(shared)?;
        prepare(stage, &render(inputs)?)
    })?;
    Ok(destination)
}

fn prepare(stage: &Path, files: &RunnerFiles) -> Result<(), AdapterError> {
    write(stage, "Cargo.toml", files.manifest.as_bytes())?;
    write(stage, "adv.json", &files.config)?;
    write(stage, "src/main.rs", files.main.as_bytes())?;
    write(stage, "src/adapter.rs", files.adapter)?;
    write(stage, "ADAPTER_REPORT.md", files.report)?;
    write(stage, "properties.json", files.catalog)?;
    write(stage, ".gitignore", b"/target/\n")?;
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
