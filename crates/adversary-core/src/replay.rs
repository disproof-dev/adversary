//! Replay exact recorded actions without random selection.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    Adapter, AdapterError, Failure, Outcome, Provenance, Trace, Violation, canonical_actions,
    canonical_json,
    engine::{MAX_ENABLED_ACTIONS, MAX_STEPS_PER_RUN},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplayMode {
    Strict,
    AllowTargetMismatch,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayReport {
    pub outcome: Outcome,
    pub reason: String,
    pub identity_changes: Vec<String>,
    pub trace: Trace,
    pub violation: Option<Violation>,
}

/// Invalid artifacts, incompatible provenance, and adapter execution errors
/// return Err. Replay conclusions are returned in ReplayReport.
///
/// `current` must describe the actual executing code, not be copied from
/// the artifact merely to satisfy this comparison.
pub fn replay<A: Adapter>(
    failure: &Failure,
    current: &Provenance,
    mode: ReplayMode,
) -> Result<ReplayReport, AdapterError> {
    failure.validate()?;
    current.validate()?;

    if failure.actions.len() > MAX_STEPS_PER_RUN as usize {
        return Err(AdapterError::new("replay action limit exceeded"));
    }

    let identity_changes = compare_provenance(&failure.provenance, current, mode)?;

    // Permission alone does not turn an unexpected same-source pass
    // into a successful cross-version result.
    let changed_target = !identity_changes.is_empty();

    let mut adapter = A::new(failure.run_seed, &failure.config)?;

    let (trace, stop) = execute_recorded(&mut adapter, &failure.actions, "replay")?;
    let mut report = ReplayReport {
        outcome: Outcome::InvalidReplay,
        reason: String::new(),
        identity_changes,
        trace,
        violation: None,
    };

    match stop {
        RecordedStop::Complete => {}
        RecordedStop::Violation(violation) => report.violation = Some(violation),
        RecordedStop::Rejected(action) => {
            let index = report.trace.steps.len();
            report.reason = match action {
                ActionRejection::Decode(error) => {
                    format!("action {index} cannot be decoded: {error}")
                }
                ActionRejection::Changed => format!("action {index} changes when decoded"),
                ActionRejection::Disabled => format!("action {index} is not enabled"),
            };
            return Ok(report);
        }
    }

    finish(report, failure, changed_target)
}

pub(crate) enum ActionRejection {
    Decode(serde_json::Error),
    Changed,
    Disabled,
}

pub(crate) enum RecordedStop {
    Complete,
    Violation(Violation),
    Rejected(ActionRejection),
}

/// Executes the recorded prefix up to its first violation or rejected action.
pub(crate) fn execute_recorded<'a, A: Adapter>(
    adapter: &mut A,
    actions: impl IntoIterator<Item = &'a Value>,
    operation: &str,
) -> Result<(Trace, RecordedStop), AdapterError> {
    let mut trace = Trace::new(adapter.observe());
    if let Err(violation) = adapter.check() {
        return Ok((trace, RecordedStop::Violation(violation)));
    }

    for recorded in actions {
        let action: A::Action = match serde_json::from_value(recorded.clone()) {
            Ok(action) => action,
            Err(error) => {
                return Ok((
                    trace,
                    RecordedStop::Rejected(ActionRejection::Decode(error)),
                ));
            }
        };

        // Round-tripping rejects ignored fields and other changes during decoding.
        if canonical_json(&action)? != canonical_json(recorded)? {
            return Ok((trace, RecordedStop::Rejected(ActionRejection::Changed)));
        }
        if !recorded_legal_actions(adapter, operation)?.contains(&action) {
            return Ok((trace, RecordedStop::Rejected(ActionRejection::Disabled)));
        }

        adapter.step(&action)?;
        trace.push(&action, adapter.observe())?;
        if let Err(violation) = adapter.check() {
            return Ok((trace, RecordedStop::Violation(violation)));
        }
    }

    Ok((trace, RecordedStop::Complete))
}

pub(crate) fn recorded_legal_actions<A: Adapter>(
    adapter: &A,
    operation: &str,
) -> Result<Vec<A::Action>, AdapterError> {
    let enabled = adapter.enabled();
    if enabled.len() > MAX_ENABLED_ACTIONS {
        return Err(AdapterError::new(format!(
            "{operation} enabled action limit exceeded"
        )));
    }
    canonical_actions(enabled)
}

fn finish(
    mut report: ReplayReport,
    failure: &Failure,
    changed_target: bool,
) -> Result<ReplayReport, AdapterError> {
    if let Some(actual) = &report.violation {
        let same_failure = actual.id == failure.violation.id
            && actual.class == failure.violation.class
            && actual.evidence == failure.violation.evidence;

        let complete_prefix = report.trace.steps.len() == failure.actions.len();

        let matching_trace = changed_target || report.trace.sha256()? == failure.trace_sha256;

        if same_failure && complete_prefix && matching_trace {
            report.outcome = Outcome::Violation;
            report.reason = "recorded violation reproduced".into();
        } else {
            report.outcome = Outcome::Nondeterministic;
            report.reason = "violation, failure position, or trace differs".into();
        }
    } else if changed_target {
        report.outcome = Outcome::Pass;
        report.reason = "changed target executed the full prefix without a violation".into();
    } else {
        report.outcome = Outcome::Nondeterministic;
        report.reason = "recorded violation did not reproduce on the same target".into();
    }

    Ok(report)
}

fn compare_provenance(
    recorded: &Provenance,
    current: &Provenance,
    mode: ReplayMode,
) -> Result<Vec<String>, AdapterError> {
    let mut changes = Vec::new();

    for (name, old, new, target_field) in [
        (
            "engine_version",
            &recorded.engine_version,
            &current.engine_version,
            false,
        ),
        (
            "target_commit",
            &recorded.target_commit,
            &current.target_commit,
            true,
        ),
        (
            "target_patch_sha256",
            &recorded.target_patch_sha256,
            &current.target_patch_sha256,
            true,
        ),
        (
            "adapter_sha256",
            &recorded.adapter_sha256,
            &current.adapter_sha256,
            false,
        ),
        (
            "lock_sha256",
            &recorded.lock_sha256,
            &current.lock_sha256,
            false,
        ),
        ("toolchain", &recorded.toolchain, &current.toolchain, false),
    ] {
        if old == new {
            continue;
        }

        if mode == ReplayMode::Strict || !target_field {
            return Err(AdapterError::new(format!(
                "incompatible {name}: recorded={old}, current={new}"
            )));
        }

        changes.push(format!("{name}: {old} -> {new}"));
    }

    Ok(changes)
}
