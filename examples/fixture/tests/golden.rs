use std::path::PathBuf;

use adversary_core::{Failure, Outcome, ReplayMode, replay};
use adversary_fixture::Fixture;
use adversary_host::load_failure_bundle;
use serde_json::json;

#[test]
fn golden_failure_round_trips_and_replays_twice() {
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/duplicate_apply");

    let bundle = load_failure_bundle(&directory).unwrap();

    assert_eq!(bundle.failure.schema, 1);
    assert_eq!(bundle.failure.run_seed, 42);
    assert_eq!(bundle.failure.config, json!({"buggy": true}));
    assert_eq!(bundle.failure.actions.len(), 4);
    assert_eq!(bundle.failure.violation.id, "at_most_once_apply");
    assert_eq!(bundle.failure.violation.class, "duplicate_apply");
    assert_eq!(
        bundle.failure.violation.evidence,
        json!({"node": 0, "operation": 0, "count": 2})
    );

    // Explicitly identify this as synthetic test data.
    assert_eq!(
        bundle.failure.provenance.toolchain,
        "synthetic-golden-fixture"
    );
    assert_eq!(bundle.summary["kind"], json!("synthetic_golden_fixture"));

    let original_json = include_str!("golden/duplicate_apply/failure.json");

    let serialized = bundle.failure.to_json().unwrap();
    assert_eq!(serialized, original_json);
    assert_eq!(Failure::from_json(&serialized).unwrap(), bundle.failure);

    for _ in 0..2 {
        // Using the recorded synthetic identity is intentional here.
        // Production replay must capture the actual executing identity.
        let report = replay::<Fixture>(
            &bundle.failure,
            &bundle.failure.provenance,
            ReplayMode::Strict,
        )
        .unwrap();

        assert_eq!(report.outcome, Outcome::Violation);
        assert_eq!(report.trace, bundle.trace);
        assert_eq!(report.violation.as_ref(), Some(&bundle.failure.violation));
    }
}
