//! Wall-clock limits are infrastructure safeguards, never invariant failures.
use std::{
    process::{Child, Command, ExitStatus},
    time::{Duration, Instant},
};

use adversary_core::AdapterError;

pub fn limit(name: &str, default: u64) -> Result<Duration, AdapterError> {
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

pub fn spawn(command: &mut Command) -> Result<Child, AdapterError> {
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
pub fn output(
    command: &mut Command,
    limit: Duration,
) -> Result<std::process::Output, AdapterError> {
    use std::{
        fs,
        process::Stdio,
        sync::atomic::{AtomicU64, Ordering},
    };
    static NEXT: AtomicU64 = AtomicU64::new(0);
    struct Scratch(std::path::PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let convert = |error: std::io::Error| AdapterError::new(error.to_string());
    let scratch = loop {
        let path = std::env::temp_dir().join(format!(
            "adv-build-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::create_dir(&path) {
            Ok(()) => break Scratch(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(convert(error)),
        }
    };
    let stdout = scratch.0.join("stdout");
    let stderr = scratch.0.join("stderr");
    command.stdout(Stdio::from(fs::File::create(&stdout).map_err(convert)?));
    command.stderr(Stdio::from(fs::File::create(&stderr).map_err(convert)?));
    let mut child = spawn(command)?;
    let result = wait(&mut child, limit, "runner build");
    if result.is_err() {
        eprint!(
            "{}",
            String::from_utf8_lossy(&fs::read(&stderr).unwrap_or_default())
        );
    }
    Ok(std::process::Output {
        status: result?,
        stdout: fs::read(stdout).map_err(convert)?,
        stderr: fs::read(stderr).map_err(convert)?,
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

pub fn wait(child: &mut Child, limit: Duration, label: &str) -> Result<ExitStatus, AdapterError> {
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
        )
        .unwrap();
        assert_eq!(result.status.code(), Some(7));
        assert_eq!(result.stdout, b"message");
        assert_eq!(result.stderr, b"diagnostic");
        let error = output(
            Command::new("sh").args(["-c", "sleep 30 & wait"]),
            Duration::from_millis(100),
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
