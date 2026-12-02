use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
};

pub use adversary_core::cli::{ReplayArgs, RunnerCommand, ShrinkArgs, TestArgs, VerifyArgs};
use adversary_core::{AdapterError, host};

use crate::project::{RunnerRef, RunnerSelection};

/// A validated invocation of one runner operation.
#[derive(Debug)]
pub struct RunRequest {
    runner: RunnerRef,
    invocation_dir: PathBuf,
    command: RunnerCommand,
}

impl RunRequest {
    pub fn new(
        invocation_dir: &Path,
        selection: &RunnerSelection,
        command: RunnerCommand,
    ) -> Result<Self, AdapterError> {
        command.validate_options()?;
        let invocation_dir = host::canonicalize(invocation_dir).map_err(|error| {
            AdapterError::new(format!(
                "cannot locate invocation directory {}: {error}",
                invocation_dir.display()
            ))
        })?;
        let runner = selection.resolve(&invocation_dir)?;
        match &command {
            RunnerCommand::Verify(_) => {}
            RunnerCommand::Test(options) => {
                validate_output(&invocation_dir, options.output.as_deref())?;
            }
            RunnerCommand::Replay(options) => validate_failure(&invocation_dir, &options.failure)?,
            RunnerCommand::Shrink(options) => {
                validate_failure(&invocation_dir, &options.failure)?;
                validate_output(&invocation_dir, options.output.as_deref())?;
            }
        }
        Ok(Self {
            runner,
            invocation_dir,
            command,
        })
    }

    pub fn runner(&self) -> &RunnerRef {
        &self.runner
    }

    pub(crate) fn runner_arguments(&self) -> Vec<OsString> {
        let mut args = vec![OsString::from("--config"), self.runner.config_path().into()];
        match &self.command {
            RunnerCommand::Verify(options) => {
                args.push("verify".into());
                push_number(&mut args, "--seeds", options.seeds);
                push_number(&mut args, "--steps", options.steps);
                push_number(&mut args, "--seed", options.seed);
            }
            RunnerCommand::Test(options) => {
                args.push("test".into());
                push_number(&mut args, "--runs", options.runs);
                push_number(&mut args, "--steps", options.steps);
                push_number(&mut args, "--seed", options.seed);
                self.push_output(&mut args, options.output.as_deref());
            }
            RunnerCommand::Replay(options) => {
                args.push("replay".into());
                if options.allow_target_mismatch {
                    args.push("--allow-target-mismatch".into());
                }
                args.push("--".into());
                args.push(self.child_path(&options.failure).into());
            }
            RunnerCommand::Shrink(options) => {
                args.push("shrink".into());
                push_number(&mut args, "--attempts", options.attempts);
                self.push_output(&mut args, options.output.as_deref());
                args.push("--".into());
                args.push(self.child_path(&options.failure).into());
            }
        }
        args
    }

    fn push_output(&self, args: &mut Vec<OsString>, output: Option<&Path>) {
        if let Some(path) = output {
            let mut arg = OsString::from("--output=");
            arg.push(self.child_path(path));
            args.push(arg);
        }
    }

    fn child_path(&self, path: &Path) -> PathBuf {
        // The legacy runner echoes explicit paths in its JSON report.
        if self.invocation_dir == self.runner.working_dir {
            path.to_owned()
        } else {
            self.invocation_dir.join(path)
        }
    }
}

fn push_number(args: &mut Vec<OsString>, flag: &str, value: impl ToString) {
    args.push(flag.into());
    args.push(value.to_string().into());
}

fn validate_failure(invocation_dir: &Path, path: &Path) -> Result<(), AdapterError> {
    let metadata = fs::metadata(invocation_dir.join(path)).map_err(|error| {
        AdapterError::new(format!("cannot read failure {}: {error}", path.display()))
    })?;
    if !metadata.is_file() {
        return Err(AdapterError::new(format!(
            "failure must be a file: {}",
            path.display()
        )));
    }
    Ok(())
}

fn validate_output(invocation_dir: &Path, path: Option<&Path>) -> Result<(), AdapterError> {
    let Some(path) = path else { return Ok(()) };
    if path.as_os_str().is_empty() {
        return Err(AdapterError::new("output directory must not be empty"));
    }
    let destination = invocation_dir.join(path);
    // The runner still enforces no-overwrite at publication time.
    match fs::symlink_metadata(&destination) {
        Ok(_) => Err(AdapterError::new(format!(
            "output directory already exists: {}",
            path.display()
        ))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if destination.parent().is_some_and(Path::is_dir) {
                Ok(())
            } else {
                Err(AdapterError::new(format!(
                    "output directory parent must exist: {}",
                    path.display()
                )))
            }
        }
        Err(error) => Err(AdapterError::new(format!(
            "cannot inspect output directory {}: {error}",
            path.display()
        ))),
    }
}
