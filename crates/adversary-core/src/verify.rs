//! Repeated execution and exact-action replay verification.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::{
    Adapter, AdapterError, Outcome, RunConfig, RunReport, Trace, canonical_actions, canonical_json,
    engine::{MAX_CAMPAIGN_RUNS, MAX_CAMPAIGN_STEPS, MAX_ENABLED_ACTIONS, MAX_STEPS_PER_RUN},
    rng::run_seed,
    run_once,
};

#[derive(Debug, Error)]
pub enum VerifyError {
    #[error("verification infrastructure error: {0}")]
    Infrastructure(#[from] AdapterError),

    #[error("nondeterministic execution for seed {seed}: {message}")]
    Nondeterministic { seed: u64, message: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedSeed {
    pub run_seed: u64,
    pub outcome: Outcome,
    pub steps_executed: usize,
    pub trace_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationReport {
    pub seeds: Vec<VerifiedSeed>,
}

/// Verifies every requested seed, including seeds that find violations.
///
/// Each seed uses two exploration runs and one exact-action replay.
/// Checks determinism within one process only.
pub fn verify<A: Adapter>(
    config: &RunConfig,
    target_config: &Value,
) -> Result<VerificationReport, VerifyError> {
    config.validate()?;

    if config.runs > MAX_CAMPAIGN_RUNS || config.max_steps > MAX_STEPS_PER_RUN {
        return Err(AdapterError::new("verification run or step limit exceeded").into());
    }

    // Include all three executions in the verification work budget.
    let requested_steps = u64::from(config.runs) * u64::from(config.max_steps) * 3;

    if requested_steps > MAX_CAMPAIGN_STEPS {
        return Err(AdapterError::new("verification total step budget exceeded").into());
    }

    let mut result = VerificationReport { seeds: Vec::new() };

    for index in 0..config.runs {
        let seed = run_seed(config.master_seed, index);

        let first = run_once::<A>(seed, config.max_steps, target_config)?;
        ensure_execution_succeeded(&first)?;

        let second = run_once::<A>(seed, config.max_steps, target_config)?;
        ensure_execution_succeeded(&second)?;

        if first != second {
            return Err(mismatch(
                seed,
                "repeated exploration produced different reports",
            ));
        }

        let replayed = replay_run::<A>(&first, config.max_steps, target_config)?;

        if replayed != first {
            return Err(mismatch(
                seed,
                "exact-action replay differed from exploration",
            ));
        }

        result.seeds.push(VerifiedSeed {
            run_seed: seed,
            outcome: first.outcome,
            steps_executed: first.steps_executed(),
            trace_sha256: first.trace.sha256()?,
        });
    }

    Ok(result)
}

fn ensure_execution_succeeded(report: &RunReport) -> Result<(), VerifyError> {
    if report.outcome == Outcome::InfraError {
        return Err(report
            .error
            .clone()
            .unwrap_or_else(|| AdapterError::new("unspecified run error"))
            .into());
    }

    Ok(())
}

fn mismatch(seed: u64, message: impl Into<String>) -> VerifyError {
    VerifyError::Nondeterministic {
        seed,
        message: message.into(),
    }
}

fn replay_run<A: Adapter>(
    expected: &RunReport,
    max_steps: u32,
    target_config: &Value,
) -> Result<RunReport, VerifyError> {
    let seed = expected.run_seed;
    let mut adapter = A::new(seed, target_config)?;

    let mut report = RunReport {
        run_seed: seed,
        outcome: Outcome::Pass,
        trace: Trace::new(adapter.observe()),
        violation: None,
        error: None,
    };

    if let Err(violation) = adapter.check() {
        report.outcome = Outcome::Violation;
        report.violation = Some(violation);
        return Ok(report);
    }

    for step in &expected.trace.steps {
        let action: A::Action = serde_json::from_value(step.action.clone())
            .map_err(|error| mismatch(seed, format!("recorded action cannot decode: {error}")))?;

        if canonical_json(&action)? != canonical_json(&step.action)? {
            return Err(mismatch(seed, "recorded action changes when decoded"));
        }

        let enabled = adapter.enabled();

        if enabled.len() > MAX_ENABLED_ACTIONS {
            return Err(AdapterError::new("verification enabled action limit exceeded").into());
        }

        let legal = canonical_actions(enabled)?;

        if !legal.contains(&action) {
            return Err(mismatch(
                seed,
                "recorded action is not enabled during replay",
            ));
        }

        adapter.step(&action)?;
        report.trace.push(&action, adapter.observe())?;

        if let Err(violation) = adapter.check() {
            report.outcome = Outcome::Violation;
            report.violation = Some(violation);
            return Ok(report);
        }
    }

    // Match the engine's boundary semantics: reaching the step budget
    // is Pass, even if the last action also exhausted the action set.
    if report.steps_executed() < max_steps as usize {
        let enabled = adapter.enabled();

        if enabled.len() > MAX_ENABLED_ACTIONS {
            return Err(AdapterError::new("verification enabled action limit exceeded").into());
        }

        if canonical_actions(enabled)?.is_empty() {
            report.outcome = Outcome::Exhausted;
        } else {
            return Err(mismatch(
                seed,
                "recorded run ended early but legal actions remain",
            ));
        }
    }

    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Violation;
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_INSTANCE: AtomicU64 = AtomicU64::new(0);

    struct Probe {
        mode: String,
        instance: u64,
        steps: u32,
    }

    impl Adapter for Probe {
        type Action = u32;

        fn new(_seed: u64, config: &Value) -> Result<Self, AdapterError> {
            let mode = config["mode"].as_str().unwrap_or("normal");

            if mode == "init_error" {
                return Err(AdapterError::new("deliberate initialization error"));
            }

            // Deliberately violates fresh-state determinism for one test.
            // Other modes do not depend on this process-global counter.
            let instance = if mode == "changing" {
                NEXT_INSTANCE.fetch_add(1, Ordering::Relaxed)
            } else {
                0
            };

            Ok(Self {
                mode: mode.into(),
                instance,
                steps: 0,
            })
        }

        fn enabled(&self) -> Vec<u32> {
            match self.mode.as_str() {
                "initial_violation" => {
                    panic!("must stop at the initial violation")
                }
                "different_action" => vec![1],
                _ => vec![0],
            }
        }

        fn step(&mut self, action: &u32) -> Result<(), AdapterError> {
            if !self.enabled().contains(action) {
                return Err(AdapterError::new("action is not enabled"));
            }

            if self.mode == "step_error" {
                return Err(AdapterError::new("deliberate step error"));
            }

            self.steps += 1;
            Ok(())
        }

        fn observe(&self) -> Value {
            json!({
                "instance": self.instance,
                "steps": self.steps,
            })
        }

        fn check(&self) -> Result<(), Violation> {
            if self.mode == "initial_violation" {
                return Err(Violation {
                    id: "valid_initial_state".into(),
                    class: "invalid_initial_state".into(),
                    message: "deliberate initial-state failure".into(),
                    evidence: self.observe(),
                });
            }

            Ok(())
        }
    }

    fn config() -> RunConfig {
        RunConfig {
            master_seed: 42,
            runs: 2,
            max_steps: 3,
        }
    }

    #[test]
    fn verification_rejects_changing_initial_state() {
        let error = verify::<Probe>(&config(), &json!({"mode": "changing"})).unwrap_err();

        match error {
            VerifyError::Nondeterministic { seed, message } => {
                assert_eq!(seed, 42);
                assert!(message.contains("repeated exploration"));
            }
            other => panic!("expected nondeterminism, got {other}"),
        }
    }

    #[test]
    fn verification_preserves_infrastructure_error_classification() {
        for mode in ["init_error", "step_error"] {
            let error = verify::<Probe>(&config(), &json!({"mode": mode})).unwrap_err();

            assert!(
                matches!(error, VerifyError::Infrastructure(_)),
                "expected infrastructure error for {mode}, got {error}"
            );
        }
    }

    #[test]
    fn verification_accepts_repeatable_initial_violation() {
        let report = verify::<Probe>(&config(), &json!({"mode": "initial_violation"})).unwrap();

        assert_eq!(report.seeds.len(), 2);

        for seed in report.seeds {
            assert_eq!(seed.outcome, Outcome::Violation);
            assert_eq!(seed.steps_executed, 0);
        }
    }

    #[test]
    fn exact_action_replay_rejects_an_action_that_is_no_longer_legal() {
        let original = run_once::<Probe>(42, 3, &json!({"mode": "normal"})).unwrap();

        // The changed adapter enables action 1 instead of recorded action 0.
        let error =
            replay_run::<Probe>(&original, 3, &json!({"mode": "different_action"})).unwrap_err();

        match error {
            VerifyError::Nondeterministic { seed, message } => {
                assert_eq!(seed, 42);
                assert!(message.contains("not enabled"));
            }
            other => panic!("expected nondeterminism, got {other}"),
        }
    }

    #[test]
    fn verification_budget_includes_all_three_executions() {
        // One exploration campaign would fit, but two explorations
        // plus exact-action replay exceed the verification limit.
        let config = RunConfig {
            master_seed: 42,
            runs: 100,
            max_steps: 100_000,
        };

        let error = verify::<Probe>(&config, &json!({})).unwrap_err();

        match error {
            VerifyError::Infrastructure(error) => {
                assert!(error.message.contains("total step budget"));
            }
            other => panic!("expected budget error, got {other}"),
        }
    }
}
