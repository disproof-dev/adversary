use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use thiserror::Error;

/// Connects an actual implementation to the deterministic engine.
pub trait Adapter: Sized {
    type Action: Clone + Eq + Serialize + DeserializeOwned;

    /// Creates fresh state. All target randomness must derive from this seed.
    fn new(seed: u64, config: &Value) -> Result<Self, AdapterError>;

    /// Returns a finite set of concrete legal actions without changing state.
    ///
    /// The engine will canonicalize ordering and reject duplicates.
    fn enabled(&self) -> Vec<Self::Action>;

    /// Applies exactly one action, with bounded internal work.
    fn step(&mut self, action: &Self::Action) -> Result<(), AdapterError>;

    /// Returns a deterministic, JSON-serializable state observation.
    fn observe(&self) -> Value;

    /// Checks invariants without changing state.
    ///
    /// If several fail, returns the first in a fixed, documented order.
    fn check(&self) -> Result<(), Violation>;
}

/// A correctness property that the target violated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
#[error("{id} ({class}): {message}")]
pub struct Violation {
    pub id: String,
    pub class: String,
    pub message: String,
    pub evidence: Value,
}

/// A problem executing the adapter, rather than a confirmed target bug.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
#[error("{message}")]
pub struct AdapterError {
    pub message: String,
}

impl AdapterError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

/// Exploration settings owned by the engine.
///
/// Target-specific settings are supplied separately to `Adapter::new`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunConfig {
    pub master_seed: u64,
    pub runs: u32,
    pub max_steps: u32,
}

impl Default for RunConfig {
    fn default() -> Self {
        Self {
            master_seed: 42,
            runs: 1_000,
            max_steps: 200,
        }
    }
}

impl RunConfig {
    pub fn validate(&self) -> Result<(), AdapterError> {
        if self.runs == 0 {
            return Err(AdapterError::new("runs must be greater than zero"));
        }

        if self.max_steps == 0 {
            return Err(AdapterError::new("max_steps must be greater than zero"));
        }

        Ok(())
    }
}

/// Classification used in execution and replay reports.
///
/// Detailed evidence belongs in the corresponding report or artifact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Pass,
    Exhausted,
    Violation,
    InvalidReplay,
    Nondeterministic,
    InfraError,
}
