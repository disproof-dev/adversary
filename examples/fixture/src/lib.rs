//! Two-replica fixture for validating Adversary's testing machinery.

use std::collections::{BTreeMap, BTreeSet};

use adversary_core::{Adapter, AdapterError, Violation};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const REPLICAS: usize = 2;
const MAX_OPERATIONS: u32 = 2;

/// The sender is the fixture's single implicit client.
///
/// Retries retain the operation and destination but increment the attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct MessageId {
    pub operation: u32,
    pub to: usize,
    pub attempt: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Action {
    Propose,
    Deliver { message: MessageId },
    Drop { message: MessageId },
    Retry { operation: u32, to: usize },
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct FixtureConfig {
    buggy: bool,
}

pub struct Fixture {
    buggy: bool,
    next_operation: u32,

    // For each operation, record the last attempt sent to each replica.
    attempts: BTreeMap<u32, [u32; REPLICAS]>,

    // Each ID denotes one independently deliverable or droppable message.
    pending: BTreeSet<MessageId>,

    // Actual application counts, including erroneous duplicate applications.
    applied: [BTreeMap<u32, u32>; REPLICAS],
}

impl Adapter for Fixture {
    type Action = Action;

    fn new(_seed: u64, config: &Value) -> Result<Self, AdapterError> {
        let config: FixtureConfig = serde_json::from_value(config.clone())
            .map_err(|error| AdapterError::new(format!("invalid fixture config: {error}")))?;

        Ok(Self {
            buggy: config.buggy,
            next_operation: 0,
            attempts: BTreeMap::new(),
            pending: BTreeSet::new(),
            applied: std::array::from_fn(|_| BTreeMap::new()),
        })
    }

    fn enabled(&self) -> Vec<Action> {
        let mut actions = Vec::new();

        if self.next_operation < MAX_OPERATIONS {
            actions.push(Action::Propose);
        }

        for &message in &self.pending {
            actions.push(Action::Deliver { message });
            actions.push(Action::Drop { message });
        }

        for (&operation, attempts) in &self.attempts {
            for (to, &attempt) in attempts.iter().enumerate() {
                if attempt == 0 {
                    actions.push(Action::Retry { operation, to });
                }
            }
        }

        actions
    }

    fn step(&mut self, action: &Action) -> Result<(), AdapterError> {
        if !self.enabled().contains(action) {
            return Err(AdapterError::new(format!(
                "action is not enabled: {action:?}"
            )));
        }

        match *action {
            Action::Propose => {
                let operation = self.next_operation;
                self.next_operation += 1;
                self.attempts.insert(operation, [0; REPLICAS]);

                for to in 0..REPLICAS {
                    self.pending.insert(MessageId {
                        operation,
                        to,
                        attempt: 0,
                    });
                }
            }

            Action::Deliver { message } => {
                self.pending.remove(&message);

                let count = self.applied[message.to]
                    .entry(message.operation)
                    .or_default();

                if self.buggy || *count == 0 {
                    *count += 1;
                }
            }

            Action::Drop { message } => {
                self.pending.remove(&message);
            }

            Action::Retry { operation, to } => {
                let attempts = self.attempts.get_mut(&operation).ok_or_else(|| {
                    AdapterError::new("enabled retry references missing operation")
                })?;

                attempts[to] += 1;

                self.pending.insert(MessageId {
                    operation,
                    to,
                    attempt: attempts[to],
                });
            }
        }

        Ok(())
    }

    fn observe(&self) -> Value {
        // Represent maps as ordered records so the observation has explicit,
        // stable ordering and does not depend on JSON object key behavior.
        let attempts: Vec<_> = self
            .attempts
            .iter()
            .map(|(&operation, attempts)| {
                json!({
                    "operation": operation,
                    "attempts": attempts,
                })
            })
            .collect();

        let replicas: Vec<_> = self
            .applied
            .iter()
            .enumerate()
            .map(|(node, applied)| {
                let operations: Vec<_> = applied
                    .iter()
                    .map(|(&operation, &count)| {
                        json!({
                            "operation": operation,
                            "count": count,
                        })
                    })
                    .collect();

                json!({
                    "node": node,
                    "applied": operations,
                })
            })
            .collect();

        json!({
            "buggy": self.buggy,
            "next_operation": self.next_operation,
            "attempts": attempts,
            "pending": self.pending,
            "replicas": replicas,
        })
    }

    fn check(&self) -> Result<(), Violation> {
        // Node order, then operation order, fixes which violation is returned.
        for (node, applied) in self.applied.iter().enumerate() {
            for (&operation, &count) in applied {
                if count > 1 {
                    return Err(Violation {
                        id: "at_most_once_apply".into(),
                        class: "duplicate_apply".into(),
                        message: format!("node {node} applied operation {operation} {count} times"),
                        evidence: json!({
                            "node": node,
                            "operation": operation,
                            "count": count,
                        }),
                    });
                }
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn duplicate_delivery_sequence() -> Vec<Action> {
        vec![
            Action::Propose,
            Action::Deliver {
                message: MessageId {
                    operation: 0,
                    to: 0,
                    attempt: 0,
                },
            },
            Action::Retry {
                operation: 0,
                to: 0,
            },
            Action::Deliver {
                message: MessageId {
                    operation: 0,
                    to: 0,
                    attempt: 1,
                },
            },
        ]
    }

    #[test]
    fn correct_mode_suppresses_duplicate_application() {
        let mut fixture = Fixture::new(42, &json!({})).unwrap();
        fixture.check().unwrap();

        for action in duplicate_delivery_sequence() {
            assert!(fixture.enabled().contains(&action));
            fixture.step(&action).unwrap();
            fixture.check().unwrap();
        }

        assert_eq!(fixture.applied[0].get(&0), Some(&1));
    }

    #[test]
    fn buggy_mode_reports_duplicate_application() {
        let mut fixture = Fixture::new(42, &json!({"buggy": true})).unwrap();
        fixture.check().unwrap();

        let actions = duplicate_delivery_sequence();

        for action in &actions[..3] {
            fixture.step(action).unwrap();
            fixture.check().unwrap();
        }

        fixture.step(&actions[3]).unwrap();

        let violation = fixture.check().unwrap_err();
        assert_eq!(violation.id, "at_most_once_apply");
        assert_eq!(violation.class, "duplicate_apply");
        assert_eq!(
            violation.evidence,
            json!({"node": 0, "operation": 0, "count": 2})
        );
    }

    #[test]
    fn delivered_message_cannot_be_delivered_again() {
        let mut fixture = Fixture::new(42, &json!({})).unwrap();
        fixture.step(&Action::Propose).unwrap();

        let deliver = Action::Deliver {
            message: MessageId {
                operation: 0,
                to: 0,
                attempt: 0,
            },
        };

        fixture.step(&deliver).unwrap();
        let before = fixture.observe();

        assert!(fixture.step(&deliver).is_err());
        assert_eq!(fixture.observe(), before);
    }

    #[test]
    fn dropped_message_can_be_retried_with_a_new_id() {
        let mut fixture = Fixture::new(42, &json!({})).unwrap();
        fixture.step(&Action::Propose).unwrap();

        let original = MessageId {
            operation: 0,
            to: 1,
            attempt: 0,
        };

        fixture.step(&Action::Drop { message: original }).unwrap();
        assert!(
            !fixture
                .enabled()
                .contains(&Action::Deliver { message: original })
        );

        fixture
            .step(&Action::Retry {
                operation: 0,
                to: 1,
            })
            .unwrap();

        fixture
            .step(&Action::Deliver {
                message: MessageId {
                    attempt: 1,
                    ..original
                },
            })
            .unwrap();

        fixture.check().unwrap();
        assert_eq!(fixture.applied[1].get(&0), Some(&1));
    }

    #[test]
    fn initialization_does_not_share_state() {
        let mut first = Fixture::new(42, &json!({})).unwrap();
        let second = Fixture::new(42, &json!({})).unwrap();
        let initial = second.observe();

        first.step(&Action::Propose).unwrap();

        assert_ne!(first.observe(), initial);
        assert_eq!(second.observe(), initial);
        assert_eq!(Fixture::new(42, &json!({})).unwrap().observe(), initial);
    }

    fn scripted_trace(buggy: bool) -> (adversary_core::Trace, Option<Violation>) {
        let mut fixture = Fixture::new(42, &json!({"buggy": buggy})).unwrap();

        let mut trace = adversary_core::Trace::new(fixture.observe());
        fixture.check().unwrap();

        for action in duplicate_delivery_sequence() {
            let legal = adversary_core::canonical_actions(fixture.enabled()).unwrap();

            assert!(legal.contains(&action));
            fixture.step(&action).unwrap();
            trace.push(&action, fixture.observe()).unwrap();

            if let Err(violation) = fixture.check() {
                return (trace, Some(violation));
            }
        }

        (trace, None)
    }

    #[test]
    fn scripted_executions_have_identical_hashes() {
        for buggy in [false, true] {
            let (first_trace, first_violation) = scripted_trace(buggy);
            let (second_trace, second_violation) = scripted_trace(buggy);

            assert_eq!(first_trace, second_trace);
            assert_eq!(
                first_trace.sha256().unwrap(),
                second_trace.sha256().unwrap()
            );
            assert_eq!(first_violation, second_violation);
            assert_eq!(first_violation.is_some(), buggy);
            assert_eq!(first_trace.steps.len(), 4);
        }
    }

    #[test]
    fn engine_repeats_identical_traces_and_outcomes() {
        for buggy in [false, true] {
            let config = json!({"buggy": buggy});

            for seed in 42..52 {
                let first = adversary_core::run_once::<Fixture>(seed, 200, &config).unwrap();

                let second = adversary_core::run_once::<Fixture>(seed, 200, &config).unwrap();

                assert_eq!(first, second);
                assert_eq!(
                    first.trace.sha256().unwrap(),
                    second.trace.sha256().unwrap()
                );
            }
        }
    }

    #[test]
    fn correct_fixture_passes_ten_exploration_seeds() {
        for seed in 42..52 {
            let report = adversary_core::run_once::<Fixture>(seed, 200, &json!({})).unwrap();

            // This bounded fixture runs out of actions well before 200 steps.
            assert_eq!(report.outcome, adversary_core::Outcome::Exhausted);
            assert!(report.violation.is_none());
            assert!(report.steps_executed() > 0);
            assert!(report.steps_executed() <= 200);
        }
    }

    #[test]
    fn different_seeds_can_explore_different_actions() {
        let sequences: Vec<_> = (42..52)
            .map(|seed| {
                let report = adversary_core::run_once::<Fixture>(seed, 200, &json!({})).unwrap();

                report
                    .trace
                    .steps
                    .into_iter()
                    .map(|step| step.action)
                    .collect::<Vec<_>>()
            })
            .collect();

        assert!(
            sequences.windows(2).any(|pair| pair[0] != pair[1]),
            "expected at least two distinct action sequences"
        );
    }

    #[test]
    fn engine_rejects_zero_step_budget() {
        assert!(adversary_core::run_once::<Fixture>(42, 0, &json!({})).is_err());
    }

    #[test]
    fn engine_respects_step_budget() {
        let report = adversary_core::run_once::<Fixture>(42, 1, &json!({})).unwrap();

        assert_eq!(report.outcome, adversary_core::Outcome::Pass);
        assert_eq!(report.steps_executed(), 1);
        assert!(report.violation.is_none());
    }

    #[test]
    fn seed_42_campaign_discovers_duplicate_apply() {
        let config = adversary_core::RunConfig::default();

        let campaign =
            adversary_core::explore::<Fixture>(&config, &json!({"buggy": true})).unwrap();

        assert!(campaign.runs_started() > 0);
        assert!(campaign.runs_started() <= config.runs as usize);

        let failure = campaign
            .failing_run
            .as_ref()
            .expect("seed-42 campaign must discover the fixture bug");

        assert_eq!(failure.outcome, adversary_core::Outcome::Violation);
        assert!(failure.error.is_none());

        let violation = failure.violation.as_ref().unwrap();
        assert_eq!(violation.id, "at_most_once_apply");
        assert_eq!(violation.class, "duplicate_apply");

        let last = campaign.runs.last().unwrap();
        assert_eq!(last.run_seed, failure.run_seed);
        assert_eq!(last.outcome, adversary_core::Outcome::Violation);

        assert!(
            campaign.runs[..campaign.runs.len() - 1]
                .iter()
                .all(|run| matches!(
                    run.outcome,
                    adversary_core::Outcome::Pass | adversary_core::Outcome::Exhausted
                ))
        );

        assert_eq!(
            campaign.steps_executed,
            campaign
                .runs
                .iter()
                .map(|run| run.steps_executed as u64)
                .sum::<u64>()
        );

        eprintln!(
            "bug found: seed={}, runs={}, total_steps={}, failing_steps={}",
            failure.run_seed,
            campaign.runs_started(),
            campaign.steps_executed,
            failure.steps_executed(),
        );
    }

    #[test]
    fn correct_fixture_completes_full_campaign() {
        let config = adversary_core::RunConfig::default();

        let campaign = adversary_core::explore::<Fixture>(&config, &json!({})).unwrap();

        assert_eq!(campaign.runs_started(), config.runs as usize);
        assert!(campaign.failing_run.is_none());

        for (index, run) in campaign.runs.iter().enumerate() {
            assert_eq!(run.run_seed, config.master_seed.wrapping_add(index as u64));
            assert_eq!(run.outcome, adversary_core::Outcome::Exhausted);
            assert!(run.trace_sha256.is_some());
            assert!(run.violation.is_none());
            assert!(run.error.is_none());
        }
    }

    // Synthetic identity values for unit tests only.
    // Real artifacts must use provenance captured from actual source files.
    fn test_provenance() -> adversary_core::Provenance {
        adversary_core::Provenance {
            engine_version: env!("CARGO_PKG_VERSION").into(),
            target_commit: "a".repeat(40),
            target_patch_sha256: "b".repeat(64),
            adapter_sha256: "c".repeat(64),
            lock_sha256: "d".repeat(64),
            toolchain: "test-toolchain".into(),
        }
    }

    fn discovered_failure() -> adversary_core::Failure {
        let campaign = adversary_core::explore::<Fixture>(
            &adversary_core::RunConfig::default(),
            &json!({"buggy": true}),
        )
        .unwrap();

        adversary_core::Failure::from_campaign(&campaign, test_provenance()).unwrap()
    }

    #[test]
    fn serialized_failure_replays_identically_twice() {
        let original = discovered_failure();
        let encoded = original.to_json().unwrap();
        let decoded = adversary_core::Failure::from_json(&encoded).unwrap();

        assert_eq!(original, decoded);

        for _ in 0..2 {
            let report = adversary_core::replay::<Fixture>(
                &decoded,
                &test_provenance(),
                adversary_core::ReplayMode::Strict,
            )
            .unwrap();

            assert_eq!(report.outcome, adversary_core::Outcome::Violation);
            assert_eq!(report.trace.sha256().unwrap(), decoded.trace_sha256);
            assert_eq!(report.violation.as_ref(), Some(&decoded.violation));
        }
    }

    #[test]
    fn failure_parser_rejects_unsupported_schema_and_unknown_fields() {
        let failure = discovered_failure();
        let mut value = serde_json::to_value(&failure).unwrap();

        value["schema"] = json!(999);
        assert!(adversary_core::Failure::from_json(&value.to_string()).is_err());

        value["schema"] = json!(1);
        value["unexpected"] = json!(true);
        assert!(adversary_core::Failure::from_json(&value.to_string()).is_err());
    }

    #[test]
    fn replay_rejects_illegal_recorded_action() {
        let mut failure = discovered_failure();

        failure.actions[0] = serde_json::to_value(Action::Deliver {
            message: MessageId {
                operation: 0,
                to: 0,
                attempt: 0,
            },
        })
        .unwrap();

        let report = adversary_core::replay::<Fixture>(
            &failure,
            &test_provenance(),
            adversary_core::ReplayMode::Strict,
        )
        .unwrap();

        assert_eq!(report.outcome, adversary_core::Outcome::InvalidReplay);
        assert!(report.trace.steps.is_empty());
    }

    #[test]
    fn strict_replay_rejects_changed_source_identity() {
        let failure = discovered_failure();
        let mut current = test_provenance();
        current.target_commit = "e".repeat(40);

        assert!(
            adversary_core::replay::<Fixture>(
                &failure,
                &current,
                adversary_core::ReplayMode::Strict,
            )
            .is_err()
        );
    }

    #[test]
    fn strict_replay_detects_changed_trace_hash() {
        let mut failure = discovered_failure();
        failure.trace_sha256 = "0".repeat(64);

        let report = adversary_core::replay::<Fixture>(
            &failure,
            &test_provenance(),
            adversary_core::ReplayMode::Strict,
        )
        .unwrap();

        assert_eq!(report.outcome, adversary_core::Outcome::Nondeterministic);
    }

    /// Synthetic fixed implementation; preserves recorded config and actions.
    struct FixedFixture(Fixture);

    impl Adapter for FixedFixture {
        type Action = Action;

        fn new(seed: u64, config: &Value) -> Result<Self, AdapterError> {
            let mut inner = Fixture::new(seed, config)?;
            inner.buggy = false;
            Ok(Self(inner))
        }

        fn enabled(&self) -> Vec<Action> {
            self.0.enabled()
        }

        fn step(&mut self, action: &Action) -> Result<(), AdapterError> {
            self.0.step(action)
        }

        fn observe(&self) -> Value {
            self.0.observe()
        }

        fn check(&self) -> Result<(), Violation> {
            self.0.check()
        }
    }

    struct InitialFailure;

    impl Adapter for InitialFailure {
        type Action = ();

        fn new(_seed: u64, _config: &Value) -> Result<Self, AdapterError> {
            Ok(Self)
        }

        fn enabled(&self) -> Vec<()> {
            panic!("initial violation must stop before querying actions");
        }

        fn step(&mut self, _action: &()) -> Result<(), AdapterError> {
            panic!("initial violation must stop before executing actions");
        }

        fn observe(&self) -> Value {
            json!({"valid": false})
        }

        fn check(&self) -> Result<(), Violation> {
            Err(Violation {
                id: "valid_initial_state".into(),
                class: "invalid_initial_state".into(),
                message: "initial state is deliberately invalid".into(),
                evidence: json!({"valid": false}),
            })
        }
    }

    #[test]
    fn changed_target_executes_full_recorded_prefix_without_violation() {
        let failure = discovered_failure();
        let mut current = test_provenance();
        current.target_commit = "e".repeat(40);

        for _ in 0..2 {
            let report = adversary_core::replay::<FixedFixture>(
                &failure,
                &current,
                adversary_core::ReplayMode::AllowTargetMismatch,
            )
            .unwrap();

            assert_eq!(report.outcome, adversary_core::Outcome::Pass);
            assert!(report.violation.is_none());
            assert_eq!(report.identity_changes.len(), 1);
            assert_eq!(report.trace.steps.len(), failure.actions.len());

            let replayed_actions: Vec<_> = report
                .trace
                .steps
                .iter()
                .map(|step| step.action.clone())
                .collect();

            assert_eq!(replayed_actions, failure.actions);
        }
    }

    #[test]
    fn mismatch_permission_does_not_hide_same_identity_clean_replay() {
        let failure = discovered_failure();

        // Deliberately claim the original identity while executing changed
        // behavior. Neither mode should accept this as a fixed-source pass.
        for mode in [
            adversary_core::ReplayMode::Strict,
            adversary_core::ReplayMode::AllowTargetMismatch,
        ] {
            let report =
                adversary_core::replay::<FixedFixture>(&failure, &test_provenance(), mode).unwrap();

            assert_eq!(report.outcome, adversary_core::Outcome::Nondeterministic);
            assert!(report.identity_changes.is_empty());
            assert!(report.violation.is_none());
        }
    }

    #[test]
    fn cross_version_mode_rejects_changed_adapter_identity() {
        let failure = discovered_failure();
        let mut current = test_provenance();
        current.target_commit = "e".repeat(40);
        current.adapter_sha256 = "f".repeat(64);

        let error = adversary_core::replay::<FixedFixture>(
            &failure,
            &current,
            adversary_core::ReplayMode::AllowTargetMismatch,
        )
        .unwrap_err();

        assert!(error.message.contains("adapter_sha256"));
    }

    #[test]
    fn replay_does_not_accept_a_different_failure_class() {
        let mut failure = discovered_failure();
        failure.violation.class = "unrelated_failure".into();

        let report = adversary_core::replay::<Fixture>(
            &failure,
            &test_provenance(),
            adversary_core::ReplayMode::Strict,
        )
        .unwrap();

        assert_eq!(report.outcome, adversary_core::Outcome::Nondeterministic);
        assert_eq!(report.violation.unwrap().class, "duplicate_apply");
    }

    #[test]
    fn initial_state_failure_round_trips_and_replays_twice() {
        let campaign = adversary_core::explore::<InitialFailure>(
            &adversary_core::RunConfig::default(),
            &json!({}),
        )
        .unwrap();

        let failure = adversary_core::Failure::from_campaign(&campaign, test_provenance()).unwrap();

        assert!(failure.actions.is_empty());

        let encoded = failure.to_json().unwrap();
        let decoded = adversary_core::Failure::from_json(&encoded).unwrap();

        assert_eq!(decoded, failure);

        for _ in 0..2 {
            let report = adversary_core::replay::<InitialFailure>(
                &decoded,
                &test_provenance(),
                adversary_core::ReplayMode::Strict,
            )
            .unwrap();

            assert_eq!(report.outcome, adversary_core::Outcome::Violation);
            assert!(report.trace.steps.is_empty());
            assert_eq!(report.trace.sha256().unwrap(), decoded.trace_sha256);
        }
    }

    #[test]
    fn replay_rejects_actions_appended_after_initial_failure() {
        let campaign = adversary_core::explore::<InitialFailure>(
            &adversary_core::RunConfig::default(),
            &json!({}),
        )
        .unwrap();

        let mut failure =
            adversary_core::Failure::from_campaign(&campaign, test_provenance()).unwrap();

        // Unit actions serialize to null. This action must never execute:
        // the initial invariant has already failed.
        failure.actions.push(Value::Null);

        let report = adversary_core::replay::<InitialFailure>(
            &failure,
            &test_provenance(),
            adversary_core::ReplayMode::Strict,
        )
        .unwrap();

        assert_eq!(report.outcome, adversary_core::Outcome::Nondeterministic);
        assert!(report.trace.steps.is_empty());
    }

    fn noisy_failure() -> adversary_core::Failure {
        let actions = [
            Action::Propose,
            Action::Propose,
            Action::Drop {
                message: MessageId {
                    operation: 1,
                    to: 0,
                    attempt: 0,
                },
            },
            Action::Drop {
                message: MessageId {
                    operation: 1,
                    to: 1,
                    attempt: 0,
                },
            },
            Action::Deliver {
                message: MessageId {
                    operation: 0,
                    to: 0,
                    attempt: 0,
                },
            },
            Action::Retry {
                operation: 0,
                to: 0,
            },
            Action::Deliver {
                message: MessageId {
                    operation: 0,
                    to: 0,
                    attempt: 1,
                },
            },
        ];

        let config = json!({"buggy": true});
        let mut adapter = Fixture::new(42, &config).unwrap();
        let mut trace = adversary_core::Trace::new(adapter.observe());

        for (index, action) in actions.iter().enumerate() {
            adapter.check().unwrap();
            adapter.step(action).unwrap();
            trace.push(action, adapter.observe()).unwrap();

            if index + 1 < actions.len() {
                adapter.check().unwrap();
            }
        }

        let failure = adversary_core::Failure {
            schema: 1,
            provenance: test_provenance(),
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
        };

        failure.validate().unwrap();
        failure
    }

    #[test]
    fn shrink_removes_noise_and_preserves_original() {
        let original = noisy_failure();
        let original_json = original.to_json().unwrap();

        let report = adversary_core::shrink::<Fixture>(&original, &test_provenance(), 500).unwrap();

        assert_eq!(original.to_json().unwrap(), original_json);
        assert_eq!(report.original_actions, 7);
        assert_eq!(report.minimized.actions.len(), 4);
        assert_eq!(
            report.status,
            adversary_core::ShrinkStatus::Deletion1Minimal
        );
        assert!(report.attempts <= 500);
        assert_eq!(report.minimized.violation.id, original.violation.id);
        assert_eq!(report.minimized.violation.class, original.violation.class);
        assert_eq!(
            report.minimized_trace.sha256().unwrap(),
            report.minimized.trace_sha256
        );

        for failure in [&original, &report.minimized] {
            for _ in 0..2 {
                let replay = adversary_core::replay::<Fixture>(
                    failure,
                    &test_provenance(),
                    adversary_core::ReplayMode::Strict,
                )
                .unwrap();

                assert_eq!(replay.outcome, adversary_core::Outcome::Violation);
            }
        }
    }

    #[test]
    fn shrink_reports_exhausted_attempt_budget() {
        let original = noisy_failure();

        let report = adversary_core::shrink::<Fixture>(&original, &test_provenance(), 1).unwrap();

        assert_eq!(report.attempts, 1);
        assert_eq!(report.status, adversary_core::ShrinkStatus::BudgetLimited);

        // The first chunk removes prerequisites, making delivery illegal.
        // That candidate must be rejected without altering the failure.
        assert_eq!(report.minimized, original);
    }

    #[test]
    fn shrink_handles_initial_state_failure_without_deletions() {
        let campaign = adversary_core::explore::<InitialFailure>(
            &adversary_core::RunConfig::default(),
            &json!({}),
        )
        .unwrap();

        let original =
            adversary_core::Failure::from_campaign(&campaign, test_provenance()).unwrap();

        let report =
            adversary_core::shrink::<InitialFailure>(&original, &test_provenance(), 500).unwrap();

        assert_eq!(report.attempts, 0);
        assert!(report.minimized.actions.is_empty());
        assert_eq!(report.minimized, original);
        assert_eq!(
            report.status,
            adversary_core::ShrinkStatus::Deletion1Minimal
        );
    }

    #[test]
    fn bundle_writer_preserves_existing_artifacts() {
        use std::{
            fs,
            time::{SystemTime, UNIX_EPOCH},
        };

        let original = noisy_failure();

        let replay = adversary_core::replay::<Fixture>(
            &original,
            &test_provenance(),
            adversary_core::ReplayMode::Strict,
        )
        .unwrap();

        assert_eq!(replay.outcome, adversary_core::Outcome::Violation);

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();

        // Wall time only names the temporary directory. It does not enter
        // the simulation, observation, or trace hash.
        let directory = std::env::temp_dir().join(format!(
            "adversary-bundle-test-{}-{nonce}",
            std::process::id()
        ));

        let summary = json!({
            "schema": 1,
            "kind": "test",
            "steps_executed": original.actions.len(),
        });

        adversary_core::write_failure_bundle(&directory, &original, &replay.trace, &summary)
            .unwrap();

        let failure_path = directory.join("failure.json");
        let before = fs::read(&failure_path).unwrap();

        let decoded =
            adversary_core::Failure::from_json(&fs::read_to_string(&failure_path).unwrap())
                .unwrap();

        assert_eq!(decoded, original);

        let trace_text = fs::read_to_string(directory.join("trace.jsonl")).unwrap();

        let records: Vec<Value> = trace_text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();

        assert_eq!(records.len(), original.actions.len() + 1);
        assert_eq!(records[0]["kind"], json!("initial"));
        assert_eq!(records[0]["observation"], replay.trace.initial);

        for (record, step) in records.iter().skip(1).zip(&replay.trace.steps) {
            assert_eq!(record["kind"], json!("step"));
            assert_eq!(record["action"], step.action);
            assert_eq!(record["observation"], step.observation);
        }

        let saved_summary: Value =
            serde_json::from_str(&fs::read_to_string(directory.join("summary.json")).unwrap())
                .unwrap();

        assert_eq!(saved_summary, summary);

        assert!(
            adversary_core::write_failure_bundle(&directory, &original, &replay.trace, &summary,)
                .is_err()
        );

        assert_eq!(fs::read(&failure_path).unwrap(), before);

        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn verification_replays_clean_and_violating_runs() {
        let config = adversary_core::RunConfig {
            runs: 10,
            ..adversary_core::RunConfig::default()
        };

        for buggy in [false, true] {
            let report =
                adversary_core::verify::<Fixture>(&config, &json!({"buggy": buggy})).unwrap();

            assert_eq!(report.seeds.len(), 10);

            for (index, verified) in report.seeds.iter().enumerate() {
                assert_eq!(verified.run_seed, 42 + index as u64);
                assert_eq!(verified.trace_sha256.len(), 64);

                if !buggy {
                    assert_eq!(verified.outcome, adversary_core::Outcome::Exhausted);
                }
            }

            if buggy {
                assert!(
                    report
                        .seeds
                        .iter()
                        .any(|seed| { seed.outcome == adversary_core::Outcome::Violation })
                );
            }
        }
    }

    #[test]
    fn verification_replays_budget_completed_runs() {
        let config = adversary_core::RunConfig {
            runs: 2,
            max_steps: 1,
            ..adversary_core::RunConfig::default()
        };

        let report = adversary_core::verify::<Fixture>(&config, &json!({})).unwrap();

        assert_eq!(report.seeds.len(), 2);

        for seed in report.seeds {
            assert_eq!(seed.outcome, adversary_core::Outcome::Pass);
            assert_eq!(seed.steps_executed, 1);
        }
    }
}
