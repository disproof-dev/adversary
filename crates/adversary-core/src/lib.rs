//! Deterministic simulation testing primitives for Adversary.

pub mod adapter;
pub mod artifact;
pub mod canonical;
pub mod cli;
pub mod config;
pub mod description;
pub mod engine;
pub mod host;
pub mod provenance;
pub mod replay;
pub mod rng;
pub mod shrink;
pub mod storage;
pub mod trace;
pub mod verify;

pub use adapter::{Adapter, AdapterError, Outcome, RunConfig, Violation};
pub use artifact::{Failure, Provenance};
pub use canonical::{canonical_actions, canonical_json};
pub use config::{ResolvedConfig, RunnerConfig, load_config};
pub use engine::{CampaignReport, RunReport, RunSummary, explore, run_once};
pub use provenance::{capture_provenance, hash_adapter_inputs};
pub use replay::{ReplayMode, ReplayReport, replay};
pub use shrink::{ShrinkReport, ShrinkStatus, shrink};
pub use storage::{FailureBundle, load_failure_bundle, write_failure_bundle, write_summary_bundle};
pub use trace::{Trace, TraceStep};
pub use verify::{VerificationReport, VerifiedSeed, VerifyError, verify};
