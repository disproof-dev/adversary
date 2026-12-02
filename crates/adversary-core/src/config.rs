//! Runner configuration and configuration-relative path resolution.

use std::{
    collections::BTreeSet,
    path::{Component, Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{AdapterError, host};

pub const CONFIG_SCHEMA: u32 = 1;
const MAX_CONFIG_BYTES: u64 = 1024 * 1024;

/// Grammar shared by runner names and property IDs.
pub fn valid_identifier(name: &str) -> bool {
    let bytes = name.as_bytes();
    matches!(bytes.first(), Some(b'a'..=b'z'))
        && bytes.len() <= 64
        && bytes[1..]
            .iter()
            .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunnerConfig {
    pub schema: u32,
    pub target_root: PathBuf,
    pub runner_manifest: PathBuf,
    pub adapter_root: PathBuf,
    pub adapter_inputs: Vec<String>,
    pub lockfile: PathBuf,
    pub artifacts_dir: PathBuf,
    pub target_config: Value,
}

/// Filesystem paths resolved relative to the configuration file.
///
/// Resolution does not create files or verify their existence.
/// Build preparation and provenance capture perform those checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedConfig {
    pub target_root: PathBuf,
    pub runner_manifest: PathBuf,
    pub adapter_root: PathBuf,
    pub adapter_inputs: Vec<String>,
    pub lockfile: PathBuf,
    pub artifacts_dir: PathBuf,
    pub target_config: Value,
}

impl RunnerConfig {
    pub fn validate(&self) -> Result<(), AdapterError> {
        if self.schema != CONFIG_SCHEMA {
            return Err(AdapterError::new(format!(
                "unsupported configuration schema: {}",
                self.schema
            )));
        }

        for (name, path) in [
            ("target_root", &self.target_root),
            ("runner_manifest", &self.runner_manifest),
            ("adapter_root", &self.adapter_root),
            ("lockfile", &self.lockfile),
            ("artifacts_dir", &self.artifacts_dir),
        ] {
            if path.as_os_str().is_empty() {
                return Err(AdapterError::new(format!("{name} must not be empty")));
            }
        }

        if self.adapter_inputs.is_empty() {
            return Err(AdapterError::new("adapter_inputs must not be empty"));
        }

        let mut seen = BTreeSet::new();

        for name in &self.adapter_inputs {
            adapter_input_path(name)?;

            if !seen.insert(name) {
                return Err(AdapterError::new(format!(
                    "duplicate adapter input: {name}"
                )));
            }
        }

        Ok(())
    }

    fn resolve_from(&self, directory: &Path) -> Result<ResolvedConfig, AdapterError> {
        self.validate()?;

        if !directory.is_absolute() {
            return Err(AdapterError::new(
                "configuration directory must be absolute",
            ));
        }

        let resolve = |path: &Path| {
            if path.is_absolute() {
                path.to_path_buf()
            } else {
                directory.join(path)
            }
        };

        Ok(ResolvedConfig {
            target_root: resolve(&self.target_root),
            runner_manifest: resolve(&self.runner_manifest),
            adapter_root: resolve(&self.adapter_root),
            adapter_inputs: self.adapter_inputs.clone(),
            lockfile: resolve(&self.lockfile),
            artifacts_dir: resolve(&self.artifacts_dir),
            target_config: self.target_config.clone(),
        })
    }
}

/// Requires one portable spelling for each adapter input path.
pub(crate) fn adapter_input_path(name: &str) -> Result<&Path, AdapterError> {
    let path = Path::new(name);
    if name.contains('\\')
        || name.split('/').any(|part| matches!(part, "" | "." | ".."))
        || path
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(AdapterError::new(format!(
            "invalid adapter input path: {name}"
        )));
    }
    Ok(path)
}

pub fn load_config(path: &Path) -> Result<ResolvedConfig, AdapterError> {
    let absolute = host::canonicalize(path).map_err(|error| {
        AdapterError::new(format!(
            "cannot locate configuration {}: {error}",
            path.display()
        ))
    })?;

    let bytes = host::read_bounded_file(
        &absolute,
        MAX_CONFIG_BYTES,
        "cannot open configuration",
        "cannot read configuration",
    )?;

    if bytes.len() as u64 > MAX_CONFIG_BYTES {
        return Err(AdapterError::new("configuration exceeds the 1 MiB limit"));
    }

    let config: RunnerConfig = serde_json::from_slice(&bytes)
        .map_err(|error| AdapterError::new(format!("invalid configuration JSON: {error}")))?;

    let directory = absolute
        .parent()
        .ok_or_else(|| AdapterError::new("configuration has no parent directory"))?;

    config.resolve_from(directory)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn example_config() -> RunnerConfig {
        RunnerConfig {
            schema: CONFIG_SCHEMA,
            target_root: "..".into(),
            runner_manifest: "Cargo.toml".into(),
            adapter_root: ".".into(),
            adapter_inputs: vec![
                "Cargo.toml".into(),
                "src/main.rs".into(),
                "src/adapter.rs".into(),
            ],
            lockfile: "Cargo.lock".into(),
            artifacts_dir: "artifacts".into(),
            target_config: json!({"nodes": 3}),
        }
    }

    #[test]
    fn paths_resolve_against_configuration_directory() {
        let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("example-target/.adv");

        let config = example_config();
        let resolved = config.resolve_from(&directory).unwrap();

        assert_eq!(resolved.target_root, directory.join(".."));
        assert_eq!(resolved.runner_manifest, directory.join("Cargo.toml"));
        assert_eq!(resolved.adapter_root, directory.join("."));
        assert_eq!(resolved.lockfile, directory.join("Cargo.lock"));
        assert_eq!(resolved.artifacts_dir, directory.join("artifacts"));
        assert_eq!(resolved.adapter_inputs, config.adapter_inputs);
        assert_eq!(resolved.target_config, config.target_config);

        let absolute_output = directory.join("external-output");
        let mut config = config;
        config.artifacts_dir = absolute_output.clone();

        assert_eq!(
            config.resolve_from(&directory).unwrap().artifacts_dir,
            absolute_output
        );
    }

    #[test]
    fn invalid_configuration_is_rejected() {
        let mut config = example_config();
        config.schema = 999;
        assert!(config.validate().is_err());

        let mut config = example_config();
        config.lockfile = PathBuf::new();
        assert!(config.validate().is_err());

        let mut config = example_config();
        config.adapter_inputs.clear();
        assert!(config.validate().is_err());

        let mut config = example_config();
        config.adapter_inputs.push("src/main.rs".into());
        assert!(config.validate().is_err());

        for invalid in ["../outside.rs", "/absolute.rs", "./main.rs"] {
            let mut config = example_config();
            config.adapter_inputs = vec![invalid.into()];
            assert!(config.validate().is_err());
        }
    }

    #[test]
    fn configuration_rejects_unknown_and_missing_fields() {
        let mut value = serde_json::to_value(example_config()).unwrap();
        value["unexpected"] = json!(true);

        assert!(serde_json::from_value::<RunnerConfig>(value).is_err());

        let mut value = serde_json::to_value(example_config()).unwrap();
        value.as_object_mut().unwrap().remove("lockfile");

        assert!(serde_json::from_value::<RunnerConfig>(value).is_err());
    }
}
