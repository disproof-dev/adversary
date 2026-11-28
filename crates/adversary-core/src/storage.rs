//! Failure bundle persistence.
//!
//! Each bundle gets a new directory. Individual files are published using
//! hard links, which fail if the final filename already exists.
//! failure.json is published last as the completion marker.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{AdapterError, Failure, Trace, TraceStep, canonical_json, host};

/// Initial file-size policy, applied independently to each bundle file.
pub const MAX_BUNDLE_FILE_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailureBundle {
    pub failure: Failure,
    pub trace: Trace,
    pub summary: Value,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum StoredTraceRecord {
    Initial { observation: Value },
    Step { action: Value, observation: Value },
}

/// Loads and validates a completed bundle without executing target code.
pub fn load_failure_bundle(directory: &Path) -> Result<FailureBundle, AdapterError> {
    // Read the completion marker first. Missing failure.json means
    // this is not a completed bundle.
    let failure_text = read_bounded_text(&directory.join("failure.json"))?;
    let failure = Failure::from_json(&failure_text)?;

    if failure.actions.len() > crate::engine::MAX_STEPS_PER_RUN as usize {
        return Err(AdapterError::new(
            "saved failure exceeds the replay action limit",
        ));
    }

    let trace_text = read_bounded_text(&directory.join(&failure.trace_file))?;
    let trace = parse_trace(&trace_text, failure.actions.len())?;

    if trace
        .steps
        .iter()
        .zip(&failure.actions)
        .any(|(step, action)| &step.action != action)
    {
        return Err(AdapterError::new(
            "saved trace actions do not match failure artifact",
        ));
    }

    if trace.sha256()? != failure.trace_sha256 {
        return Err(AdapterError::new(
            "saved trace hash does not match failure artifact",
        ));
    }

    let summary_text = read_bounded_text(&directory.join("summary.json"))?;

    let summary = serde_json::from_str(&summary_text)
        .map_err(|error| AdapterError::new(format!("invalid summary JSON: {error}")))?;

    Ok(FailureBundle {
        failure,
        trace,
        summary,
    })
}

fn read_bounded_text(path: &Path) -> Result<String, AdapterError> {
    let bytes = host::read_bounded_file(
        path,
        MAX_BUNDLE_FILE_BYTES as u64,
        "open bundle file",
        "read bundle file",
    )?;

    if bytes.len() > MAX_BUNDLE_FILE_BYTES {
        return Err(AdapterError::new(format!(
            "bundle file exceeds {MAX_BUNDLE_FILE_BYTES} bytes: {}",
            path.display()
        )));
    }

    String::from_utf8(bytes)
        .map_err(|error| AdapterError::new(format!("bundle file is not UTF-8: {error}")))
}

fn parse_trace(input: &str, expected_steps: usize) -> Result<Trace, AdapterError> {
    let mut lines = input.lines();

    let first = lines
        .next()
        .ok_or_else(|| AdapterError::new("trace is empty"))?;

    let first: StoredTraceRecord = serde_json::from_str(first)
        .map_err(|error| AdapterError::new(format!("invalid initial trace record: {error}")))?;

    let initial = match first {
        StoredTraceRecord::Initial { observation } => observation,
        StoredTraceRecord::Step { .. } => {
            return Err(AdapterError::new(
                "trace must begin with an initial observation",
            ));
        }
    };

    let mut trace = Trace::new(initial);

    for line in lines {
        if trace.steps.len() >= expected_steps {
            return Err(AdapterError::new(
                "trace contains more steps than the failure artifact",
            ));
        }

        let record: StoredTraceRecord = serde_json::from_str(line)
            .map_err(|error| AdapterError::new(format!("invalid trace record: {error}")))?;

        match record {
            StoredTraceRecord::Step {
                action,
                observation,
            } => {
                trace.steps.push(TraceStep {
                    action,
                    observation,
                });
            }

            StoredTraceRecord::Initial { .. } => {
                return Err(AdapterError::new(
                    "initial observation may appear only once",
                ));
            }
        }
    }

    if trace.steps.len() != expected_steps {
        return Err(AdapterError::new(
            "trace contains fewer steps than the failure artifact",
        ));
    }

    Ok(trace)
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum TraceRecord<'a> {
    Initial {
        observation: &'a Value,
    },
    Step {
        action: &'a Value,
        observation: &'a Value,
    },
}

/// Writes a new bundle without overwriting any existing directory.
///
/// The caller must replay-confirm the failure before publishing it.
/// This function checks artifact/trace consistency, not target behavior.
///
/// The destination's parent directory must already exist.
pub fn write_failure_bundle<S: Serialize>(
    destination: &Path,
    failure: &Failure,
    trace: &Trace,
    summary: &S,
) -> Result<(), AdapterError> {
    failure.validate()?;

    if trace.sha256()? != failure.trace_sha256 {
        return Err(AdapterError::new(
            "trace hash does not match failure artifact",
        ));
    }

    if trace.steps.len() != failure.actions.len()
        || trace
            .steps
            .iter()
            .zip(&failure.actions)
            .any(|(step, action)| &step.action != action)
    {
        return Err(AdapterError::new(
            "trace actions do not match failure artifact",
        ));
    }

    let failure_bytes = failure.to_json()?.into_bytes();
    let trace_bytes = trace_jsonl(trace)?;
    let summary_bytes =
        serde_json::to_vec_pretty(summary).map_err(|error| AdapterError::new(error.to_string()))?;

    if failure.actions.len() > crate::engine::MAX_STEPS_PER_RUN as usize {
        return Err(AdapterError::new("failure exceeds the replay action limit"));
    }

    for (name, bytes) in [
        ("failure.json", &failure_bytes),
        ("trace.jsonl", &trace_bytes),
        ("summary.json", &summary_bytes),
    ] {
        if bytes.len() > MAX_BUNDLE_FILE_BYTES {
            return Err(AdapterError::new(format!(
                "{name} exceeds {MAX_BUNDLE_FILE_BYTES} bytes"
            )));
        }
    }

    host::create_directory(destination, "create bundle directory")?;

    host::publish_file(destination, "trace.jsonl", &trace_bytes)?;
    host::publish_file(destination, "summary.json", &summary_bytes)?;

    // Persist preceding directory entries before the completion marker.
    host::sync_directory(destination)?;

    host::publish_file(destination, "failure.json", &failure_bytes)?;

    host::sync_directory(destination)?;

    if let Some(parent) = destination.parent() {
        let parent = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };

        host::sync_directory(parent)?;
    }

    Ok(())
}

fn trace_jsonl(trace: &Trace) -> Result<Vec<u8>, AdapterError> {
    let mut output = Vec::new();

    append_record(
        &mut output,
        &TraceRecord::Initial {
            observation: &trace.initial,
        },
    )?;

    for step in &trace.steps {
        append_record(
            &mut output,
            &TraceRecord::Step {
                action: &step.action,
                observation: &step.observation,
            },
        )?;
    }

    Ok(output)
}

fn append_record(output: &mut Vec<u8>, record: &TraceRecord<'_>) -> Result<(), AdapterError> {
    output.extend(canonical_json(record)?);
    output.push(b'\n');
    Ok(())
}

/// Saves a clean or infrastructure-error campaign summary in a new directory.
pub fn write_summary_bundle<S: Serialize>(
    destination: &Path,
    summary: &S,
) -> Result<(), AdapterError> {
    let bytes =
        serde_json::to_vec_pretty(summary).map_err(|error| AdapterError::new(error.to_string()))?;

    if bytes.len() > MAX_BUNDLE_FILE_BYTES {
        return Err(AdapterError::new(
            "summary exceeds the bundle file size limit",
        ));
    }

    host::create_directory(destination, "create summary directory")?;

    host::publish_file(destination, "summary.json", &bytes)?;
    host::sync_directory(destination)?;

    if let Some(parent) = destination.parent() {
        let parent = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        host::sync_directory(parent)?;
    }

    Ok(())
}
