//! Global Adversary command wrapper.

use std::{ffi::OsString, path::PathBuf, process::ExitCode};

use adversary_cli::{
    execute::execute,
    project::{AdapterName, Project, RunnerSelection},
    request::{RunRequest, RunnerCommand},
    scaffold::add_adapter,
};
use adversary_core::{AdapterError, host};
use clap::builder::styling::{AnsiColor, Styles};
use clap::{Arg, Args, CommandFactory, FromArgMatches, Parser, Subcommand, value_parser};
use owo_colors::{OwoColorize, Style};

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

    /// Manage named adapter scaffolds.
    #[command(subcommand)]
    Adapter(AdapterCommand),

    #[command(flatten)]
    Run(RunnerCommand),
}

#[derive(Debug, Subcommand)]
enum AdapterCommand {
    /// Create a named adapter in the current project.
    Add {
        #[arg(value_name = "NAME")]
        name: String,
    },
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
            "verify" | "test" | "replay" | "shrink" => command
                .arg(
                    Arg::new("runner_config")
                        .long("config")
                        .value_name("CONFIG")
                        .value_parser(value_parser!(PathBuf))
                        .help("Runner configuration file [default: .adv/adv.json]"),
                )
                .arg(
                    Arg::new("adapter")
                        .long("adapter")
                        .value_name("NAME")
                        .help("Use a named runner in .adv/adapters/"),
                ),
            _ => command,
        })
}

fn main() -> ExitCode {
    let matches = match cli_command().try_get_matches_from(host::arguments()) {
        Ok(matches) => matches,
        Err(error) => return ExitCode::from(host::print_usage(&error)),
    };

    let result = Cli::from_arg_matches(&matches)
        .map_err(|error| AdapterError::new(error.to_string()))
        .and_then(|cli| match cli.command {
            Commands::Init(options) => initialize(&options, cli.config.is_some()),
            Commands::Adapter(AdapterCommand::Add { name }) => {
                if cli.config.is_some() {
                    return Err(AdapterError::new(
                        "adapter add uses the current project. Use adv adapter add NAME without --config.",
                    ));
                }
                let name = AdapterName::parse(name)?;
                let project = Project::discover(&current_directory()?)?;
                let destination = add_adapter(&project, &name)?;
                host::print_terminal_stdout(format_args!(
                    "{} {}/\nAdapter: {}\nAfter implementing it, run `adv verify --adapter {}`.\n",
                    "Created".style(Style::new().green().bold()),
                    destination.display(),
                    destination.join("src/adapter.rs").display(),
                    name.as_str(),
                ));
                Ok(0)
            }
            Commands::Run(command) => {
                let (_, options) = matches.subcommand().expect("parsed runner command");
                let config = options
                    .get_one::<PathBuf>("runner_config")
                    .cloned()
                    .or(cli.config);
                let name = options.get_one::<String>("adapter").cloned();
                let selection = RunnerSelection::from_options(config, name)?;
                let request = RunRequest::new(&current_directory()?, &selection, command)?;
                Ok(execute(&request)?.code())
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

fn current_directory() -> Result<PathBuf, AdapterError> {
    std::env::current_dir()
        .map_err(|error| AdapterError::new(format!("cannot find current directory: {error}")))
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
