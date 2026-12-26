//! Static runner capabilities, independent of simulation state.

use std::collections::BTreeSet;

use serde::{Deserialize, Deserializer, Serialize};

use crate::{AdapterError, artifact::FAILURE_SCHEMA};

/// Grammar shared by runner names and property IDs.
pub fn valid_identifier(name: &str) -> bool {
    let bytes = name.as_bytes();
    matches!(bytes.first(), Some(b'a'..=b'z'))
        && bytes.len() <= 64
        && bytes[1..]
            .iter()
            .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
}

pub const DESCRIPTION_SCHEMA: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DescriptionCommand {
    Describe,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RunnerDescription {
    pub schema: u32,
    pub command: DescriptionCommand,
    pub named_checks: bool,
    #[serde(deserialize_with = "required_property_ids")]
    pub property_ids: Option<Vec<String>>,
    pub workload_recording: bool,
    pub read_failure_schemas: Vec<u32>,
    pub write_failure_schema: u32,
}

fn required_property_ids<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Vec<String>>, D::Error> {
    Option::deserialize(deserializer)
}

impl RunnerDescription {
    pub fn current() -> Self {
        Self {
            schema: DESCRIPTION_SCHEMA,
            command: DescriptionCommand::Describe,
            named_checks: false,
            property_ids: None,
            workload_recording: false,
            read_failure_schemas: vec![FAILURE_SCHEMA],
            write_failure_schema: FAILURE_SCHEMA,
        }
    }

    pub fn validate(&self) -> Result<(), AdapterError> {
        if self.schema != DESCRIPTION_SCHEMA {
            return Err(AdapterError::new(format!(
                "unsupported description schema: {}",
                self.schema
            )));
        }
        match (self.named_checks, &self.property_ids) {
            (false, None) => {}
            (true, Some(ids)) => {
                if ids.is_empty() {
                    return Err(AdapterError::new(
                        "property_ids must list at least one implemented check",
                    ));
                }
                let mut seen = BTreeSet::new();
                for (index, id) in ids.iter().enumerate() {
                    if !valid_identifier(id) || !seen.insert(id) {
                        return Err(AdapterError::new(format!(
                            "invalid or duplicate property_ids[{index}]: {id:?}"
                        )));
                    }
                }
            }
            _ => return Err(AdapterError::new("named_checks and property_ids disagree")),
        }
        let mut schemas = BTreeSet::new();
        for (index, schema) in self.read_failure_schemas.iter().enumerate() {
            if *schema == 0 || !schemas.insert(*schema) {
                return Err(AdapterError::new(format!(
                    "invalid or duplicate read_failure_schemas[{index}]: {schema}"
                )));
            }
        }
        if !schemas.contains(&self.write_failure_schema) {
            return Err(AdapterError::new(
                "write_failure_schema must appear in read_failure_schemas",
            ));
        }
        Ok(())
    }
}
