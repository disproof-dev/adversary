use adversary_core::{Adapter, AdapterError, Violation};
use serde_json::Value;

pub struct Target;

impl Adapter for Target {
    // Replace with a concrete, serializable action type.
    type Action = Value;

    fn new(_seed: u64, _config: &Value) -> Result<Self, AdapterError> {
        Err(AdapterError::new(
            "adapter not implemented: follow .adv/STARTUP.md",
        ))
    }

    fn enabled(&self) -> Vec<Self::Action> {
        unimplemented!("define concrete legal actions")
    }

    fn step(&mut self, _action: &Self::Action) -> Result<(), AdapterError> {
        unimplemented!("apply an action to the actual target implementation")
    }

    fn observe(&self) -> Value {
        unimplemented!("return deterministic observations")
    }

    fn check(&self) -> Result<(), Violation> {
        unimplemented!("implement independently justified invariants")
    }
}