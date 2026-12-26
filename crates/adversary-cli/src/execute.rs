use adversary_core::AdapterError;
use adversary_host::runner::BuiltRunner;
pub use adversary_host::runner::RunExit;

use crate::request::RunRequest;

pub fn execute(request: &RunRequest) -> Result<RunExit, AdapterError> {
    BuiltRunner::build(request.runner())?.run(&request.runner_arguments())
}
