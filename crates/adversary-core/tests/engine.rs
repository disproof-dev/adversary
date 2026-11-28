use adversary_core::{
    Adapter, AdapterError, Outcome, RunConfig, Violation,
    engine::{MAX_CAMPAIGN_RUNS, MAX_ENABLED_ACTIONS, MAX_STEPS_PER_RUN},
    explore, run_once,
};
use serde_json::{Value, json};

struct Probe {
    mode: String,
    seed: u64,
    steps: u32,
}

impl Adapter for Probe {
    type Action = u32;

    fn new(seed: u64, config: &Value) -> Result<Self, AdapterError> {
        let mode = config["mode"].as_str().unwrap_or("normal");

        if mode == "init_error" {
            return Err(AdapterError::new("deliberate initialization error"));
        }

        Ok(Self {
            mode: mode.into(),
            seed,
            steps: 0,
        })
    }

    fn enabled(&self) -> Vec<u32> {
        match self.mode.as_str() {
            "empty" => vec![],
            "duplicate" => vec![0, 0],
            "too_many" => (0..=MAX_ENABLED_ACTIONS as u32).collect(),
            _ => vec![0],
        }
    }

    fn step(&mut self, action: &u32) -> Result<(), AdapterError> {
        if *action != 0 {
            return Err(AdapterError::new("unexpected action"));
        }

        if self.mode == "step_error" && self.steps == 1 {
            return Err(AdapterError::new("deliberate step error"));
        }

        self.steps += 1;
        Ok(())
    }

    fn observe(&self) -> Value {
        json!({
            "seed": self.seed,
            "steps": self.steps,
        })
    }

    fn check(&self) -> Result<(), Violation> {
        let fails = match self.mode.as_str() {
            "initial_violation" => true,
            "post_step_violation" => self.steps >= 2,
            _ => false,
        };

        if fails {
            return Err(Violation {
                id: "probe_property".into(),
                class: "probe_failure".into(),
                message: "deliberate checker failure".into(),
                evidence: json!({"steps": self.steps}),
            });
        }

        Ok(())
    }
}

#[test]
fn initial_violation_stops_before_any_action() {
    let report = run_once::<Probe>(42, 10, &json!({"mode": "initial_violation"})).unwrap();

    assert_eq!(report.outcome, Outcome::Violation);
    assert_eq!(report.steps_executed(), 0);
    assert_eq!(report.trace.initial["steps"], json!(0));
    assert_eq!(report.violation.unwrap().evidence, json!({"steps": 0}));
}

#[test]
fn post_step_violation_stops_at_first_failing_step() {
    let report = run_once::<Probe>(42, 10, &json!({"mode": "post_step_violation"})).unwrap();

    assert_eq!(report.outcome, Outcome::Violation);
    assert_eq!(report.steps_executed(), 2);
    assert_eq!(
        report.trace.steps.last().unwrap().observation["steps"],
        json!(2)
    );
    assert_eq!(report.violation.unwrap().evidence, json!({"steps": 2}));
}

#[test]
fn empty_action_set_is_normal_exhaustion() {
    let report = run_once::<Probe>(42, 10, &json!({"mode": "empty"})).unwrap();

    assert_eq!(report.outcome, Outcome::Exhausted);
    assert_eq!(report.steps_executed(), 0);
    assert!(report.violation.is_none());
    assert!(report.error.is_none());
}

#[test]
fn duplicate_actions_are_an_infrastructure_error() {
    let report = run_once::<Probe>(42, 10, &json!({"mode": "duplicate"})).unwrap();

    assert_eq!(report.outcome, Outcome::InfraError);
    assert_eq!(report.steps_executed(), 0);
    assert!(report.violation.is_none());
    assert!(report.error.unwrap().message.contains("duplicate"));
}

#[test]
fn step_error_preserves_prefix_and_stops_campaign() {
    let config = RunConfig {
        runs: 3,
        max_steps: 10,
        ..RunConfig::default()
    };

    let campaign = explore::<Probe>(&config, &json!({"mode": "step_error"})).unwrap();

    assert_eq!(campaign.runs_started(), 1);
    assert_eq!(campaign.steps_executed, 1);

    let failure = campaign.failing_run.unwrap();

    assert_eq!(failure.outcome, Outcome::InfraError);
    assert_eq!(failure.steps_executed(), 1);
    assert!(failure.violation.is_none());
    assert_eq!(failure.error.unwrap().message, "deliberate step error");
    assert_eq!(failure.trace.steps[0].observation["steps"], json!(1));
}

#[test]
fn initialization_error_has_no_trace_and_stops_campaign() {
    let campaign = explore::<Probe>(&RunConfig::default(), &json!({"mode": "init_error"})).unwrap();

    assert_eq!(campaign.runs_started(), 1);
    assert_eq!(campaign.steps_executed, 0);
    assert!(campaign.failing_run.is_none());

    let summary = &campaign.runs[0];

    assert_eq!(summary.outcome, Outcome::InfraError);
    assert!(summary.trace_sha256.is_none());
    assert!(summary.violation.is_none());
    assert_eq!(
        summary.error.as_ref().unwrap().message,
        "deliberate initialization error"
    );
}

#[test]
fn excessive_action_count_is_an_infrastructure_error() {
    let report = run_once::<Probe>(42, 10, &json!({"mode": "too_many"})).unwrap();

    assert_eq!(report.outcome, Outcome::InfraError);
    assert_eq!(report.steps_executed(), 0);
    assert!(report.error.unwrap().message.contains("action count"));
}

#[test]
fn invalid_campaign_budgets_are_rejected() {
    let invalid = [
        RunConfig {
            runs: 0,
            ..RunConfig::default()
        },
        RunConfig {
            max_steps: 0,
            ..RunConfig::default()
        },
        RunConfig {
            runs: MAX_CAMPAIGN_RUNS + 1,
            ..RunConfig::default()
        },
        RunConfig {
            max_steps: MAX_STEPS_PER_RUN + 1,
            ..RunConfig::default()
        },
        // Individual limits are valid, but their product exceeds
        // the total campaign budget.
        RunConfig {
            runs: MAX_CAMPAIGN_RUNS,
            max_steps: MAX_STEPS_PER_RUN,
            ..RunConfig::default()
        },
    ];

    for config in invalid {
        assert!(
            explore::<Probe>(&config, &json!({})).is_err(),
            "expected budget rejection: {config:?}"
        );
    }
}

#[test]
fn campaign_wraps_seeds_and_initializes_fresh_state() {
    let config = RunConfig {
        master_seed: u64::MAX,
        runs: 3,
        max_steps: 2,
    };

    let campaign = explore::<Probe>(&config, &json!({})).unwrap();

    assert_eq!(campaign.runs_started(), 3);
    assert_eq!(campaign.steps_executed, 6);
    assert!(campaign.failing_run.is_none());

    for (summary, expected_seed) in campaign.runs.iter().zip([u64::MAX, 0, 1]) {
        assert_eq!(summary.run_seed, expected_seed);
        assert_eq!(summary.outcome, Outcome::Pass);
        assert_eq!(summary.steps_executed, 2);

        let standalone = run_once::<Probe>(expected_seed, 2, &json!({})).unwrap();

        assert_eq!(standalone.trace.initial["steps"], json!(0));
        assert_eq!(standalone.trace.initial["seed"], json!(expected_seed));
        assert_eq!(
            summary.trace_sha256.as_deref(),
            Some(standalone.trace.sha256().unwrap().as_str())
        );
    }
}
