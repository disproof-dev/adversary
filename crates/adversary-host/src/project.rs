use std::path::{Path, PathBuf};

use adversary_core::{AdapterError, description::valid_identifier};

use crate::{ResolvedConfig, workspace as host};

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
                let directory = host::absolute_directory(invocation_dir)?;
                RunnerRef::load(&directory, path, &directory)
            }
            Self::Default | Self::Named(_) => Project::discover(invocation_dir)?.resolve(self),
        }
    }
}

#[derive(Debug)]
pub struct RunnerRef {
    config_path: PathBuf,
    working_dir: PathBuf,
    config: ResolvedConfig,
}

impl RunnerRef {
    fn load(base: &Path, path: &Path, working_dir: &Path) -> Result<Self, AdapterError> {
        let config_path = base.join(path);
        let config = host::runner_config(&config_path, path)?;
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

    pub fn working_dir(&self) -> &Path {
        &self.working_dir
    }

    pub fn refresh(&self) -> Result<Self, AdapterError> {
        Self::load(&self.working_dir, &self.config_path, &self.working_dir)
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
        let root = host::project_root(invocation_dir)?;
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
        let names = host::adapter_names(&self.root)?;
        let selections = std::iter::once(RunnerSelection::Default)
            .chain(names.into_iter().map(RunnerSelection::Named));
        Ok(selections
            .map(|selection| DiscoveredRunner {
                runner: self.resolve(&selection),
                selection,
            })
            .collect())
    }
}
