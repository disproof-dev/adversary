use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{AdapterError, canonical::canonical_json};

/// Initial state plus the exact actions and observations that followed.
///
/// Timing and machine-specific metadata must stay outside this structure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trace {
    pub initial: Value,
    pub steps: Vec<TraceStep>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceStep {
    pub action: Value,
    pub observation: Value,
}

impl Trace {
    pub fn new(initial: Value) -> Self {
        Self {
            initial,
            steps: Vec::new(),
        }
    }

    pub fn push<A: Serialize>(
        &mut self,
        action: &A,
        observation: Value,
    ) -> Result<(), AdapterError> {
        let action =
            serde_json::to_value(action).map_err(|error| AdapterError::new(error.to_string()))?;

        self.steps.push(TraceStep {
            action,
            observation,
        });

        Ok(())
    }

    pub fn sha256(&self) -> Result<String, AdapterError> {
        use std::fmt::Write;

        let bytes = canonical_json(self)?;
        let digest = Sha256::digest(bytes);
        let mut hex = String::with_capacity(64);

        for byte in digest.iter() {
            write!(&mut hex, "{byte:02x}").expect("writing to a String cannot fail");
        }

        Ok(hex)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn hash_includes_initial_state() {
        let first = Trace::new(json!({"count": 0}));
        let second = Trace::new(json!({"count": 1}));

        assert_ne!(first.sha256().unwrap(), second.sha256().unwrap());
    }

    #[test]
    fn hash_includes_actions() {
        let mut first = Trace::new(json!({}));
        first.push(&"deliver", json!({"count": 1})).unwrap();

        let mut second = Trace::new(json!({}));
        second.push(&"retry", json!({"count": 1})).unwrap();

        assert_ne!(first.sha256().unwrap(), second.sha256().unwrap());
    }

    #[test]
    fn hash_includes_observations() {
        let mut first = Trace::new(json!({}));
        first.push(&"deliver", json!({"count": 1})).unwrap();

        let mut second = Trace::new(json!({}));
        second.push(&"deliver", json!({"count": 2})).unwrap();

        assert_ne!(first.sha256().unwrap(), second.sha256().unwrap());
    }
}
