//! Host effects for runners and the global command wrapper.
use adversary_core::{AdapterError, Provenance};

pub mod config;
mod host;
pub mod provenance;
pub mod storage;

pub use config::{ResolvedConfig, RunnerConfig, load_config};
pub use host::{
    Stopwatch, TemporaryDirectory, arguments, artifact_directory, check_wrapper_source,
    current_provenance, print_stderr, print_stdout, print_usage, write_json,
};
#[cfg(feature = "cli-host")]
pub use host::{
    current_directory, initialize_scaffold, print_terminal_stderr, print_terminal_stdout,
};
pub use provenance::{capture_provenance, hash_adapter_inputs};
pub use storage::{FailureBundle, load_failure_bundle, write_failure_bundle, write_summary_bundle};

#[cfg(feature = "cli-host")]
pub use host::{
    RunnerTimeouts, build_runner, describe_runner, generate_runner_lockfile, publish_scaffold,
    run_runner, write_stderr,
};
#[cfg(feature = "cli-host")]
pub mod catalog;
#[cfg(feature = "cli-host")]
pub mod project;

#[cfg(feature = "cli-host")]
pub mod workspace;
