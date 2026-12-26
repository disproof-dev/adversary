//! A runner keeps the working directory, source snapshot and limits from one build.
//! Cargo messages, child process diagnostics and legacy probing stay here.
use std::{
    path::{Path, PathBuf},
    process::Output,
};

use crate::{ResolvedConfig, host, load_config, project::RunnerRef};
use adversary_core::{AdapterError, Provenance, description::RunnerDescription};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunnerCapabilities {
    /// Older runners expose only opaque All, with no property selection.
    Legacy,
    Described(RunnerDescription),
}

impl RunnerCapabilities {
    pub fn property_ids(&self) -> Option<&[String]> {
        match self {
            Self::Legacy => None,
            Self::Described(description) => description.property_ids.as_deref(),
        }
    }
}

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerIdentity {
    pub config_path: PathBuf,
    pub config: ResolvedConfig,
    source: Provenance,
}

pub struct BuiltRunner {
    identity: RunnerIdentity,
    executable: PathBuf,
    working_dir: PathBuf,
    source_snapshot: String,
    run_timeout: std::time::Duration,
}

impl BuiltRunner {
    pub fn build(runner: &RunnerRef) -> Result<Self, AdapterError> {
        let timeouts = host::RunnerTimeouts::from_environment()?;
        let config_path = runner.config_path();
        let config = load_config(config_path)?;
        if &config != runner.config() {
            return Err(AdapterError::new(
                "configuration changed after runner resolution",
            ));
        }
        let before = config.capture_provenance()?;
        let executable = compile(&config.runner_manifest, timeouts.build)?;
        let after_config = load_config(config_path)?;

        if after_config != config || after_config.capture_provenance()? != before {
            return Err(AdapterError::new(
                "configuration or source inputs changed during the runner build",
            ));
        }

        let expected_source =
            serde_json::to_string(&before).map_err(|error| AdapterError::new(error.to_string()))?;

        Ok(Self {
            executable,
            working_dir: runner.working_dir().to_owned(),
            identity: RunnerIdentity {
                config_path: config_path.to_owned(),
                config,
                source: before,
            },
            source_snapshot: expected_source,
            run_timeout: timeouts.run,
        })
    }

    pub fn identity(&self) -> &RunnerIdentity {
        &self.identity
    }

    pub fn describe(&self) -> Result<RunnerCapabilities, AdapterError> {
        let output = host::describe_runner(
            &self.executable,
            &self.working_dir,
            &self.identity.config_path,
            &self.source_snapshot,
            self.run_timeout,
        )?;
        let capabilities = parse_description(&output)?;
        let config = load_config(&self.identity.config_path)?;
        if config != self.identity.config || config.capture_provenance()? != self.identity.source {
            return Err(AdapterError::new(
                "configuration or source inputs changed during runner inspection",
            ));
        }
        Ok(capabilities)
    }

    pub fn run(self, arguments: &[std::ffi::OsString]) -> Result<RunExit, AdapterError> {
        let code = host::run_runner(
            &self.executable,
            &self.working_dir,
            &self.identity.config_path,
            arguments,
            &self.source_snapshot,
            self.run_timeout,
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
}

fn compile(manifest: &Path, build_timeout: std::time::Duration) -> Result<PathBuf, AdapterError> {
    let manifest = manifest
        .canonicalize()
        .map_err(|error| AdapterError::new(format!("cannot locate runner manifest: {error}")))?;
    let build = host::build_runner(&manifest, build_timeout)?;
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

    let mut executables = executables.into_iter();
    match (executables.next(), executables.next()) {
        (Some(executable), None) => Ok(executable),
        _ => Err(AdapterError::new(
            "runner package must produce exactly one binary",
        )),
    }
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

fn parse_description(output: &Output) -> Result<RunnerCapabilities, AdapterError> {
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if output.status.code() == Some(2) && output.stdout.is_empty() && legacy_diagnostic(&stderr)
        {
            return Ok(RunnerCapabilities::Legacy);
        }
        return Err(AdapterError::new(format!(
            "runner description failed: {}\n{}",
            output.status,
            stderr.trim_end()
        )));
    }

    fn invalid(error: impl std::fmt::Display) -> AdapterError {
        AdapterError::new(format!("invalid runner description: {error}"))
    }
    let description: RunnerDescription = serde_json::from_slice(&output.stdout).map_err(invalid)?;
    description.validate().map_err(invalid)?;
    host::write_stderr(&output.stderr)?;
    Ok(RunnerCapabilities::Described(description))
}

fn legacy_diagnostic(stderr: &str) -> bool {
    let mut lines = stderr.trim_end().lines();
    lines.next() == Some("error: unrecognized subcommand 'describe'")
        && lines.next() == Some("")
        && lines.next().is_some_and(|usage| {
            usage
                .strip_prefix("Usage: ")
                .and_then(|usage| usage.strip_suffix(" [OPTIONS] <COMMAND>"))
                .is_some_and(|name| !name.is_empty())
        })
        && lines.next() == Some("")
        && lines.next() == Some("For more information, try '--help'.")
        && lines.next().is_none()
}
