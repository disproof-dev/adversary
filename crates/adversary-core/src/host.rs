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

#[cfg(feature = "cli-host")]
mod scaffold;
#[cfg(test)]
pub(crate) mod test_git;
#[cfg(feature = "cli-host")]
mod watchdog;

#[cfg(feature = "cli-host")]
pub use scaffold::{initialize as initialize_scaffold, publish_scaffold};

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

pub fn write_stderr(bytes: &[u8]) -> Result<(), AdapterError> {
    io::stderr()
        .write_all(bytes)
        .map_err(|error| AdapterError::new(error.to_string()))
}

pub(crate) fn write_json(value: &impl serde::Serialize) -> Result<(), AdapterError> {
    let mut output = io::stdout().lock();
    serde_json::to_writer_pretty(&mut output, value)
        .map_err(|error| AdapterError::new(error.to_string()))?;
    writeln!(&mut output).map_err(|error| AdapterError::new(error.to_string()))
}

pub fn canonicalize(path: &Path) -> io::Result<PathBuf> {
    fs::canonicalize(path)
}

pub(crate) fn symlink_metadata(path: &Path) -> io::Result<fs::Metadata> {
    fs::symlink_metadata(path)
}

pub(crate) fn read_bounded_file(
    path: &Path,
    limit: u64,
    open_context: &str,
    read_context: &str,
) -> Result<Vec<u8>, AdapterError> {
    let file = fs::File::open(path).map_err(|error| io_error(open_context, error))?;
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| io_error(read_context, error))?;
    Ok(bytes)
}

pub(crate) fn create_directory(path: &Path, context: &str) -> Result<(), AdapterError> {
    fs::create_dir(path).map_err(|error| io_error(context, error))
}

pub(crate) fn publish_file(
    directory: &Path,
    filename: &str,
    bytes: &[u8],
) -> Result<(), AdapterError> {
    let temporary = directory.join(format!(".{filename}.tmp"));
    let final_path = directory.join(filename);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .map_err(|error| io_error("create temporary artifact", error))?;

    file.write_all(bytes)
        .map_err(|error| io_error("write artifact", error))?;
    file.sync_all()
        .map_err(|error| io_error("sync artifact", error))?;
    drop(file);

    // A hard link atomically claims the final filename without overwriting it.
    fs::hard_link(&temporary, &final_path).map_err(|error| io_error("publish artifact", error))?;
    fs::remove_file(&temporary).map_err(|error| io_error("remove temporary artifact", error))?;
    Ok(())
}

#[cfg(unix)]
pub(crate) fn sync_directory(path: &Path) -> Result<(), AdapterError> {
    fs::File::open(path)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| io_error("sync directory", error))
}

#[cfg(not(unix))]
pub(crate) fn sync_directory(_path: &Path) -> Result<(), AdapterError> {
    // File contents are still synchronized before publication.
    Ok(())
}

fn io_error(context: &str, error: io::Error) -> AdapterError {
    if context.is_empty() {
        AdapterError::new(error.to_string())
    } else {
        AdapterError::new(format!("{context}: {error}"))
    }
}

pub(crate) fn git(root: &Path, args: &[&str]) -> Result<String, AdapterError> {
    let output = process::Command::new("git")
        .arg("-C")
        .arg(root)
        // Avoid optional index refresh writes during inspection.
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(args)
        .output()
        .map_err(|error| io_error("could not execute Git", error))?;

    if !output.status.success() {
        return Err(AdapterError::new(format!(
            "Git provenance command failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    String::from_utf8(output.stdout).map_err(|error| AdapterError::new(error.to_string()))
}

pub fn git_worktree_root(directory: &Path) -> Result<PathBuf, AdapterError> {
    let root = git(directory, &["rev-parse", "--show-toplevel"])?;
    let root = root.strip_suffix('\n').unwrap_or(&root);
    canonicalize(Path::new(root)).map_err(|error| io_error("cannot locate Git root", error))
}

#[cfg(feature = "cli-host")]
pub fn git_tracks_regular_file(root: &Path, path: &str) -> Result<bool, AdapterError> {
    let entries = git(
        root,
        &[
            "--literal-pathspecs",
            "ls-files",
            "--stage",
            "-z",
            "--",
            path,
        ],
    )?;
    Ok(entries.split_terminator('\0').any(|entry| {
        entry.split_once('\t').is_some_and(|(header, name)| {
            name == path && matches!(header.split(' ').next(), Some("100644" | "100755"))
        })
    }))
}

pub(crate) struct Stopwatch(Instant);

impl Stopwatch {
    pub(crate) fn start() -> Self {
        Self(Instant::now())
    }

    pub(crate) fn elapsed_seconds(&self) -> f64 {
        self.0.elapsed().as_secs_f64()
    }
}

pub(crate) fn artifact_directory(root: &Path, command: &str) -> Result<PathBuf, AdapterError> {
    fs::create_dir_all(root)
        .map_err(|error| io_error("cannot create artifacts directory", error))?;
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| AdapterError::new(error.to_string()))?
        .as_nanos();
    // This timestamp is used only for storage, outside simulation and trace hashing.
    Ok(root.join(format!("{command}-{timestamp}-{}", process::id())))
}

pub(crate) fn expected_source() -> Result<Option<String>, AdapterError> {
    match env::var("ADVERSARY_EXPECTED_SOURCE") {
        Ok(value) => Ok(Some(value)),
        Err(env::VarError::NotPresent) => Ok(None),
        Err(error) => Err(AdapterError::new(format!(
            "cannot read wrapper source snapshot: {error}"
        ))),
    }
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
pub struct RunnerTimeouts {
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
pub fn build_runner(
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
pub fn generate_runner_lockfile(directory: &Path) -> Result<process::Output, AdapterError> {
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
pub fn describe_runner(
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
pub fn run_runner(
    executable: &Path,
    working_dir: &Path,
    arguments: &[std::ffi::OsString],
    expected_source: &str,
    timeout: std::time::Duration,
) -> Result<Option<i32>, AdapterError> {
    let mut child = watchdog::spawn(
        process::Command::new(executable)
            .current_dir(working_dir)
            .args(arguments)
            .env("ADVERSARY_EXPECTED_SOURCE", expected_source),
    )?;
    Ok(watchdog::wait(&mut child, timeout, "runner")?.code())
}
