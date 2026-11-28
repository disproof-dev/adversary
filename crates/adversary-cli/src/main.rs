//! Global Adversary command wrapper.

mod scaffold;
mod watchdog;

use std::{
    ffi::OsString,
    path::PathBuf,
    process::{Command, ExitCode},
};

use adversary_core::{AdapterError, cli::RunnerCommand, load_config};
use clap::{Args, Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
    name = "adv",
    version,
    about = "Find, reproduce, and shrink software failures with deterministic simulation testing."
)]
struct Cli {
    /// Runner configuration file.
    #[arg(long, global = true, default_value = ".adv/adv.json")]
    config: PathBuf,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Create a local adapter scaffold.
    Init(InitArgs),

    #[command(flatten)]
    Run(RunnerCommand),
}

#[derive(Debug, Args)]
struct InitArgs {
    /// Local path to the adversary-core crate.
    #[arg(long, value_name = "DIRECTORY")]
    core_path: PathBuf,
}

fn main() -> ExitCode {
    let arguments: Vec<OsString> = std::env::args_os().collect();

    let cli = match Cli::try_parse_from(&arguments) {
        Ok(cli) => cli,
        Err(error) => {
            let code = if error.use_stderr() { 2 } else { 0 };

            if error.print().is_err() {
                return ExitCode::from(2);
            }

            return ExitCode::from(code);
        }
    };

    let result = match cli.command {
        Commands::Init(options) => {
            if cli.config != std::path::Path::new(".adv/adv.json") {
                Err(AdapterError::new(
                    "init creates .adv/adv.json; custom --config paths are not supported for init",
                ))
            } else {
                initialize(&options)
            }
        }

        Commands::Run(_) => delegate(&cli.config, &arguments[1..]),
    };

    match result {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("adv: {error}");
            ExitCode::from(2)
        }
    }
}

fn initialize(options: &InitArgs) -> Result<u8, AdapterError> {
    let root = std::env::current_dir().map_err(|error| AdapterError::new(error.to_string()))?;

    scaffold::init(&root, &options.core_path)?;

    println!("Created .adv/.");
    println!();
    println!("Agent handoff:");
    println!("Read .adv/STARTUP.md and the target repository source.");
    println!("Implement the adapter and justified correctness properties.");
    println!("Record changes and verification results in .adv/ADAPTER_REPORT.md.");
    println!();
    println!("Prepare dependencies after reviewing the generated manifest:");
    println!("  (cd .adv && cargo generate-lockfile)");
    println!("  (cd .adv && cargo fetch --locked)");
    println!("  (cd .adv && cargo build --offline --locked)");
    println!();
    println!("The adapter intentionally fails until implemented.");
    println!("Review and commit source changes before running adv verify.");

    Ok(0)
}

fn delegate(config_path: &std::path::Path, arguments: &[OsString]) -> Result<u8, AdapterError> {
    use std::io::Write;

    let build_limit = watchdog::limit("ADV_BUILD_TIMEOUT_SECS", 900)?;
    let run_limit = watchdog::limit("ADV_TIMEOUT_SECS", 300)?;
    let config = load_config(config_path)?;
    let before = source_provenance(&config)?;

    let manifest = config
        .runner_manifest
        .canonicalize()
        .map_err(|error| AdapterError::new(format!("cannot locate runner manifest: {error}")))?;

    let build = watchdog::output(
        Command::new("cargo")
            .current_dir(
                manifest
                    .parent()
                    .ok_or_else(|| AdapterError::new("runner manifest has no parent"))?,
            )
            .arg("build")
            .arg("--manifest-path")
            .arg(&manifest)
            .arg("--bins")
            .arg("--release")
            .arg("--offline")
            .arg("--locked")
            .arg("--message-format=json"),
        build_limit,
    )?;

    std::io::stderr()
        .write_all(&build.stderr)
        .map_err(|error| AdapterError::new(error.to_string()))?;

    let messages =
        String::from_utf8(build.stdout).map_err(|error| AdapterError::new(error.to_string()))?;

    let mut executables = std::collections::BTreeSet::new();

    for line in messages.lines() {
        let message: serde_json::Value = match serde_json::from_str(line) {
            Ok(message) => message,
            Err(_) => {
                // Other build tools can emit non-JSON output.
                eprintln!("{line}");
                continue;
            }
        };

        if message["reason"] == "compiler-message"
            && let Some(rendered) = message["message"]["rendered"].as_str()
        {
            eprint!("{rendered}");
        }

        if message["reason"] != "compiler-artifact" {
            continue;
        }

        let Some(message_manifest) = message["manifest_path"].as_str() else {
            continue;
        };

        let message_manifest = std::path::Path::new(message_manifest)
            .canonicalize()
            .map_err(|error| AdapterError::new(error.to_string()))?;

        if message_manifest != manifest {
            continue;
        }

        let is_binary = message["target"]["kind"]
            .as_array()
            .is_some_and(|kinds| kinds.iter().any(|kind| kind == "bin"));

        if is_binary && let Some(executable) = message["executable"].as_str() {
            executables.insert(PathBuf::from(executable));
        }
    }

    if !build.status.success() {
        return Err(AdapterError::new(format!(
            "runner build failed: {}",
            build.status
        )));
    }

    if executables.len() != 1 {
        return Err(AdapterError::new(
            "runner package must produce exactly one binary",
        ));
    }

    let executable = executables
        .into_iter()
        .next()
        .ok_or_else(|| AdapterError::new("runner executable is missing"))?;

    let after_config = load_config(config_path)?;

    if after_config != config || source_provenance(&after_config)? != before {
        return Err(AdapterError::new(
            "configuration or source inputs changed during the runner build",
        ));
    }

    let expected_source =
        serde_json::to_string(&before).map_err(|error| AdapterError::new(error.to_string()))?;

    let mut child = watchdog::spawn(
        Command::new(executable)
            .args(arguments)
            .env("ADVERSARY_EXPECTED_SOURCE", expected_source),
    )?;
    let status = watchdog::wait(&mut child, run_limit, "runner")?;

    match status.code() {
        Some(0) => Ok(0),
        Some(1) => Ok(1),
        Some(2) => Ok(2),
        Some(code) => Err(AdapterError::new(format!(
            "runner exited with unexpected code {code}"
        ))),
        None => Err(AdapterError::new("runner terminated without an exit code")),
    }
}

fn source_provenance(
    config: &adversary_core::ResolvedConfig,
) -> Result<adversary_core::Provenance, AdapterError> {
    let inputs: Vec<&str> = config.adapter_inputs.iter().map(String::as_str).collect();

    adversary_core::capture_provenance(
        &config.target_root,
        &config.adapter_root,
        &inputs,
        &config.lockfile,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapper_command_definition_is_consistent() {
        use clap::CommandFactory;

        Cli::command().debug_assert();
    }

    #[test]
    fn wrapper_accepts_runner_commands() {
        for command in ["verify", "test"] {
            let parsed = Cli::try_parse_from(["adv", command]).unwrap();
            assert!(matches!(parsed.command, Commands::Run(_)));
        }

        for command in ["replay", "shrink"] {
            let parsed = Cli::try_parse_from(["adv", command, "failure.json"]).unwrap();

            assert!(matches!(parsed.command, Commands::Run(_)));
        }
    }

    #[test]
    fn init_requires_an_explicit_core_dependency_path() {
        assert!(Cli::try_parse_from(["adv", "init"]).is_err());

        let parsed = Cli::try_parse_from([
            "adv",
            "init",
            "--core-path",
            "/example/adversary/crates/adversary-core",
        ])
        .unwrap();

        assert!(matches!(parsed.command, Commands::Init(_)));
    }
}
