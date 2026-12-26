//! Wall-clock limits are infrastructure safeguards, never invariant failures.
use std::{
    process::{Child, Command, ExitStatus},
    time::{Duration, Instant},
};

use crate::AdapterError;

pub(super) fn limit(name: &str, default: u64) -> Result<Duration, AdapterError> {
    let seconds = match std::env::var(name) {
        Ok(value) => value
            .parse::<u64>()
            .ok()
            .filter(|value| *value > 0)
            .ok_or_else(|| {
                AdapterError::new(format!("{name} must be a positive integer in seconds"))
            })?,
        Err(std::env::VarError::NotPresent) => default,
        Err(error) => return Err(AdapterError::new(error.to_string())),
    };
    Ok(Duration::from_secs(seconds))
}

pub(super) fn spawn(command: &mut Command) -> Result<Child, AdapterError> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command
        .spawn()
        .map_err(|error| AdapterError::new(format!("could not launch process: {error}")))
}

/// Spool Cargo output to files so pipe buffers or inherited pipe handles cannot
/// block the watchdog. The temporary directory is removed on every return path.
pub(super) fn output(
    command: &mut Command,
    limit: Duration,
    label: &str,
) -> Result<std::process::Output, AdapterError> {
    capture(command, limit, label, |path| std::fs::read(path))
}

pub(super) fn bounded_output(
    command: &mut Command,
    limit: Duration,
    label: &str,
    max_bytes: u32,
) -> Result<std::process::Output, AdapterError> {
    use std::io::{self, Read};

    let max_bytes = u64::from(max_bytes);
    capture(command, limit, label, |path| {
        let mut bytes = Vec::new();
        std::fs::File::open(path)?
            .take(max_bytes + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > max_bytes {
            return Err(io::Error::other(format!(
                "{label} output exceeds {max_bytes} bytes"
            )));
        }
        Ok(bytes)
    })
}

fn capture(
    command: &mut Command,
    limit: Duration,
    label: &str,
    read: impl Fn(&std::path::Path) -> std::io::Result<Vec<u8>>,
) -> Result<std::process::Output, AdapterError> {
    use std::{fs, process::Stdio};
    let convert = |error: std::io::Error| AdapterError::new(error.to_string());
    let scratch = super::TemporaryDirectory::new("adv-build").map_err(convert)?;
    let stdout = scratch.path().join("stdout");
    let stderr = scratch.path().join("stderr");
    command.stdout(Stdio::from(fs::File::create(&stdout).map_err(convert)?));
    command.stderr(Stdio::from(fs::File::create(&stderr).map_err(convert)?));
    let mut child = spawn(command)?;
    let result = wait(&mut child, limit, label);
    if result.is_err() {
        eprint!(
            "{}",
            String::from_utf8_lossy(&read(&stderr).unwrap_or_default())
        );
    }
    Ok(std::process::Output {
        status: result?,
        stdout: read(&stdout).map_err(convert)?,
        stderr: read(&stderr).map_err(convert)?,
    })
}

fn stop(child: &mut Child) {
    // Kill the group as well as its leader: Cargo and adapters may spawn children.
    #[cfg(unix)]
    {
        let _ = Command::new("/bin/kill")
            .args(["-KILL", "--", &format!("-{}", child.id())])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

pub(super) fn wait(
    child: &mut Child,
    limit: Duration,
    label: &str,
) -> Result<ExitStatus, AdapterError> {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => (),
            Err(error) => {
                stop(child);
                return Err(AdapterError::new(format!(
                    "cannot wait for {label}: {error}"
                )));
            }
        }
        if start.elapsed() >= limit {
            stop(child);
            return Err(AdapterError::new(format!(
                "{label} timed out after {} seconds; infrastructure error, not a discovered bug",
                limit.as_secs_f64()
            )));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn preserves_exit_code() {
        let mut child = spawn(Command::new("sh").args(["-c", "exit 1"])).unwrap();
        assert_eq!(
            wait(&mut child, Duration::from_secs(2), "runner")
                .unwrap()
                .code(),
            Some(1)
        );
    }

    #[test]
    fn build_capture_preserves_output_and_bounds_hangs() {
        let result = output(
            Command::new("sh").args(["-c", "printf message; printf diagnostic >&2; exit 7"]),
            Duration::from_secs(2),
            "runner build",
        )
        .unwrap();
        assert_eq!(result.status.code(), Some(7));
        assert_eq!(result.stdout, b"message");
        assert_eq!(result.stderr, b"diagnostic");
        let error = output(
            Command::new("sh").args(["-c", "sleep 30 & wait"]),
            Duration::from_millis(100),
            "runner build",
        )
        .unwrap_err();
        assert!(error.to_string().contains("runner build timed out"));
    }

    #[test]
    fn terminates_a_hung_process_group() {
        let mut child = spawn(Command::new("sh").args(["-c", "sleep 30 & wait"])).unwrap();
        let start = Instant::now();
        let error = wait(&mut child, Duration::from_millis(100), "runner").unwrap_err();
        assert!(error.to_string().contains("infrastructure error"));
        assert!(start.elapsed() < Duration::from_secs(5));
        assert!(child.try_wait().unwrap().is_some());
    }
}
