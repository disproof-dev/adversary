//! Capability inspection builds and executes the selected runner.

use adversary_core::AdapterError;
pub use adversary_host::runner::RunnerCapabilities;
use adversary_host::runner::{BuiltRunner, RunnerIdentity};

use crate::{execute::RunExit, project::RunnerRef, request::RunRequest};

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
    let built = BuiltRunner::build(runner)?;
    inspect_built(&built)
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
    let built = BuiltRunner::build(&runner)?;
    if built.identity() != reviewed.identity.as_ref() {
        let fresh = inspect_built(&built)?;
        if reviewed.capabilities.property_ids() != fresh.capabilities.property_ids()
            || reviewed.identity.config != fresh.identity.config
        {
            return Ok(ReviewedRun::ReviewRequired(fresh));
        }
    }
    built
        .run(&request.runner_arguments())
        .map(ReviewedRun::Executed)
}

fn inspect_built(built: &BuiltRunner) -> Result<InspectedRunner, AdapterError> {
    Ok(InspectedRunner {
        capabilities: built.describe()?,
        identity: Box::new(built.identity().clone()),
    })
}
