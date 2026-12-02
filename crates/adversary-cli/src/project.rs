use std::{
    fs, io,
    path::{Path, PathBuf},
};

use adversary_core::{AdapterError, ResolvedConfig, host, load_config};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct AdapterName(String);

impl AdapterName {
    pub fn parse(name: String) -> Result<Self, AdapterError> {
        if name == "default" {
            return Err(AdapterError::new(
                "adapter name 'default' is reserved; omit --adapter to use the default runner",
            ));
        }
        if name == "sessions" {
            return Err(AdapterError::new("adapter name 'sessions' is reserved"));
        }

        if !valid_identifier(&name) {
            return Err(AdapterError::new(format!(
                "invalid adapter name {name:?}; expected a lowercase letter followed by up to 63 lowercase letters, digits, underscores or hyphens"
            )));
        }

        Ok(Self(name))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

pub(crate) fn valid_identifier(name: &str) -> bool {
    let bytes = name.as_bytes();
    matches!(bytes.first(), Some(b'a'..=b'z'))
        && bytes.len() <= 64
        && bytes[1..]
            .iter()
            .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunnerSelection {
    Default,
    Named(AdapterName),
    Config(PathBuf),
}

impl RunnerSelection {
    pub fn from_options(
        config: Option<PathBuf>,
        name: Option<String>,
    ) -> Result<Self, AdapterError> {
        match (config, name) {
            (None, None) => Ok(Self::Default),
            (Some(path), None) => Ok(Self::Config(path)),
            (None, Some(name)) => Ok(Self::Named(AdapterName::parse(name)?)),
            (Some(_), Some(_)) => Err(AdapterError::new(
                "--adapter and --config cannot be used together; try adv verify --adapter storage",
            )),
        }
    }

    pub fn resolve(&self, invocation_dir: &Path) -> Result<RunnerRef, AdapterError> {
        match self {
            Self::Config(path) => {
                let directory = std::path::absolute(invocation_dir).map_err(|error| {
                    AdapterError::new(format!("cannot resolve invocation directory: {error}"))
                })?;
                RunnerRef::load(&directory, path, &directory)
            }
            Self::Default | Self::Named(_) => Project::discover(invocation_dir)?.resolve(self),
        }
    }
}

#[derive(Debug)]
pub struct RunnerRef {
    config_path: PathBuf,
    pub(crate) working_dir: PathBuf,
    config: ResolvedConfig,
}

impl RunnerRef {
    fn load(base: &Path, path: &Path, working_dir: &Path) -> Result<Self, AdapterError> {
        let config_path = base.join(path);
        // Keep the spelling users typed in diagnostics, and retain the lookup
        // path so execution can detect a config replaced after discovery.
        host::canonicalize(&config_path).map_err(|error| {
            AdapterError::new(format!(
                "cannot locate configuration {}: {error}",
                path.display()
            ))
        })?;
        let config = load_config(&config_path)
            .map_err(|error| AdapterError::new(format!("{}: {error}", config_path.display())))?;
        Ok(Self {
            config_path,
            working_dir: working_dir.to_owned(),
            config,
        })
    }

    pub fn config_path(&self) -> &Path {
        &self.config_path
    }

    pub fn config(&self) -> &ResolvedConfig {
        &self.config
    }
}

#[derive(Debug)]
pub struct Project {
    root: PathBuf,
}

#[derive(Debug)]
pub struct DiscoveredRunner {
    pub selection: RunnerSelection,
    pub runner: Result<RunnerRef, AdapterError>,
}

impl Project {
    pub fn discover(invocation_dir: &Path) -> Result<Self, AdapterError> {
        let root = host::git_worktree_root(invocation_dir).map_err(|error| {
            AdapterError::new(format!(
                "cannot discover an Adversary project from {}: {error}",
                invocation_dir.display()
            ))
        })?;
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn resolve(&self, selection: &RunnerSelection) -> Result<RunnerRef, AdapterError> {
        let config_path = match selection {
            RunnerSelection::Default => PathBuf::from(".adv/adv.json"),
            RunnerSelection::Named(name) => Path::new(".adv/adapters")
                .join(name.as_str())
                .join("adv.json"),
            RunnerSelection::Config(_) => unreachable!("explicit configs bypass project discovery"),
        };
        RunnerRef::load(&self.root, &config_path, &self.root)
    }

    /// Lists configured candidates without building or launching any runner.
    /// Keep a diagnostic on a broken entry so clients can still use its siblings.
    pub fn runners(&self) -> Result<Vec<DiscoveredRunner>, AdapterError> {
        let adapters = self.root.join(".adv/adapters");
        let mut selections = vec![RunnerSelection::Default];
        match fs::read_dir(&adapters) {
            Ok(entries) => {
                let mut names = Vec::new();
                let inspect_error = |error: io::Error| {
                    AdapterError::new(format!("cannot list {}: {error}", adapters.display()))
                };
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
                selections.extend(names.into_iter().map(RunnerSelection::Named));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(AdapterError::new(format!(
                    "cannot list {}: {error}",
                    adapters.display()
                )));
            }
        }
        Ok(selections
            .into_iter()
            .map(|selection| DiscoveredRunner {
                runner: self.resolve(&selection),
                selection,
            })
            .collect())
    }
}
