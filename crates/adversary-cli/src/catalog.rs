//! Property declarations authored alongside a runner.

use std::{
    collections::BTreeSet,
    fmt, fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

use adversary_core::description::valid_identifier;
use adversary_host as host;
use serde::{Deserialize, Deserializer};

use crate::project::RunnerRef;

const CATALOG_SCHEMA: u32 = 1;
const MAX_CATALOG_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PropertyCatalog {
    pub schema: u32,
    pub properties: Vec<Property>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Property {
    pub id: String,
    pub statement: String,
    pub assumptions: Vec<String>,
    pub source_refs: Vec<SourceRef>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceRef {
    pub path: String,
    #[serde(default, deserialize_with = "read_anchor")]
    pub anchor: Option<String>,
}

fn read_anchor<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    String::deserialize(deserializer).map(Some)
}

#[derive(Debug)]
pub struct CatalogError {
    pub path: PathBuf,
    pub field: String,
    pub message: String,
}

impl fmt::Display for CatalogError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} at {}: {}",
            self.path.display(),
            self.field,
            self.message
        )
    }
}

impl std::error::Error for CatalogError {}

/// Reads a runner's catalog if present and validates references against its target.
/// Legacy runners may have no catalog. A present catalog must be valid.
pub fn load_catalog(runner: &RunnerRef) -> Result<Option<PropertyCatalog>, CatalogError> {
    // Core resolves config-relative paths from the actual config file.
    let config_path = runner
        .config_path()
        .canonicalize()
        .map_err(|error| diagnostic(runner.config_path(), ".", error))?;
    let path = config_path.with_file_name("properties.json");
    let Some(bytes) = read_catalog(&path)? else {
        return Ok(None);
    };
    let mut json = serde_json::Deserializer::from_slice(&bytes);
    let catalog: PropertyCatalog = serde_path_to_error::deserialize(&mut json)
        .map_err(|error| diagnostic(&path, error.path().to_string(), error.inner()))?;
    json.end().map_err(|error| diagnostic(&path, ".", error))?;
    validate(&catalog, &path, &runner.config().target_root)?;
    Ok(Some(catalog))
}

fn read_catalog(path: &Path) -> Result<Option<Vec<u8>>, CatalogError> {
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

fn validate(
    catalog: &PropertyCatalog,
    path: &Path,
    target_root: &Path,
) -> Result<(), CatalogError> {
    if catalog.schema != CATALOG_SCHEMA {
        return Err(diagnostic(
            path,
            "schema",
            format!("unsupported version: {}", catalog.schema),
        ));
    }
    let mut ids = BTreeSet::new();
    let mut checked_paths = BTreeSet::new();
    let mut git_root = None;
    for (index, property) in catalog.properties.iter().enumerate() {
        let field = format!("properties[{index}]");
        if !valid_identifier(&property.id) {
            return Err(diagnostic(
                path,
                format!("{field}.id"),
                "expected a lowercase letter followed by up to 63 lowercase letters, digits, underscores or hyphens",
            ));
        }
        if !ids.insert(property.id.as_str()) {
            return Err(diagnostic(
                path,
                format!("{field}.id"),
                format!("duplicate property ID {:?}", property.id),
            ));
        }
        require_text(&property.statement, path, format!("{field}.statement"))?;
        for (index, assumption) in property.assumptions.iter().enumerate() {
            require_text(assumption, path, format!("{field}.assumptions[{index}]"))?;
        }
        for (index, source) in property.source_refs.iter().enumerate() {
            let field = format!("{field}.source_refs[{index}]");
            if let Some(anchor) = &source.anchor {
                require_text(anchor, path, format!("{field}.anchor"))?;
            }
            if checked_paths.insert(source.path.as_str()) {
                let field = format!("{field}.path");
                let invalid = |message: String| diagnostic(path, field.as_str(), message);
                if !valid_source_path(&source.path) {
                    return Err(invalid(format!(
                        "expected a repository-relative file path, got {:?}",
                        source.path
                    )));
                }
                let root = match &git_root {
                    Some(root) => root,
                    None => git_root.insert(repository_root(target_root).map_err(invalid)?),
                };
                validate_tracked_file(root, &source.path).map_err(invalid)?;
            }
        }
    }
    Ok(())
}

fn require_text(value: &str, path: &Path, field: String) -> Result<(), CatalogError> {
    if value.trim().is_empty() {
        return Err(diagnostic(path, field, "expected nonblank text"));
    }
    Ok(())
}

fn valid_source_path(path: &str) -> bool {
    !path.contains(['\\', '\0'])
        && path.split('/').all(|part| {
            !matches!(part, "" | "." | "..")
                && !matches!(part.as_bytes(), [b'a'..=b'z' | b'A'..=b'Z', b':', ..])
        })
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

fn diagnostic(path: &Path, field: impl Into<String>, error: impl fmt::Display) -> CatalogError {
    CatalogError {
        path: path.to_owned(),
        field: field.into(),
        message: error.to_string(),
    }
}
