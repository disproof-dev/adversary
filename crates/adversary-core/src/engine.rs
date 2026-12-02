//! Bounded, deterministic simulation execution.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    Adapter, AdapterError, Outcome, RunConfig, Trace, Violation, canonical_actions,
    rng::{ActionRng, run_seed},
};

pub const MAX_STEPS_PER_RUN: u32 = 100_000;
pub const MAX_ENABLED_ACTIONS: usize = 10_000;
pub const MAX_CAMPAIGN_RUNS: u32 = 10_000;
pub const MAX_CAMPAIGN_STEPS: u64 = 10_000_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunReport {
    pub run_seed: u64,
    pub outcome: Outcome,
    pub trace: Trace,
    pub violation: Option<Violation>,
    pub error: Option<AdapterError>,
}

impl RunReport {
    /// Counts successfully executed and recorded actions.
    pub fn steps_executed(&self) -> usize {
        self.trace.steps.len()
    }
}

/// A compact record retained after each simulation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunSummary {
    pub run_seed: u64,
    pub outcome: Outcome,
    pub steps_executed: usize,
    pub trace_sha256: Option<String>,
    pub violation: Option<Violation>,
    pub error: Option<AdapterError>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CampaignReport {
    pub config: RunConfig,
    pub target_config: Value,
    pub runs: Vec<RunSummary>,
    pub steps_executed: u64,

    /// Retain the full trace of the first violation or execution error.
    ///
    /// Initialization errors have no trace and appear only in `runs`.
    pub failing_run: Option<RunReport>,
}

impl CampaignReport {
    pub fn runs_started(&self) -> usize {
        self.runs.len()
    }
}

fn validate_steps(max_steps: u32) -> Result<(), AdapterError> {
    if max_steps == 0 || max_steps > MAX_STEPS_PER_RUN {
        return Err(AdapterError::new(format!(
            "max_steps must be between 1 and {MAX_STEPS_PER_RUN}"
        )));
    }

    Ok(())
}

/// Runs a freshly initialized adapter.
///
/// Invalid budgets and initialization failures return `Err`.
/// Once initialized, execution errors return an InfraError report,
/// retaining the successfully recorded prefix.
pub fn run_once<A: Adapter>(
    run_seed: u64,
    max_steps: u32,
    target_config: &Value,
) -> Result<RunReport, AdapterError> {
    validate_steps(max_steps)?;

    let mut adapter = A::new(run_seed, target_config)?;
    let mut rng = ActionRng::new(run_seed);

    let mut report = RunReport {
        run_seed,
        outcome: Outcome::Pass,
        trace: Trace::new(adapter.observe()),
        violation: None,
        error: None,
    };

    match execute(&mut adapter, &mut rng, max_steps, &mut report) {
        Ok(outcome) => report.outcome = outcome,
        Err(error) => {
            report.outcome = Outcome::InfraError;
            report.error = Some(error);
        }
    }

    Ok(report)
}

fn execute<A: Adapter>(
    adapter: &mut A,
    rng: &mut ActionRng,
    max_steps: u32,
    report: &mut RunReport,
) -> Result<Outcome, AdapterError> {
    if let Err(violation) = adapter.check() {
        report.violation = Some(violation);
        return Ok(Outcome::Violation);
    }

    for _ in 0..max_steps {
        let enabled = adapter.enabled();

        if enabled.len() > MAX_ENABLED_ACTIONS {
            return Err(AdapterError::new(format!(
                "enabled action count exceeds {MAX_ENABLED_ACTIONS}"
            )));
        }

        let legal = canonical_actions(enabled)?;

        if legal.is_empty() {
            return Ok(Outcome::Exhausted);
        }

        let action = &legal[rng.index(legal.len())?];

        adapter.step(action)?;
        report.trace.push(action, adapter.observe())?;

        if let Err(violation) = adapter.check() {
            report.violation = Some(violation);
            return Ok(Outcome::Violation);
        }
    }

    Ok(Outcome::Pass)
}

pub(crate) fn validate_campaign_budget(config: &RunConfig) -> Result<(), AdapterError> {
    config.validate()?;
    validate_steps(config.max_steps)?;

    if config.runs > MAX_CAMPAIGN_RUNS {
        return Err(AdapterError::new(format!(
            "runs must not exceed {MAX_CAMPAIGN_RUNS}"
        )));
    }

    let requested_steps = u64::from(config.runs) * u64::from(config.max_steps);

    if requested_steps > MAX_CAMPAIGN_STEPS {
        return Err(AdapterError::new(format!(
            "campaign step budget must not exceed {MAX_CAMPAIGN_STEPS}"
        )));
    }

    Ok(())
}

/// Explores successive seeds, stopping at the first violation or error.
///
/// Clean runs retain summaries and hashes, rather than full traces.
pub fn explore<A: Adapter>(
    config: &RunConfig,
    target_config: &Value,
) -> Result<CampaignReport, AdapterError> {
    validate_campaign_budget(config)?;

    let mut campaign = CampaignReport {
        config: config.clone(),
        target_config: target_config.clone(),
        runs: Vec::new(),
        steps_executed: 0,
        failing_run: None,
    };

    for index in 0..config.runs {
        let seed = run_seed(config.master_seed, index);

        let mut report = match run_once::<A>(seed, config.max_steps, target_config) {
            Ok(report) => report,
            Err(error) => {
                campaign.runs.push(RunSummary {
                    run_seed: seed,
                    outcome: Outcome::InfraError,
                    steps_executed: 0,
                    trace_sha256: None,
                    violation: None,
                    error: Some(error),
                });

                break;
            }
        };

        let trace_sha256 = match report.trace.sha256() {
            Ok(hash) => Some(hash),
            Err(error) => {
                report.outcome = Outcome::InfraError;
                report.error = Some(error);
                None
            }
        };

        campaign.steps_executed += report.steps_executed() as u64;

        campaign.runs.push(RunSummary {
            run_seed: seed,
            outcome: report.outcome,
            steps_executed: report.steps_executed(),
            trace_sha256,
            violation: report.violation.clone(),
            error: report.error.clone(),
        });

        if matches!(report.outcome, Outcome::Violation | Outcome::InfraError) {
            campaign.failing_run = Some(report);
            break;
        }
    }

    Ok(campaign)
}
