//! Versioned failure artifacts and execution provenance.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{AdapterError, CampaignReport, Outcome, Violation};

pub const FAILURE_SCHEMA: u32 = 1;

/// Identity of the code and build environment used for execution.
///
/// Hashes must be computed from actual inputs; do not use placeholders.
/// Source patches and adapter files must also be preserved for reproduction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provenance {
    pub engine_version: String,
    pub target_commit: String,
    pub target_patch_sha256: String,
    pub adapter_sha256: String,
    pub lock_sha256: String,
    pub toolchain: String,
}

impl Provenance {
    pub fn validate(&self) -> Result<(), AdapterError> {
        if self.engine_version.trim().is_empty() {
            return Err(AdapterError::new("engine_version is required"));
        }

        if self.toolchain.trim().is_empty() {
            return Err(AdapterError::new("toolchain is required"));
        }

        // Git repositories may use SHA-1 or SHA-256 object IDs.
        if !matches!(self.target_commit.len(), 40 | 64) || !is_lower_hex(&self.target_commit) {
            return Err(AdapterError::new(
                "target_commit must be a full lowercase Git object ID",
            ));
        }

        for (name, value) in [
            ("target_patch_sha256", &self.target_patch_sha256),
            ("adapter_sha256", &self.adapter_sha256),
            ("lock_sha256", &self.lock_sha256),
        ] {
            validate_sha256(name, value)?;
        }

        Ok(())
    }
}

/// The exact scenario required to reproduce a discovered violation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Failure {
    pub schema: u32,
    pub provenance: Provenance,
    pub master_seed: u64,
    pub run_seed: u64,
    pub config: Value,
    pub actions: Vec<Value>,
    pub violation: Violation,
    pub trace_sha256: String,
    pub trace_file: String,
}

impl Failure {
    pub fn from_campaign(
        campaign: &CampaignReport,
        provenance: Provenance,
    ) -> Result<Self, AdapterError> {
        let run = campaign
            .failing_run
            .as_ref()
            .ok_or_else(|| AdapterError::new("campaign has no failing trace"))?;

        if run.outcome != Outcome::Violation || run.error.is_some() {
            return Err(AdapterError::new(
                "only correctness violations can become failure artifacts",
            ));
        }

        let violation = run
            .violation
            .clone()
            .ok_or_else(|| AdapterError::new("violation details are missing"))?;

        let failure = Self {
            schema: FAILURE_SCHEMA,
            provenance,
            master_seed: campaign.config.master_seed,
            run_seed: run.run_seed,
            config: campaign.target_config.clone(),
            actions: run
                .trace
                .steps
                .iter()
                .map(|step| step.action.clone())
                .collect(),
            violation,
            trace_sha256: run.trace.sha256()?,
            trace_file: "trace.jsonl".into(),
        };

        failure.validate()?;
        Ok(failure)
    }

    pub fn validate(&self) -> Result<(), AdapterError> {
        if self.schema != FAILURE_SCHEMA {
            return Err(AdapterError::new(format!(
                "unsupported failure schema: {}",
                self.schema
            )));
        }

        self.provenance.validate()?;
        validate_sha256("trace_sha256", &self.trace_sha256)?;

        if self.violation.id.trim().is_empty() || self.violation.class.trim().is_empty() {
            return Err(AdapterError::new("violation ID and class must be nonempty"));
        }

        // Each artifact bundle will have its own directory.
        // Restrict the filename rather than accepting arbitrary paths.
        if self.trace_file != "trace.jsonl" {
            return Err(AdapterError::new("trace_file must be trace.jsonl"));
        }

        // An empty action sequence is valid: initialization may violate
        // an invariant before the first action.
        Ok(())
    }

    pub fn to_json(&self) -> Result<String, AdapterError> {
        self.validate()?;

        serde_json::to_string_pretty(self).map_err(|error| AdapterError::new(error.to_string()))
    }

    pub fn from_json(input: &str) -> Result<Self, AdapterError> {
        let failure: Self =
            serde_json::from_str(input).map_err(|error| AdapterError::new(error.to_string()))?;

        failure.validate()?;
        Ok(failure)
    }
}

fn is_lower_hex(value: &str) -> bool {
    value
        .bytes()
        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn validate_sha256(name: &str, value: &str) -> Result<(), AdapterError> {
    if value.len() != 64 || !is_lower_hex(value) {
        return Err(AdapterError::new(format!(
            "{name} must contain exactly 64 lowercase hexadecimal characters"
        )));
    }

    Ok(())
}
