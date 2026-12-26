//! Optional bounded catalog reads and literal Git source lookups.
use crate::catalog::{CatalogError, diagnostic};
use crate::host;
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

const MAX_CATALOG_BYTES: u64 = 1024 * 1024;

pub(crate) fn catalog_path(config_path: &Path) -> Result<PathBuf, CatalogError> {
    // Core resolves config-relative paths from the actual config file.
    let config_path = config_path
        .canonicalize()
        .map_err(|error| diagnostic(config_path, ".", error))?;
    Ok(config_path.with_file_name("properties.json"))
}

pub(crate) fn read_catalog(path: &Path) -> Result<Option<Vec<u8>>, CatalogError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(diagnostic(path, ".", error)),
    };
    if !metadata.is_file() {
        return Err(diagnostic(path, ".", "expected a regular catalog file"));
    }
    let too_large = || diagnostic(path, ".", "catalog exceeds the 1 MiB limit");
    if metadata.len() > MAX_CATALOG_BYTES {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|file| file.take(MAX_CATALOG_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|error| diagnostic(path, ".", error))?;
    if bytes.len() as u64 > MAX_CATALOG_BYTES {
        return Err(too_large());
    }
    Ok(Some(bytes))
}

// Catalogs without references work outside a Git checkout.
pub(crate) fn tracked_sources(directory: &Path) -> impl FnMut(&str) -> Result<(), String> + '_ {
    let mut git_root = None;
    move |path| {
        let root = match &git_root {
            Some(root) => root,
            None => git_root.insert(repository_root(directory)?),
        };
        validate_tracked_file(root, path)
    }
}

fn repository_root(directory: &Path) -> Result<PathBuf, String> {
    let root = host::git_worktree_root(directory).map_err(|error| error.to_string())?;
    let configured = directory
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if root != configured {
        return Err(format!(
            "target_root must be the Git repository root: {}",
            directory.display()
        ));
    }
    Ok(root)
}

fn validate_tracked_file(root: &Path, path: &str) -> Result<(), String> {
    let mut absolute = root.to_owned();
    let mut parts = path.split('/').peekable();
    while let Some(part) = parts.next() {
        absolute.push(part);
        let metadata = fs::symlink_metadata(&absolute)
            .map_err(|error| format!("cannot inspect {path:?}: {error}"))?;
        let expected_kind = if parts.peek().is_some() {
            metadata.is_dir()
        } else {
            metadata.is_file()
        };
        if !expected_kind {
            return Err(format!(
                "expected a regular file without symlink components: {path:?}"
            ));
        }
    }
    if !host::git_tracks_regular_file(root, path).map_err(|error| error.to_string())? {
        return Err(format!("source is not a tracked file: {path:?}"));
    }
    Ok(())
}
