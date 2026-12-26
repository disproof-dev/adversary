//! Deterministic simulation testing primitives for Adversary.

pub const ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");

pub mod adapter;
pub mod artifact;
pub mod canonical;
pub mod description;
pub mod engine;
pub mod replay;
pub mod rng;
pub mod shrink;
pub mod trace;
pub mod verify;

pub use adapter::{Adapter, AdapterError, Outcome, RunConfig, Violation};
pub use artifact::{Failure, Provenance};
pub use canonical::{canonical_actions, canonical_json};
pub use engine::{CampaignReport, RunReport, RunSummary, explore, run_once};
pub use replay::{ReplayMode, ReplayReport, replay};
pub use shrink::{ShrinkReport, ShrinkStatus, shrink};
pub use trace::{Trace, TraceStep};
pub use verify::{VerificationReport, VerifiedSeed, VerifyError, verify};
