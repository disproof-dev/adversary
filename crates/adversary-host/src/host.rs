//! Runtime boundary for filesystem, process, console, environment, and time access.
//! Simulation inputs and reports cross this boundary as data.

#![forbid(unsafe_code)]

use std::{
    env, fmt, fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use crate::AdapterError;

mod bundle;
mod source;

pub(crate) use bundle::{FailureFiles, publish_bundle};
#[cfg(test)]
pub(crate) use source::git;
#[cfg(feature = "cli-host")]
pub(crate) use source::git_tracks_regular_file;
#[cfg(feature = "cli-host")]
pub(crate) use source::git_worktree_root;
pub use source::{check_wrapper_source, current_provenance};
pub(crate) use source::{clean_target_commit, read_adapter_input, read_input};

#[cfg(feature = "cli-host")]
mod scaffold;
#[cfg(test)]
pub(crate) mod test_git;
#[cfg(feature = "cli-host")]
mod watchdog;

#[cfg(feature = "cli-host")]
pub use scaffold::initialize as initialize_scaffold;
#[cfg(feature = "cli-host")]
pub(crate) use scaffold::publish_scaffold;

#[cfg(feature = "cli-host")]
pub fn current_directory() -> Result<PathBuf, AdapterError> {
    env::current_dir().map_err(io_error("cannot find current directory"))
}

pub fn arguments() -> env::ArgsOs {
    env::args_os()
}

pub fn print_usage(error: &clap::Error) -> u8 {
    if error.print().is_err() || error.use_stderr() {
        2
    } else {
        0
    }
}

pub fn print_stdout(message: fmt::Arguments<'_>) {
    print!("{message}");
}

pub fn print_stderr(message: fmt::Arguments<'_>) {
    eprint!("{message}");
}

#[cfg(feature = "cli-host")]
pub fn print_terminal_stdout(message: fmt::Arguments<'_>) {
    anstream::print!("{message}");
}

#[cfg(feature = "cli-host")]
pub fn print_terminal_stderr(message: fmt::Arguments<'_>) {
    anstream::eprint!("{message}");
}

#[cfg(feature = "cli-host")]
pub(crate) fn write_stderr(bytes: &[u8]) -> Result<(), AdapterError> {
    io::stderr()
        .write_all(bytes)
        .map_err(|error| AdapterError::new(error.to_string()))
}

pub fn write_json(value: &impl serde::Serialize) -> Result<(), AdapterError> {
    let mut output = io::stdout().lock();
    serde_json::to_writer_pretty(&mut output, value)
        .map_err(|error| AdapterError::new(error.to_string()))?;
    writeln!(&mut output).map_err(|error| AdapterError::new(error.to_string()))
}

pub(crate) fn read_bounded_file(
    path: &Path,
    limit: u64,
    open_context: &str,
    read_context: &str,
) -> Result<Vec<u8>, AdapterError> {
    let file = fs::File::open(path).map_err(io_error(open_context))?;
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error(read_context))?;
    Ok(bytes)
}

fn io_error(context: &str) -> impl FnOnce(io::Error) -> AdapterError + '_ {
    move |error| {
        if context.is_empty() {
            AdapterError::new(error.to_string())
        } else {
            AdapterError::new(format!("{context}: {error}"))
        }
    }
}

pub struct Stopwatch(Instant);

impl Stopwatch {
    pub fn start() -> Self {
        Self(Instant::now())
    }

    pub fn elapsed_seconds(&self) -> f64 {
        self.0.elapsed().as_secs_f64()
    }
}

pub fn artifact_directory(root: &Path, command: &str) -> Result<PathBuf, AdapterError> {
    fs::create_dir_all(root).map_err(io_error("cannot create artifacts directory"))?;
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| AdapterError::new(error.to_string()))?
        .as_nanos();
    // This timestamp is used only for storage, outside simulation and trace hashing.
    Ok(root.join(format!("{command}-{timestamp}-{}", process::id())))
}

/// A scratch directory owned by the current process. Its name is allocated
/// using exclusive creation and the directory is removed on drop.
pub struct TemporaryDirectory(PathBuf);

impl TemporaryDirectory {
    pub fn new(prefix: &str) -> io::Result<Self> {
        temporary_directory(&env::temp_dir(), prefix).map(Self)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TemporaryDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn temporary_directory(parent: &Path, prefix: &str) -> io::Result<PathBuf> {
    let mut components = Path::new(prefix).components();
    if !matches!(components.next(), Some(std::path::Component::Normal(name)) if name == prefix)
        || components.next().is_some()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid temporary directory prefix",
        ));
    }
    let process_id = process::id();
    for suffix in 0..=u64::MAX {
        let path = parent.join(format!("{prefix}-{process_id}-{suffix}"));
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other("no available temporary directory name"))
}

#[cfg(feature = "cli-host")]
pub(crate) struct RunnerTimeouts {
    pub build: std::time::Duration,
    pub run: std::time::Duration,
}

#[cfg(feature = "cli-host")]
impl RunnerTimeouts {
    pub fn from_environment() -> Result<Self, AdapterError> {
        Ok(Self {
            build: watchdog::limit("ADV_BUILD_TIMEOUT_SECS", 900)?,
            run: watchdog::limit("ADV_TIMEOUT_SECS", 300)?,
        })
    }
}

#[cfg(feature = "cli-host")]
pub(crate) fn build_runner(
    manifest: &Path,
    timeout: std::time::Duration,
) -> Result<process::Output, AdapterError> {
    let directory = manifest
        .parent()
        .ok_or_else(|| AdapterError::new("runner manifest has no parent"))?;
    watchdog::output(
        process::Command::new("cargo")
            .current_dir(directory)
            .arg("build")
            .arg("--manifest-path")
            .arg(manifest)
            .args([
                "--bins",
                "--release",
                "--offline",
                "--locked",
                "--message-format=json",
            ]),
        timeout,
        "runner build",
    )
}

#[cfg(feature = "cli-host")]
pub(crate) fn generate_runner_lockfile(directory: &Path) -> Result<process::Output, AdapterError> {
    let timeout = watchdog::limit("ADV_BUILD_TIMEOUT_SECS", 900)?;
    watchdog::output(
        process::Command::new("cargo")
            .current_dir(directory)
            .args(["generate-lockfile", "--offline"])
            .env_remove("RUSTUP_TOOLCHAIN")
            .env("RUSTUP_AUTO_INSTALL", "0"),
        timeout,
        "runner lockfile generation",
    )
}

#[cfg(feature = "cli-host")]
pub(crate) fn describe_runner(
    executable: &Path,
    working_dir: &Path,
    config: &Path,
    expected_source: &str,
    timeout: std::time::Duration,
) -> Result<process::Output, AdapterError> {
    watchdog::bounded_output(
        process::Command::new(executable)
            .current_dir(working_dir)
            .args(["describe", "--config"])
            .arg(config)
            .env("ADVERSARY_EXPECTED_SOURCE", expected_source)
            .env("NO_COLOR", "1")
            .env("CLICOLOR_FORCE", "0"),
        timeout,
        "runner description",
        1024 * 1024,
    )
}

#[cfg(feature = "cli-host")]
pub(crate) fn run_runner(
    executable: &Path,
    working_dir: &Path,
    config: &Path,
    arguments: &[std::ffi::OsString],
    expected_source: &str,
    timeout: std::time::Duration,
) -> Result<Option<i32>, AdapterError> {
    let mut child = watchdog::spawn(
        process::Command::new(executable)
            .current_dir(working_dir)
            .arg("--config")
            .arg(config)
            .args(arguments)
            .env("ADVERSARY_EXPECTED_SOURCE", expected_source),
    )?;
    Ok(watchdog::wait(&mut child, timeout, "runner")?.code())
}
