use std::path::{Path, PathBuf};

use adversary_core::{AdapterError, Provenance};
use adversary_host::{self as host, ResolvedConfig, load_config};

use crate::{project::RunnerRef, request::RunRequest};

/// The exit classification available from both current and legacy runners.
/// The runner writes its full report directly to stdout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunExit {
    Success,
    ConfirmedViolation,
    Error,
}

impl RunExit {
    pub fn code(self) -> u8 {
        match self {
            Self::Success => 0,
            Self::ConfirmedViolation => 1,
            Self::Error => 2,
        }
    }
}

pub fn execute(request: &RunRequest) -> Result<RunExit, AdapterError> {
    let timeouts = host::RunnerTimeouts::from_environment()?;
    let built = build(request.runner(), &timeouts)?;
    run_built(request, &built, &timeouts)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RunnerIdentity {
    pub config_path: PathBuf,
    pub config: ResolvedConfig,
    pub source: Provenance,
}

pub(crate) struct BuiltRunner {
    pub executable: PathBuf,
    pub identity: RunnerIdentity,
    pub source_snapshot: String,
}

impl BuiltRunner {
    pub fn ensure_identity(&self) -> Result<(), AdapterError> {
        let config = load_config(&self.identity.config_path)?;
        if config != self.identity.config || source_provenance(&config)? != self.identity.source {
            return Err(AdapterError::new(
                "configuration or source inputs changed during runner inspection",
            ));
        }
        Ok(())
    }
}

pub(crate) fn build(
    runner: &RunnerRef,
    timeouts: &host::RunnerTimeouts,
) -> Result<BuiltRunner, AdapterError> {
    let config_path = runner.config_path();
    let config = load_config(config_path)?;
    if &config != runner.config() {
        return Err(AdapterError::new(
            "configuration changed after runner resolution",
        ));
    }
    let before = source_provenance(&config)?;
    let manifest = config
        .runner_manifest
        .canonicalize()
        .map_err(|error| AdapterError::new(format!("cannot locate runner manifest: {error}")))?;
    let build = host::build_runner(&manifest, timeouts.build)?;
    let mut diagnostics = build.stderr;

    let messages =
        String::from_utf8(build.stdout).map_err(|error| AdapterError::new(error.to_string()))?;

    let executables = runner_executables(&manifest, &messages, &mut diagnostics)?;
    if !build.status.success() {
        return Err(AdapterError::new(format!(
            "runner build failed: {}\n{}",
            build.status,
            String::from_utf8_lossy(&diagnostics).trim_end()
        )));
    }
    host::write_stderr(&diagnostics)?;

    if executables.len() != 1 {
        return Err(AdapterError::new(
            "runner package must produce exactly one binary",
        ));
    }

    let executable = executables
        .into_iter()
        .next()
        .ok_or_else(|| AdapterError::new("runner executable is missing"))?;

    let after_config = load_config(config_path)?;

    if after_config != config || source_provenance(&after_config)? != before {
        return Err(AdapterError::new(
            "configuration or source inputs changed during the runner build",
        ));
    }

    let expected_source =
        serde_json::to_string(&before).map_err(|error| AdapterError::new(error.to_string()))?;

    Ok(BuiltRunner {
        executable,
        identity: RunnerIdentity {
            config_path: config_path.to_owned(),
            config,
            source: before,
        },
        source_snapshot: expected_source,
    })
}

pub(crate) fn run_built(
    request: &RunRequest,
    built: &BuiltRunner,
    timeouts: &host::RunnerTimeouts,
) -> Result<RunExit, AdapterError> {
    let code = host::run_runner(
        &built.executable,
        request.runner().working_dir(),
        &request.runner_arguments(),
        &built.source_snapshot,
        timeouts.run,
    )?;

    match code {
        Some(0) => Ok(RunExit::Success),
        Some(1) => Ok(RunExit::ConfirmedViolation),
        Some(2) => Ok(RunExit::Error),
        Some(code) => Err(AdapterError::new(format!(
            "runner exited with unexpected code {code}"
        ))),
        None => Err(AdapterError::new("runner terminated without an exit code")),
    }
}

fn source_provenance(config: &ResolvedConfig) -> Result<adversary_core::Provenance, AdapterError> {
    let inputs: Vec<&str> = config.adapter_inputs.iter().map(String::as_str).collect();

    adversary_host::capture_provenance(
        &config.target_root,
        &config.adapter_root,
        &inputs,
        &config.lockfile,
    )
}

fn runner_executables(
    manifest: &Path,
    messages: &str,
    diagnostics: &mut Vec<u8>,
) -> Result<std::collections::BTreeSet<PathBuf>, AdapterError> {
    let mut executables = std::collections::BTreeSet::new();

    for line in messages.lines() {
        let message: serde_json::Value = match serde_json::from_str(line) {
            Ok(message) => message,
            Err(_) => {
                // Other build tools can emit non-JSON output.
                diagnostics.extend_from_slice(line.as_bytes());
                diagnostics.push(b'\n');
                continue;
            }
        };

        if message["reason"] == "compiler-message"
            && let Some(rendered) = message["message"]["rendered"].as_str()
        {
            diagnostics.extend_from_slice(rendered.as_bytes());
        }

        if message["reason"] != "compiler-artifact" {
            continue;
        }

        let Some(message_manifest) = message["manifest_path"].as_str() else {
            continue;
        };

        let message_manifest = Path::new(message_manifest)
            .canonicalize()
            .map_err(|error| AdapterError::new(error.to_string()))?;

        if message_manifest != manifest {
            continue;
        }

        let is_binary = message["target"]["kind"]
            .as_array()
            .is_some_and(|kinds| kinds.iter().any(|kind| kind == "bin"));

        if is_binary && let Some(executable) = message["executable"].as_str() {
            executables.insert(PathBuf::from(executable));
        }
    }

    Ok(executables)
}
