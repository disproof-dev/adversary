//! Deletion-only shrinking of replay-confirmed failures.

use serde::{Deserialize, Serialize};

use crate::{
    Adapter, AdapterError, Failure, Outcome, Provenance, ReplayMode, Trace, canonical_actions,
    canonical_json, engine::MAX_ENABLED_ACTIONS, replay,
};

pub const DEFAULT_SHRINK_ATTEMPTS: u32 = 500;
pub const MAX_SHRINK_ATTEMPTS: u32 = 100_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShrinkStatus {
    BudgetLimited,
    Deletion1Minimal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShrinkReport {
    pub original_actions: usize,
    pub attempts: u32,
    pub status: ShrinkStatus,
    pub minimized: Failure,
    pub minimized_trace: Trace,
}

/// Shrinks a failure without modifying the original.
///
/// The attempt budget counts candidate executions only. The original and
/// final artifacts are each strictly replayed twice outside that budget.
pub fn shrink<A: Adapter>(
    original: &Failure,
    current: &Provenance,
    max_attempts: u32,
) -> Result<ShrinkReport, AdapterError> {
    if max_attempts == 0 || max_attempts > MAX_SHRINK_ATTEMPTS {
        return Err(AdapterError::new(format!(
            "shrink attempts must be between 1 and {MAX_SHRINK_ATTEMPTS}"
        )));
    }

    for _ in 0..2 {
        require_confirmation::<A>(original, current)?;
    }

    let mut best = original.clone();
    let mut attempts = 0;

    // Try contiguous chunks, starting at approximately half the sequence.
    let mut chunk_size = (best.actions.len() / 2).max(2);

    while chunk_size >= 2 && best.actions.len() >= 2 {
        let mut start = 0;

        while start < best.actions.len() && attempts < max_attempts {
            let end = (start + chunk_size).min(best.actions.len());
            let mut actions = best.actions.clone();
            actions.drain(start..end);
            attempts += 1;

            if let Some(shorter) = evaluate_candidate::<A>(&best, actions)? {
                best = shorter;

                // Earlier removals may become possible after a reduction.
                start = 0;
            } else {
                start = end;
            }
        }

        if attempts == max_attempts {
            break;
        }

        chunk_size /= 2;
    }

    // A complete unsuccessful single-deletion pass establishes
    // deletion-1-minimality. Restart after each accepted removal.
    let mut index = 0;

    while index < best.actions.len() && attempts < max_attempts {
        let mut actions = best.actions.clone();
        actions.remove(index);
        attempts += 1;

        if let Some(shorter) = evaluate_candidate::<A>(&best, actions)? {
            best = shorter;
            index = 0;
        } else {
            index += 1;
        }
    }

    let status = if index == best.actions.len() {
        ShrinkStatus::Deletion1Minimal
    } else {
        ShrinkStatus::BudgetLimited
    };

    require_confirmation::<A>(&best, current)?;
    let minimized_trace = require_confirmation::<A>(&best, current)?;

    Ok(ShrinkReport {
        original_actions: original.actions.len(),
        attempts,
        status,
        minimized: best,
        minimized_trace,
    })
}

fn require_confirmation<A: Adapter>(
    failure: &Failure,
    current: &Provenance,
) -> Result<Trace, AdapterError> {
    let report = replay::<A>(failure, current, ReplayMode::Strict)?;

    if report.outcome != Outcome::Violation {
        return Err(AdapterError::new(format!(
            "shrink replay confirmation failed: {}",
            report.reason
        )));
    }

    Ok(report.trace)
}

/// Returns None for an invalid or non-reproducing candidate.
/// Adapter/infrastructure errors abort shrinking instead of being hidden.
fn evaluate_candidate<A: Adapter>(
    reference: &Failure,
    actions: Vec<serde_json::Value>,
) -> Result<Option<Failure>, AdapterError> {
    let mut adapter = A::new(reference.run_seed, &reference.config)?;
    let mut trace = Trace::new(adapter.observe());
    let mut violation = adapter.check().err();

    for recorded in &actions {
        // Do not silently truncate actions after an earlier violation.
        if violation.is_some() {
            return Ok(None);
        }

        let action: A::Action = match serde_json::from_value(recorded.clone()) {
            Ok(action) => action,
            Err(_) => return Ok(None),
        };

        if canonical_json(&action)? != canonical_json(recorded)? {
            return Ok(None);
        }

        let enabled = adapter.enabled();

        if enabled.len() > MAX_ENABLED_ACTIONS {
            return Err(AdapterError::new("shrink enabled action limit exceeded"));
        }

        let legal = canonical_actions(enabled)?;

        if !legal.contains(&action) {
            return Ok(None);
        }

        adapter.step(&action)?;
        trace.push(&action, adapter.observe())?;
        violation = adapter.check().err();
    }

    let Some(violation) = violation else {
        return Ok(None);
    };

    if violation.id != reference.violation.id || violation.class != reference.violation.class {
        return Ok(None);
    }

    let mut candidate = reference.clone();
    candidate.actions = actions;
    candidate.violation = violation;
    candidate.trace_sha256 = trace.sha256()?;
    candidate.validate()?;

    Ok(Some(candidate))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Violation;
    use serde_json::{Value, json};

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    enum Action {
        Prepare,
        Trigger,
    }

    struct TwoFailures {
        prepared: bool,
        triggered: bool,
        change_id: bool,
    }

    impl Adapter for TwoFailures {
        type Action = Action;

        fn new(_seed: u64, config: &Value) -> Result<Self, AdapterError> {
            Ok(Self {
                prepared: false,
                triggered: false,
                change_id: config["change_id"].as_bool().unwrap_or(false),
            })
        }

        fn enabled(&self) -> Vec<Action> {
            if self.triggered {
                return vec![];
            }

            if self.prepared {
                vec![Action::Trigger]
            } else {
                vec![Action::Prepare, Action::Trigger]
            }
        }

        fn step(&mut self, action: &Action) -> Result<(), AdapterError> {
            if !self.enabled().contains(action) {
                return Err(AdapterError::new("action is not enabled"));
            }

            match action {
                Action::Prepare => self.prepared = true,
                Action::Trigger => self.triggered = true,
            }

            Ok(())
        }

        fn observe(&self) -> Value {
            json!({
                "prepared": self.prepared,
                "triggered": self.triggered,
            })
        }

        fn check(&self) -> Result<(), Violation> {
            if !self.triggered {
                return Ok(());
            }

            let unrelated = !self.prepared;

            Err(Violation {
                id: if unrelated && self.change_id {
                    "other_property"
                } else {
                    "target_property"
                }
                .into(),
                class: if unrelated && !self.change_id {
                    "other_failure"
                } else {
                    "target_failure"
                }
                .into(),
                message: "deliberate test failure".into(),
                evidence: self.observe(),
            })
        }
    }

    fn original_failure(change_id: bool) -> Failure {
        let config = json!({"change_id": change_id});
        let actions = [Action::Prepare, Action::Trigger];

        let mut adapter = TwoFailures::new(42, &config).unwrap();
        let mut trace = Trace::new(adapter.observe());

        for action in &actions {
            adapter.check().unwrap();
            adapter.step(action).unwrap();
            trace.push(action, adapter.observe()).unwrap();
        }

        // Synthetic provenance for this unit test only.
        Failure {
            schema: 1,
            provenance: Provenance {
                engine_version: env!("CARGO_PKG_VERSION").into(),
                target_commit: "a".repeat(40),
                target_patch_sha256: "b".repeat(64),
                adapter_sha256: "c".repeat(64),
                lock_sha256: "d".repeat(64),
                toolchain: "test-toolchain".into(),
            },
            master_seed: 42,
            run_seed: 42,
            config,
            actions: actions
                .iter()
                .map(|action| serde_json::to_value(action).unwrap())
                .collect(),
            violation: adapter.check().unwrap_err(),
            trace_sha256: trace.sha256().unwrap(),
            trace_file: "trace.jsonl".into(),
        }
    }

    #[test]
    fn shrinking_rejects_different_invariant_or_failure_class() {
        for change_id in [false, true] {
            let original = original_failure(change_id);

            // Removing Prepare leaves a legal Trigger, but causes a
            // different failure. Confirm that distinction explicitly.
            let mut alternate = TwoFailures::new(42, &original.config).unwrap();

            alternate.step(&Action::Trigger).unwrap();
            let other = alternate.check().unwrap_err();

            if change_id {
                assert_ne!(other.id, original.violation.id);
                assert_eq!(other.class, original.violation.class);
            } else {
                assert_eq!(other.id, original.violation.id);
                assert_ne!(other.class, original.violation.class);
            }

            let report = shrink::<TwoFailures>(&original, &original.provenance, 500).unwrap();

            assert_eq!(report.minimized, original);
            assert_eq!(report.minimized.actions.len(), 2);
            assert_eq!(report.status, ShrinkStatus::Deletion1Minimal);
        }
    }

    #[test]
    fn shrinking_rejects_an_unconfirmed_original() {
        let mut original = original_failure(false);
        original.trace_sha256 = "0".repeat(64);

        let error = shrink::<TwoFailures>(&original, &original.provenance, 500).unwrap_err();

        assert!(error.message.contains("replay confirmation failed"));
    }
}
