use std::{fs, path::PathBuf, process::Command};

use adversary_cli::{
    catalog::{CatalogError, PropertyCatalog, load_catalog},
    project::{RunnerRef, RunnerSelection},
};
use adversary_core::host::TemporaryDirectory;
use serde_json::{Value, json};

struct Fixture {
    directory: TemporaryDirectory,
    catalog: PathBuf,
    runner: RunnerRef,
}

impl Fixture {
    fn new() -> Self {
        let directory = TemporaryDirectory::new("adversary-catalog").unwrap();
        let shared = directory.path().join(".adv");
        fs::create_dir(&shared).unwrap();
        let config = shared.join("adv.json");
        fs::write(&config, include_bytes!("../templates/adv.json")).unwrap();
        let runner = RunnerSelection::Config(config)
            .resolve(directory.path())
            .unwrap();
        Self {
            directory,
            catalog: shared.join("properties.json"),
            runner,
        }
    }

    fn load(&self, json: &str) -> Result<PropertyCatalog, CatalogError> {
        fs::write(&self.catalog, json).unwrap();
        load_catalog(&self.runner).map(Option::unwrap)
    }

    fn git(&self, args: &[&str]) {
        let result = Command::new("git")
            .current_dir(self.directory.path())
            .args(args)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
}

fn property(id: &str, source_refs: &Value) -> Value {
    json!({
        "id": id,
        "statement": "Each operation is applied at most once.",
        "assumptions": ["Each retry keeps its operation ID."],
        "source_refs": source_refs,
    })
}

#[test]
fn reads_ordered_properties_and_checks_literal_tracked_references() {
    let fixture = Fixture::new();
    assert!(load_catalog(&fixture.runner).unwrap().is_none());
    fixture.git(&["init", "--template="]);
    let docs = fixture.directory.path().join("docs");
    fs::create_dir(&docs).unwrap();
    let tracked = "docs/queue [delivery].md";
    fs::write(fixture.directory.path().join(tracked), "Delivery rules.").unwrap();
    fs::write(docs.join("queue d.md"), "This could match a Git glob.").unwrap();
    fixture.git(&["add", "--", "docs"]);
    fs::write(docs.join("draft.md"), "Untracked draft.").unwrap();

    let mut second = property("another-check", &json!([]));
    second["assumptions"] = json!([]);
    let catalog = fixture.load(&json!({
        "schema": 1,
        "properties": [
            property("once", &json!([{"path": tracked, "anchor": "Future heading"}, {"path": tracked}])),
            second
        ]
    }).to_string()).unwrap();
    assert_eq!(
        catalog
            .properties
            .iter()
            .map(|p| p.id.as_str())
            .collect::<Vec<_>>(),
        ["once", "another-check"]
    );
    assert_eq!(
        catalog.properties[0].source_refs[0].anchor.as_deref(),
        Some("Future heading")
    );
    assert!(catalog.properties[0].source_refs[1].anchor.is_none());

    // Deleting the literal file from the index while leaving it in the
    // worktree must not make the similarly named tracked file count.
    fixture.git(&["--literal-pathspecs", "rm", "--cached", "--", tracked]);
    for (path, message) in [
        (tracked, "not a tracked file"),
        ("docs/draft.md", "not a tracked file"),
        ("docs/missing.md", "cannot inspect"),
        ("docs", "expected a regular file"),
    ] {
        let error = fixture
            .load(
                &json!({"schema": 1, "properties": [property("once", &json!([{"path": path}]))]})
                    .to_string(),
            )
            .unwrap_err();
        assert_eq!(error.field, "properties[0].source_refs[0].path");
        assert!(error.message.contains(message), "{error}");
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("queue d.md", docs.join("link.md")).unwrap();
        fixture.git(&["add", "--", "docs/link.md"]);
        let input = json!({
            "schema": 1,
            "properties": [property("once", &json!([{"path": "docs/link.md"}]))],
        });
        let error = fixture.load(&input.to_string()).unwrap_err();
        assert_eq!(error.field, "properties[0].source_refs[0].path");
        assert!(
            error.message.contains("without symlink components"),
            "{error}"
        );
    }
}

#[test]
fn rejects_malformed_catalogs_with_file_and_field_diagnostics() {
    let fixture = Fixture::new();
    for (input, field, message) in [
        (
            r#"{"schema":2,"properties":[]}"#,
            "schema",
            "unsupported version",
        ),
        (
            r#"{"schema":1.0,"properties":[]}"#,
            "schema",
            "invalid type",
        ),
        (
            r#"{"schema":1,"schema":1,"properties":[]}"#,
            ".",
            "duplicate field",
        ),
        (
            r#"{"schema":1,"properties":[],"extra":false}"#,
            "extra",
            "unknown field",
        ),
        (r#"{"schema":1,"properties":[]} []"#, ".", "trailing"),
        (
            r#"{"schema":1,"properties":[{"id":"once","statement":"Valid","source_refs":[]}]}"#,
            "properties[0]",
            "missing field `assumptions`",
        ),
        (
            r#"{"schema":1,"properties":[{"id":"once","statement":"Valid","assumptions":[7],"source_refs":[]}]}"#,
            "properties[0].assumptions[0]",
            "invalid type",
        ),
        (
            r#"{"schema":1,"properties":[{"id":"once","statement":"Valid","assumptions":[],"source_refs":[{"path":"doc","anchor":null}]}]}"#,
            "properties[0].source_refs[0].anchor",
            "invalid type",
        ),
    ] {
        let error = fixture.load(input).unwrap_err();
        assert_eq!(error.path, fixture.catalog.canonicalize().unwrap());
        assert!(error.field.starts_with(field), "{error}");
        assert!(error.message.contains(message), "{error}");
    }
}
#[test]
fn rejects_invalid_property_values_and_paths() {
    let fixture = Fixture::new();
    let valid = property("once", &json!([]));
    let mut bad_statement = valid.clone();
    bad_statement["statement"] = json!(" ");
    let mut bad_assumption = valid.clone();
    bad_assumption["assumptions"] = json!(["\t"]);
    for (properties, field) in [
        (json!([property("Invalid", &json!([]))]), "properties[0].id"),
        (json!([valid, valid]), "properties[1].id"),
        (json!([bad_statement]), "properties[0].statement"),
        (json!([bad_assumption]), "properties[0].assumptions[0]"),
        (
            json!([property("once", &json!([{"path": "doc", "anchor": " "}]))]),
            "properties[0].source_refs[0].anchor",
        ),
    ] {
        let error = fixture
            .load(&json!({"schema": 1, "properties": properties}).to_string())
            .unwrap_err();
        assert_eq!(error.field, field, "{error}");
    }
    for path in [
        "/absolute.md",
        "../outside",
        "docs/../file",
        "docs//file",
        "C:/file",
        "docs/C:file",
        "docs\\file",
    ] {
        let error = fixture
            .load(
                &json!({"schema": 1, "properties": [property("once", &json!([{"path": path}]))]})
                    .to_string(),
            )
            .unwrap_err();
        assert_eq!(error.field, "properties[0].source_refs[0].path");
        assert!(error.message.contains("repository-relative"), "{error}");
    }

    fs::File::create(&fixture.catalog)
        .unwrap()
        .set_len(1024 * 1024 + 1)
        .unwrap();
    assert!(
        load_catalog(&fixture.runner)
            .unwrap_err()
            .message
            .contains("1 MiB")
    );
}

#[test]
fn a_catalog_without_source_references_needs_no_git_checkout() {
    let fixture = Fixture::new();
    let input = json!({"schema": 1, "properties": [property("once", &json!([]))]});
    let catalog = fixture.load(&input.to_string()).unwrap();
    assert_eq!(catalog.properties[0].id, "once");
}
