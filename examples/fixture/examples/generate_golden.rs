//! Generates the checked-in synthetic fixture bundle.
//!
//! Run explicitly when establishing or intentionally updating the format.
//! Refuses to overwrite an existing bundle.

use std::{error::Error, path::PathBuf};

use adversary_core::{Adapter, Failure, Outcome, Provenance, ReplayMode, Trace, replay};
use adversary_fixture::{Action, Fixture, MessageId};
use adversary_host::{self as host, write_failure_bundle};
use serde_json::json;

fn main() -> Result<(), Box<dyn Error>> {
    let config = json!({"buggy": true});

    let actions = golden_actions();

    let mut adapter = Fixture::new(42, &config)?;
    let mut trace = Trace::new(adapter.observe());

    for action in &actions {
        // Every prefix before the final action must be clean.
        adapter.check()?;
        adapter.step(action)?;
        trace.push(action, adapter.observe())?;
    }

    let violation = adapter
        .check()
        .expect_err("the golden sequence must trigger duplicate application");

    // These identities are synthetic test data, not captured provenance.
    let provenance = Provenance {
        engine_version: "0.1.0".into(),
        target_commit: "a".repeat(40),
        target_patch_sha256: "b".repeat(64),
        adapter_sha256: "c".repeat(64),
        lock_sha256: "d".repeat(64),
        toolchain: "synthetic-golden-fixture".into(),
    };

    let failure = Failure {
        schema: 1,
        provenance: provenance.clone(),
        master_seed: 42,
        run_seed: 42,
        config,
        actions: actions
            .iter()
            .map(serde_json::to_value)
            .collect::<Result<Vec<_>, _>>()?,
        violation,
        trace_sha256: trace.sha256()?,
        trace_file: "trace.jsonl".into(),
    };

    for _ in 0..2 {
        let report = replay::<Fixture>(&failure, &provenance, ReplayMode::Strict)?;

        assert_eq!(report.outcome, Outcome::Violation);
    }

    let summary = json!({
        "schema": 1,
        "kind": "synthetic_golden_fixture",
        "description": "Scripted duplicate-apply failure; synthetic provenance",
        "steps_executed": actions.len(),
    });

    let destination =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/duplicate_apply");

    write_failure_bundle(&destination, &failure, &trace, &summary)?;

    host::print_stdout(format_args!("Wrote {}\n", destination.display()));
    Ok(())
}

fn golden_actions() -> [Action; 4] {
    [
        Action::Propose,
        Action::Deliver {
            message: MessageId {
                operation: 0,
                to: 0,
                attempt: 0,
            },
        },
        Action::Retry {
            operation: 0,
            to: 0,
        },
        Action::Deliver {
            message: MessageId {
                operation: 0,
                to: 0,
                attempt: 1,
            },
        },
    ]
}
