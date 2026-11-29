//! Global Adversary command wrapper.

use std::{ffi::OsString, path::PathBuf, process::ExitCode};

use adversary_core::{AdapterError, cli::RunnerCommand, host, load_config};
use clap::builder::styling::{AnsiColor, Styles};
use clap::{Arg, Args, CommandFactory, FromArgMatches, Parser, Subcommand, value_parser};
use owo_colors::{OwoColorize, Style};

const DEFAULT_CONFIG: &str = ".adv/adv.json";
const SCAFFOLD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/scaffold.tar"));

#[derive(Debug, Parser)]
#[command(
    name = "adv",
    version,
    about = "Find, reproduce, and shrink software failures with deterministic simulation testing."
)]
struct Cli {
    // Continue accepting `adv --config FILE <runner command>`.
    #[arg(long, hide = true)]
    config: Option<PathBuf>,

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
    /// Directory in which to create .adv/.
    #[arg(default_value = ".", value_name = "PATH")]
    path: PathBuf,

    #[arg(long, hide = true, num_args = 0..=1, default_missing_value = "")]
    core_path: Option<OsString>,

    #[arg(long, hide = true, num_args = 0..=1, default_missing_value = "")]
    config: Option<OsString>,
}

fn cli_command() -> clap::Command {
    let styles = Styles::styled()
        .header(AnsiColor::Cyan.on_default().bold())
        .usage(AnsiColor::Cyan.on_default().bold())
        .literal(AnsiColor::Cyan.on_default())
        .placeholder(AnsiColor::Yellow.on_default());
    Cli::command()
        .styles(styles)
        .mut_subcommands(|command| match command.get_name() {
            "init" => command.override_usage("adv init [PATH]"),
            _ => command.arg(
                Arg::new("runner_config")
                    .long("config")
                    .value_name("CONFIG")
                    .value_parser(value_parser!(PathBuf))
                    .help("Runner configuration file [default: .adv/adv.json]"),
            ),
        })
}

fn main() -> ExitCode {
    let arguments: Vec<OsString> = host::arguments().collect();
    let matches = match cli_command().try_get_matches_from(&arguments) {
        Ok(matches) => matches,
        Err(error) => return ExitCode::from(host::print_usage(&error)),
    };

    let result = Cli::from_arg_matches(&matches)
        .map_err(|error| AdapterError::new(error.to_string()))
        .and_then(|cli| match cli.command {
            Commands::Init(options) => initialize(&options, cli.config.is_some()),
            Commands::Run(_) => {
                let config = matches
                    .subcommand()
                    .and_then(|(_, command)| command.get_one::<PathBuf>("runner_config"));
                let config = config
                    .or(cli.config.as_ref())
                    .map_or_else(|| std::path::Path::new(DEFAULT_CONFIG), PathBuf::as_path);
                delegate(config, &arguments[1..])
            }
        });

    match result {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            let prefix = "adv:".style(Style::new().red().bold());
            host::print_terminal_stderr(format_args!("{prefix} {error}\n"));
            ExitCode::from(2)
        }
    }
}

fn initialize(options: &InitArgs, config_before_command: bool) -> Result<u8, AdapterError> {
    if options.core_path.is_some() {
        return Err(AdapterError::new(
            "--core-path is no longer needed. Use adv init [PATH].",
        ));
    }
    if config_before_command || options.config.is_some() {
        return Err(AdapterError::new(
            "init always creates .adv/adv.json. Use adv init [PATH] to choose the target directory.",
        ));
    }

    let root = host::initialize_scaffold(&options.path, SCAFFOLD)?;
    let destination = root.join(".adv");
    let label = Style::new().cyan().bold();
    host::print_terminal_stdout(format_args!(
        "{} {}/\n{} {}\n{} {}\nAfter setup, run `{}` from {}.\n",
        "Created".style(Style::new().green().bold()),
        destination.display(),
        "Setup guide:".style(label),
        destination.join("STARTUP.md").display(),
        "Adapter:".style(label),
        destination.join("src/adapter.rs").display(),
        "adv verify".style(label),
        root.display()
    ));

    Ok(0)
}

fn delegate(config_path: &std::path::Path, arguments: &[OsString]) -> Result<u8, AdapterError> {
    let timeouts = host::RunnerTimeouts::from_environment()?;
    let config = load_config(config_path)?;
    let before = source_provenance(&config)?;
    let manifest = host::canonicalize(&config.runner_manifest)
        .map_err(|error| AdapterError::new(format!("cannot locate runner manifest: {error}")))?;
    let build = host::build_runner(&manifest, timeouts.build)?;
    host::write_stderr(&build.stderr)?;

    let messages =
        String::from_utf8(build.stdout).map_err(|error| AdapterError::new(error.to_string()))?;

    let mut executables = std::collections::BTreeSet::new();

    for line in messages.lines() {
        let message: serde_json::Value = match serde_json::from_str(line) {
            Ok(message) => message,
            Err(_) => {
                // Other build tools can emit non-JSON output.
                host::print_stderr(format_args!("{line}\n"));
                continue;
            }
        };

        if message["reason"] == "compiler-message"
            && let Some(rendered) = message["message"]["rendered"].as_str()
        {
            host::print_stderr(format_args!("{rendered}"));
        }

        if message["reason"] != "compiler-artifact" {
            continue;
        }

        let Some(message_manifest) = message["manifest_path"].as_str() else {
            continue;
        };

        let message_manifest = host::canonicalize(std::path::Path::new(message_manifest))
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

    let code = host::run_runner(&executable, arguments, &expected_source, timeouts.run)?;

    match code {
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
        cli_command().debug_assert();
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
    fn init_defaults_to_the_current_directory() {
        let parsed = Cli::try_parse_from(["adv", "init"]).unwrap();
        assert!(
            matches!(parsed.command, Commands::Init(options) if options.path == std::path::Path::new("."))
        );
    }
}
