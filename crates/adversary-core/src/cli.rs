//! Command-line contract for target-specific runners.
//!
//! Parsing is separate from execution so invalid arguments can be rejected
//! before loading configuration or initializing target code.

use std::path::PathBuf;

use crate::host;

use clap::{Args, Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
    name = "adv-runner",
    version,
    about = "Deterministic simulation testing for an adapted target"
)]
pub struct RunnerArgs {
    /// Runner configuration file.
    #[arg(long, global = true, default_value = ".adv/adv.json")]
    pub config: PathBuf,

    #[command(subcommand)]
    pub command: RunnerEntry,
}

#[derive(Debug, Subcommand)]
pub enum RunnerEntry {
    /// Print static runner capabilities as JSON.
    Describe,

    #[command(flatten)]
    Run(RunnerCommand),
}

#[derive(Debug, Subcommand)]
pub enum RunnerCommand {
    /// Check repeated execution and replay determinism.
    Verify(VerifyArgs),

    /// Explore legal action sequences and stop at the first failure.
    Test(TestArgs),

    /// Replay the exact actions in a saved failure.
    Replay(ReplayArgs),

    /// Reduce a replay-confirmed failure by deleting actions.
    Shrink(ShrinkArgs),
}

impl RunnerCommand {
    /// Validate options supplied by a host client before starting the runner.
    pub fn validate_options(&self) -> Result<(), crate::AdapterError> {
        match self {
            Self::Verify(options) => crate::verify::validate_verification_budget(&options.budget())
                .map_err(|error| crate::AdapterError::new(error.to_string())),
            Self::Test(options) => crate::engine::validate_campaign_budget(&options.budget()),
            Self::Replay(options) => validate_failure_path(&options.failure),
            Self::Shrink(options) => {
                validate_failure_path(&options.failure)?;
                crate::shrink::validate_attempt_budget(options.attempts)
            }
        }
    }
}

#[derive(Debug, Args)]
pub struct VerifyArgs {
    /// Number of successive seeds to verify.
    #[arg(
        long,
        default_value_t = 10,
        value_parser = clap::value_parser!(u32).range(1..=10_000)
    )]
    pub seeds: u32,

    /// Maximum actions per simulation.
    #[arg(
        long,
        default_value_t = 200,
        value_parser = clap::value_parser!(u32).range(1..=100_000)
    )]
    pub steps: u32,

    /// First simulation seed.
    #[arg(long, default_value_t = 42)]
    pub seed: u64,
}

impl VerifyArgs {
    fn budget(&self) -> crate::RunConfig {
        crate::RunConfig {
            master_seed: self.seed,
            runs: self.seeds,
            max_steps: self.steps,
        }
    }
}

#[derive(Debug, Args)]
pub struct TestArgs {
    /// Maximum number of simulations.
    #[arg(
        long,
        default_value_t = 1_000,
        value_parser = clap::value_parser!(u32).range(1..=10_000)
    )]
    pub runs: u32,

    /// Maximum actions per simulation.
    #[arg(
        long,
        default_value_t = 200,
        value_parser = clap::value_parser!(u32).range(1..=100_000)
    )]
    pub steps: u32,

    /// First simulation seed.
    #[arg(long, default_value_t = 42)]
    pub seed: u64,

    /// New output directory; an existing destination is never overwritten.
    #[arg(long, value_name = "DIRECTORY")]
    pub output: Option<PathBuf>,
}

impl TestArgs {
    fn budget(&self) -> crate::RunConfig {
        crate::RunConfig {
            master_seed: self.seed,
            runs: self.runs,
            max_steps: self.steps,
        }
    }
}

#[derive(Debug, Args)]
pub struct ReplayArgs {
    /// Path to a completed bundle's failure.json.
    #[arg(value_name = "FAILURE_JSON")]
    pub failure: PathBuf,

    /// Explicitly permit target commit and patch identity changes.
    #[arg(long)]
    pub allow_target_mismatch: bool,
}

#[derive(Debug, Args)]
pub struct ShrinkArgs {
    /// Path to a completed bundle's failure.json.
    #[arg(value_name = "FAILURE_JSON")]
    pub failure: PathBuf,

    /// Maximum candidate executions, excluding confirmation replays.
    #[arg(
        long,
        default_value_t = 500,
        value_parser = clap::value_parser!(u32).range(1..=100_000)
    )]
    pub attempts: u32,

    /// New output directory for the minimized bundle.
    #[arg(long, value_name = "DIRECTORY")]
    pub output: Option<PathBuf>,
}

/// Entry point for a target-specific runner binary.
pub fn run<A: crate::Adapter>() -> std::process::ExitCode {
    use std::process::ExitCode;

    let args = match RunnerArgs::try_parse_from(host::arguments()) {
        Ok(args) => args,
        Err(error) => return ExitCode::from(host::print_usage(&error)),
    };

    match execute::<A>(args) {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            host::print_stderr(format_args!("adv: {error}\n"));
            ExitCode::from(2)
        }
    }
}

fn execute<A: crate::Adapter>(args: RunnerArgs) -> Result<u8, crate::AdapterError> {
    let config = crate::load_config(&args.config)?;
    let command = match args.command {
        RunnerEntry::Run(command) => command,
        RunnerEntry::Describe => {
            if host::expected_source()?.is_some() {
                current_provenance(&config)?;
            }
            host::write_json(&crate::description::RunnerDescription::current())?;
            return Ok(0);
        }
    };
    match command {
        RunnerCommand::Verify(options) => {
            let before = current_provenance(&config)?;

            let run_config = options.budget();

            let verification = crate::verify::<A>(&run_config, &config.target_config)
                .map_err(|error| crate::AdapterError::new(error.to_string()))?;

            let after = current_provenance(&config)?;

            if before != after {
                return Err(crate::AdapterError::new(
                    "execution inputs changed during verification",
                ));
            }

            host::write_json(&serde_json::json!({
                "schema": 1,
                "command": "verify",
                "status": "verified",
                "scope": "single_process",
                "provenance": before,
                "config": run_config,
                "target_config": config.target_config,
                "verification": verification,
            }))?;

            Ok(0)
        }

        RunnerCommand::Test(options) => execute_test::<A>(&config, options),
        RunnerCommand::Replay(options) => execute_replay::<A>(&config, options),
        RunnerCommand::Shrink(options) => execute_shrink::<A>(&config, options),
    }
}

fn execute_test<A: crate::Adapter>(
    config: &crate::ResolvedConfig,
    options: TestArgs,
) -> Result<u8, crate::AdapterError> {
    let before = current_provenance(config)?;
    let run_config = options.budget();

    let started = host::Stopwatch::start();
    let campaign = crate::explore::<A>(&run_config, &config.target_config)?;

    if let Err(error) = ensure_provenance_unchanged(config, &before) {
        return save_test_diagnostic(
            config,
            options.output,
            &campaign,
            &before,
            &[],
            &error.to_string(),
        );
    }

    let outcome = campaign
        .runs
        .last()
        .map(|run| run.outcome)
        .ok_or_else(|| crate::AdapterError::new("campaign produced no run summaries"))?;

    let failure = if outcome == crate::Outcome::Violation {
        Some(crate::Failure::from_campaign(&campaign, before.clone())?)
    } else {
        None
    };

    if let Some(failure) = &failure {
        let mut confirmations = Vec::new();
        if let Err(reason) = confirm_test::<A>(config, failure, &before, &mut confirmations) {
            return save_test_diagnostic(
                config,
                options.output,
                &campaign,
                &before,
                &confirmations,
                &reason,
            );
        }
    }

    publish_test(
        config,
        options.output,
        &campaign,
        &before,
        outcome,
        failure.as_ref(),
        started,
    )
}

fn confirm_test<A: crate::Adapter>(
    config: &crate::ResolvedConfig,
    failure: &crate::Failure,
    before: &crate::Provenance,
    confirmations: &mut Vec<crate::ReplayReport>,
) -> Result<(), String> {
    for _ in 0..2 {
        let confirmation = crate::replay::<A>(failure, before, crate::ReplayMode::Strict)
            .map_err(|error| format!("replay confirmation error: {error}"))?;
        let confirmed = confirmation.outcome == crate::Outcome::Violation;
        let reason = confirmation.reason.clone();
        confirmations.push(confirmation);
        if !confirmed {
            return Err(format!(
                "discovered violation failed replay confirmation: {reason}"
            ));
        }
    }
    ensure_provenance_unchanged(config, before).map_err(|error| error.to_string())
}

fn publish_test(
    config: &crate::ResolvedConfig,
    requested: Option<PathBuf>,
    campaign: &crate::CampaignReport,
    before: &crate::Provenance,
    outcome: crate::Outcome,
    failure: Option<&crate::Failure>,
    started: host::Stopwatch,
) -> Result<u8, crate::AdapterError> {
    let (status, exit_code) = match outcome {
        crate::Outcome::Violation => ("confirmed_violation", 1),
        crate::Outcome::Pass | crate::Outcome::Exhausted => ("budget_complete", 0),
        crate::Outcome::InfraError => ("infra_error", 2),
        crate::Outcome::InvalidReplay | crate::Outcome::Nondeterministic => {
            return Err(crate::AdapterError::new("unexpected exploration outcome"));
        }
    };

    let summary = serde_json::json!({
        "schema": 1,
        "command": "test",
        "status": status,
        "provenance": before,
        "config": &campaign.config,
        "target_config": &campaign.target_config,
        "runs_started": campaign.runs_started(),
        "steps_executed": campaign.steps_executed,
        "elapsed_seconds": started.elapsed_seconds(),
        "runs": &campaign.runs,
        "infrastructure_failure": if outcome == crate::Outcome::InfraError {
            campaign.failing_run.as_ref()
        } else {
            None
        },
    });

    let destination = output_directory(config, requested, "test")?;

    if let Some(failure) = failure {
        let run = campaign
            .failing_run
            .as_ref()
            .ok_or_else(|| crate::AdapterError::new("confirmed failure trace is missing"))?;

        crate::write_failure_bundle(&destination, failure, &run.trace, &summary)?;
    } else {
        crate::write_summary_bundle(&destination, &summary)?;
    }

    host::write_json(&serde_json::json!({
        "schema": 1,
        "command": "test",
        "status": status,
        "output": destination,
        "runs_started": campaign.runs_started(),
        "steps_executed": campaign.steps_executed,
    }))?;

    Ok(exit_code)
}

fn validate_failure_path(path: &std::path::Path) -> Result<(), crate::AdapterError> {
    if path.file_name() != Some(std::ffi::OsStr::new("failure.json")) {
        return Err(crate::AdapterError::new(
            "expected a path to a bundle's failure.json",
        ));
    }
    Ok(())
}

fn load_requested_failure(
    path: &std::path::Path,
) -> Result<crate::FailureBundle, crate::AdapterError> {
    validate_failure_path(path)?;
    let directory = path
        .parent()
        .ok_or_else(|| crate::AdapterError::new("failure path has no parent directory"))?;

    let directory = if directory.as_os_str().is_empty() {
        std::path::Path::new(".")
    } else {
        directory
    };

    crate::load_failure_bundle(directory)
}

fn execute_replay<A: crate::Adapter>(
    config: &crate::ResolvedConfig,
    options: ReplayArgs,
) -> Result<u8, crate::AdapterError> {
    let bundle = load_requested_failure(&options.failure)?;
    let before = current_provenance(config)?;

    let mode = if options.allow_target_mismatch {
        crate::ReplayMode::AllowTargetMismatch
    } else {
        crate::ReplayMode::Strict
    };

    // Replay uses the artifact's recorded target configuration.
    let report = crate::replay::<A>(&bundle.failure, &before, mode)?;

    ensure_provenance_unchanged(config, &before)?;

    let exit_code = match report.outcome {
        crate::Outcome::Violation => 1,
        crate::Outcome::Pass => 0,
        crate::Outcome::Exhausted
        | crate::Outcome::InvalidReplay
        | crate::Outcome::Nondeterministic
        | crate::Outcome::InfraError => 2,
    };

    host::write_json(&serde_json::json!({
        "schema": 1,
        "command": "replay",
        "failure": options.failure,
        "current_provenance": before,
        "report": report,
    }))?;

    Ok(exit_code)
}

fn execute_shrink<A: crate::Adapter>(
    config: &crate::ResolvedConfig,
    options: ShrinkArgs,
) -> Result<u8, crate::AdapterError> {
    let bundle = load_requested_failure(&options.failure)?;
    let before = current_provenance(config)?;
    let started = host::Stopwatch::start();

    let report = crate::shrink::<A>(&bundle.failure, &before, options.attempts)?;

    ensure_provenance_unchanged(config, &before)?;

    let destination = output_directory(config, options.output, "shrink")?;

    let summary = serde_json::json!({
        "schema": 1,
        "command": "shrink",
        "source_failure": &options.failure,
        "source_trace_sha256": &bundle.failure.trace_sha256,
        "provenance": &before,
        "original_actions": report.original_actions,
        "minimized_actions": report.minimized.actions.len(),
        "attempt_budget": options.attempts,
        "attempts": report.attempts,
        "status": report.status,
        "elapsed_seconds": started.elapsed_seconds(),
    });

    crate::write_failure_bundle(
        &destination,
        &report.minimized,
        &report.minimized_trace,
        &summary,
    )?;

    host::write_json(&serde_json::json!({
        "schema": 1,
        "command": "shrink",
        "output": destination,
        "original_actions": report.original_actions,
        "minimized_actions": report.minimized.actions.len(),
        "attempts": report.attempts,
        "status": report.status,
    }))?;

    Ok(0)
}

fn output_directory(
    config: &crate::ResolvedConfig,
    requested: Option<PathBuf>,
    command: &str,
) -> Result<PathBuf, crate::AdapterError> {
    if let Some(path) = requested {
        // Explicit CLI paths are relative to the invocation directory.
        // The parent must exist; the bundle writer rejects existing output.
        return Ok(path);
    }

    host::artifact_directory(&config.artifacts_dir, command)
}

fn current_provenance(
    config: &crate::ResolvedConfig,
) -> Result<crate::Provenance, crate::AdapterError> {
    let inputs: Vec<&str> = config.adapter_inputs.iter().map(String::as_str).collect();

    let current = crate::capture_provenance(
        &config.target_root,
        &config.adapter_root,
        &inputs,
        &config.lockfile,
    )?;

    if let Some(encoded) = host::expected_source()? {
        let expected: crate::Provenance = serde_json::from_str(&encoded).map_err(|error| {
            crate::AdapterError::new(format!("invalid wrapper source snapshot: {error}"))
        })?;

        expected.validate()?;

        // Compare source inputs. The installed wrapper can have been
        // compiled with a different compiler or core version.
        // The runner records its own engine/toolchain identity.
        if current.target_commit != expected.target_commit
            || current.target_patch_sha256 != expected.target_patch_sha256
            || current.adapter_sha256 != expected.adapter_sha256
            || current.lock_sha256 != expected.lock_sha256
        {
            return Err(crate::AdapterError::new(
                "runner source inputs differ from the wrapper build snapshot",
            ));
        }
    }

    Ok(current)
}

fn ensure_provenance_unchanged(
    config: &crate::ResolvedConfig,
    expected: &crate::Provenance,
) -> Result<(), crate::AdapterError> {
    if current_provenance(config)? != *expected {
        return Err(crate::AdapterError::new(
            "execution inputs changed during execution",
        ));
    }

    Ok(())
}

fn save_test_diagnostic(
    config: &crate::ResolvedConfig,
    requested: Option<PathBuf>,
    campaign: &crate::CampaignReport,
    provenance: &crate::Provenance,
    confirmations: &[crate::ReplayReport],
    reason: &str,
) -> Result<u8, crate::AdapterError> {
    let destination = output_directory(config, requested, "test-diagnostic")?;

    let summary = serde_json::json!({
        "schema": 1,
        "command": "test",
        "status": "inconclusive",
        "confirmed": false,
        "reason": reason,
        "provenance_at_start": provenance,
        "campaign": campaign,
        "confirmation_reports": confirmations,
    });

    crate::write_summary_bundle(&destination, &summary)?;

    host::write_json(&serde_json::json!({
        "schema": 1,
        "command": "test",
        "status": "inconclusive",
        "confirmed": false,
        "reason": reason,
        "output": destination,
    }))?;

    Ok(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_definition_is_consistent() {
        use clap::CommandFactory;

        RunnerArgs::command().debug_assert();
    }

    #[test]
    fn test_defaults_match_engine_defaults() {
        let parsed = RunnerArgs::try_parse_from(["adv-runner", "test"]).unwrap();

        assert_eq!(parsed.config, PathBuf::from(".adv/adv.json"));

        let RunnerEntry::Run(RunnerCommand::Test(args)) = parsed.command else {
            panic!("expected test command");
        };

        let defaults = crate::RunConfig::default();
        assert_eq!(args.runs, defaults.runs);
        assert_eq!(args.steps, defaults.max_steps);
        assert_eq!(args.seed, defaults.master_seed);
        assert!(args.output.is_none());
    }

    #[test]
    fn verify_and_shrink_have_expected_defaults() {
        let parsed = RunnerArgs::try_parse_from(["adv-runner", "verify"]).unwrap();

        let RunnerEntry::Run(RunnerCommand::Verify(args)) = parsed.command else {
            panic!("expected verify command");
        };

        assert_eq!(args.seeds, 10);
        assert_eq!(args.steps, 200);
        assert_eq!(args.seed, 42);

        let parsed =
            RunnerArgs::try_parse_from(["adv-runner", "shrink", "saved/failure.json"]).unwrap();

        let RunnerEntry::Run(RunnerCommand::Shrink(args)) = parsed.command else {
            panic!("expected shrink command");
        };

        assert_eq!(args.attempts, crate::shrink::DEFAULT_SHRINK_ATTEMPTS);
        assert!(args.output.is_none());
    }

    #[test]
    fn invalid_budgets_are_rejected_by_parser() {
        for arguments in [
            ["adv-runner", "test", "--runs", "0"],
            ["adv-runner", "test", "--steps", "0"],
            ["adv-runner", "test", "--runs", "10001"],
            ["adv-runner", "verify", "--seeds", "0"],
            ["adv-runner", "verify", "--steps", "100001"],
        ] {
            assert!(
                RunnerArgs::try_parse_from(arguments).is_err(),
                "expected rejection: {arguments:?}"
            );
        }

        assert!(
            RunnerArgs::try_parse_from(
                ["adv-runner", "shrink", "failure.json", "--attempts", "0",]
            )
            .is_err()
        );
    }

    #[test]
    fn replay_preserves_paths_and_requires_explicit_mismatch_flag() {
        let parsed =
            RunnerArgs::try_parse_from(["adv-runner", "replay", "saved results/failure.json"])
                .unwrap();

        let RunnerEntry::Run(RunnerCommand::Replay(args)) = parsed.command else {
            panic!("expected replay command");
        };

        assert_eq!(args.failure, PathBuf::from("saved results/failure.json"));
        assert!(!args.allow_target_mismatch);

        let parsed = RunnerArgs::try_parse_from([
            "adv-runner",
            "replay",
            "saved results/failure.json",
            "--allow-target-mismatch",
            "--config",
            "custom/adv.json",
        ])
        .unwrap();

        assert_eq!(parsed.config, PathBuf::from("custom/adv.json"));

        let RunnerEntry::Run(RunnerCommand::Replay(args)) = parsed.command else {
            panic!("expected replay command");
        };

        assert!(args.allow_target_mismatch);
    }
}
