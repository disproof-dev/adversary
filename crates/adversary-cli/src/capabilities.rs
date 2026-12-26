//! Capability inspection builds and executes the selected runner.

use std::process::Output;

use adversary_core::{AdapterError, description::RunnerDescription};
use adversary_host as host;

use crate::{
    execute::{self, BuiltRunner, RunExit, RunnerIdentity},
    project::RunnerRef,
    request::RunRequest,
};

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

/// Capability metadata bound to the runner configuration and source snapshot.
#[derive(Debug, Clone)]
pub struct InspectedRunner {
    identity: Box<RunnerIdentity>,
    capabilities: RunnerCapabilities,
}

impl InspectedRunner {
    pub fn capabilities(&self) -> &RunnerCapabilities {
        &self.capabilities
    }
}

#[derive(Debug)]
pub enum ReviewedRun {
    Executed(RunExit),
    ReviewRequired(InspectedRunner),
}

pub fn inspect_runner(runner: &RunnerRef) -> Result<InspectedRunner, AdapterError> {
    let timeouts = host::RunnerTimeouts::from_environment()?;
    let built = execute::build(runner, &timeouts)?;
    inspect_built(runner, &built, &timeouts)
}

/// Executes an all-check request after revalidating a previously reviewed runner.
/// If the check scope or config changed, returns the new description without launching the run.
pub fn execute_reviewed(
    request: &RunRequest,
    reviewed: &InspectedRunner,
) -> Result<ReviewedRun, AdapterError> {
    if request.runner().config_path() != reviewed.identity.config_path {
        return Err(AdapterError::new(
            "the reviewed description belongs to a different runner",
        ));
    }
    let runner = request.runner().refresh()?;
    let timeouts = host::RunnerTimeouts::from_environment()?;
    let built = execute::build(&runner, &timeouts)?;
    if built.identity != *reviewed.identity {
        let fresh = inspect_built(&runner, &built, &timeouts)?;
        if reviewed.capabilities.property_ids() != fresh.capabilities.property_ids()
            || reviewed.identity.config != fresh.identity.config
        {
            return Ok(ReviewedRun::ReviewRequired(fresh));
        }
    }
    execute::run_built(request, &built, &timeouts).map(ReviewedRun::Executed)
}

fn inspect_built(
    runner: &RunnerRef,
    built: &BuiltRunner,
    timeouts: &host::RunnerTimeouts,
) -> Result<InspectedRunner, AdapterError> {
    let output = host::describe_runner(
        &built.executable,
        runner.working_dir(),
        runner.config_path(),
        &built.source_snapshot,
        timeouts.run,
    )?;
    let capabilities = parse_description(output)?;
    built.ensure_identity()?;
    Ok(InspectedRunner {
        identity: Box::new(built.identity.clone()),
        capabilities,
    })
}

fn parse_description(output: Output) -> Result<RunnerCapabilities, AdapterError> {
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

    let invalid = |error: &dyn std::fmt::Display| {
        AdapterError::new(format!("invalid runner description: {error}"))
    };
    let description: RunnerDescription =
        serde_json::from_slice(&output.stdout).map_err(|error| invalid(&error))?;
    description.validate().map_err(|error| invalid(&error))?;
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
