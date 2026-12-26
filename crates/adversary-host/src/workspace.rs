//! Workspace access for the global CLI. Return resolved paths and sorted candidates.
use std::{
    fs, io,
    path::{Path, PathBuf},
};

use crate::{AdapterError, ResolvedConfig, config, host, project::AdapterName};

pub(crate) mod catalog;
pub mod scaffold;

pub fn invocation_directory(invocation_dir: &Path) -> Result<PathBuf, AdapterError> {
    invocation_dir.canonicalize().map_err(|error| {
        AdapterError::new(format!(
            "cannot locate invocation directory {}: {error}",
            invocation_dir.display()
        ))
    })
}

// Explicit configs preserve the spelling of the invocation directory, including symlinks.
pub(crate) fn absolute_directory(invocation_dir: &Path) -> Result<PathBuf, AdapterError> {
    std::path::absolute(invocation_dir)
        .map_err(|error| AdapterError::new(format!("cannot resolve invocation directory: {error}")))
}

pub(crate) fn project_root(invocation_dir: &Path) -> Result<PathBuf, AdapterError> {
    host::git_worktree_root(invocation_dir).map_err(|error| {
        AdapterError::new(format!(
            "cannot discover an Adversary project from {}: {error}",
            invocation_dir.display()
        ))
    })
}

pub(crate) fn runner_config(
    config_path: &Path,
    path: &Path,
) -> Result<ResolvedConfig, AdapterError> {
    // Keep the spelling users typed in diagnostics, and retain the lookup
    // path so execution can detect a config replaced after discovery.
    let absolute = config::locate_config(config_path, path)?;
    config::read_config(&absolute)
        .map_err(|error| AdapterError::new(format!("{}: {error}", config_path.display())))
}

pub(crate) fn adapter_names(root: &Path) -> Result<Vec<AdapterName>, AdapterError> {
    let adapters = root.join(".adv/adapters");
    let inspect_error = |error: io::Error| {
        AdapterError::new(format!("cannot list {}: {error}", adapters.display()))
    };
    let entries = match fs::read_dir(&adapters) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(inspect_error(error)),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(inspect_error)?;
        if entry.file_type().map_err(inspect_error)?.is_dir()
            && let Ok(name) = entry.file_name().into_string()
            && let Ok(name) = AdapterName::parse(name)
        {
            names.push(name);
        }
    }
    names.sort_unstable();
    Ok(names)
}

pub fn validate_failure(invocation_dir: &Path, path: &Path) -> Result<(), AdapterError> {
    let metadata = fs::metadata(invocation_dir.join(path)).map_err(|error| {
        AdapterError::new(format!("cannot read failure {}: {error}", path.display()))
    })?;
    if !metadata.is_file() {
        return Err(AdapterError::new(format!(
            "failure must be a file: {}",
            path.display()
        )));
    }
    Ok(())
}

pub fn validate_output(invocation_dir: &Path, path: Option<&Path>) -> Result<(), AdapterError> {
    let Some(path) = path else { return Ok(()) };
    if path.as_os_str().is_empty() {
        return Err(AdapterError::new("output directory must not be empty"));
    }
    let destination = invocation_dir.join(path);
    // The runner still enforces no-overwrite at publication time.
    match fs::symlink_metadata(&destination) {
        Ok(_) => Err(AdapterError::new(format!(
            "output directory already exists: {}",
            path.display()
        ))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if destination.parent().is_some_and(Path::is_dir) {
                Ok(())
            } else {
                Err(AdapterError::new(format!(
                    "output directory parent must exist: {}",
                    path.display()
                )))
            }
        }
        Err(error) => Err(AdapterError::new(format!(
            "cannot inspect output directory {}: {error}",
            path.display()
        ))),
    }
}
