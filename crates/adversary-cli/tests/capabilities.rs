use std::{fs, path::Path, process::Command};

use adversary_cli::{
    capabilities::{ReviewedRun, RunnerCapabilities, execute_reviewed, inspect_runner},
    execute::RunExit,
    project::{RunnerRef, RunnerSelection},
    request::{RunRequest, RunnerCommand, VerifyArgs},
};
use adversary_core::{RunnerConfig, host::TemporaryDirectory};
use serde_json::json;

#[path = "../../adversary-core/src/host/test_git.rs"]
mod test_git;

const RUNNER: &str = r#"
fn main() -> std::process::ExitCode {
    if !std::env::args().any(|argument| argument == "describe") {
        return std::process::ExitCode::SUCCESS;
    }
    let response = include_str!("../response.txt");
    if response == "legacy" {
        eprint!("error: unrecognized subcommand 'describe'\n\nUsage: example [OPTIONS] <COMMAND>\n\nFor more information, try '--help'.\n");
        return std::process::ExitCode::from(2);
    }
    if response == "access denied" {
        eprintln!("permission denied while inspecting the configuration");
        return std::process::ExitCode::from(2);
    }
    if response == "oversized" {
        println!("{}", " ".repeat(1024 * 1024 + 1));
    } else {
        print!("{response}");
    }
    std::process::ExitCode::SUCCESS
}
"#;

struct Fixture(TemporaryDirectory);

impl Fixture {
    fn new() -> Self {
        let fixture = Self(TemporaryDirectory::new("adv-capability-test").unwrap());
        let root = fixture.root();
        run(root, "git", &["init", "--template="]);
        fs::create_dir(root.join("src")).unwrap();
        fs::write(root.join(".gitignore"), "/target/\n").unwrap();
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"capability-fixture\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        ).unwrap();
        fs::write(root.join("src/main.rs"), RUNNER).unwrap();
        fs::write(root.join("response.txt"), "legacy").unwrap();
        fs::write(
            root.join("adv.json"),
            serde_json::to_vec(&RunnerConfig {
                schema: 1,
                target_root: ".".into(),
                runner_manifest: "Cargo.toml".into(),
                adapter_root: ".".into(),
                adapter_inputs: ["adv.json", "Cargo.toml", "response.txt", "src/main.rs"]
                    .map(str::to_owned)
                    .to_vec(),
                lockfile: "Cargo.lock".into(),
                artifacts_dir: "artifacts".into(),
                target_config: json!({}),
            })
            .unwrap(),
        )
        .unwrap();
        run(root, "cargo", &["generate-lockfile", "--offline"]);
        fixture.commit("Initial legacy runner");
        fixture
    }

    fn root(&self) -> &Path {
        self.0.path()
    }

    fn selection() -> RunnerSelection {
        RunnerSelection::Config("adv.json".into())
    }

    fn runner(&self) -> RunnerRef {
        Self::selection().resolve(self.root()).unwrap()
    }

    fn request(&self) -> RunRequest {
        RunRequest::new(
            self.root(),
            &Self::selection(),
            RunnerCommand::Verify(VerifyArgs {
                seeds: 1,
                steps: 1,
                seed: 42,
            }),
        )
        .unwrap()
    }

    fn respond(&self, response: &str) {
        fs::write(self.root().join("response.txt"), response).unwrap();
        self.commit("Change runner response");
    }

    fn commit(&self, message: &str) {
        run(self.root(), "git", &["add", "."]);
        test_git::commit(self.root(), message);
    }
}

fn run(root: &Path, command: &str, arguments: &[&str]) {
    let output = Command::new(command)
        .current_dir(root)
        .args(arguments)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn description(ids: &[&str]) -> String {
    json!({
        "schema": 1,
        "command": "describe",
        "named_checks": true,
        "property_ids": ids,
        "workload_recording": false,
        "read_failure_schemas": [1],
        "write_failure_schema": 1,
    })
    .to_string()
}

#[test]
fn older_runners_expose_opaque_all_and_changed_scope_requires_review() {
    let fixture = Fixture::new();
    let request = fixture.request();
    let legacy = inspect_runner(request.runner()).unwrap();
    assert_eq!(legacy.capabilities(), &RunnerCapabilities::Legacy);
    assert!(matches!(
        execute_reviewed(&request, &legacy).unwrap(),
        ReviewedRun::Executed(RunExit::Success)
    ));

    fixture.respond(&description(&["storage", "delivery"]));
    let ReviewedRun::ReviewRequired(review) = execute_reviewed(&request, &legacy).unwrap() else {
        panic!("runner changed from opaque to named checks");
    };
    assert_eq!(
        review.capabilities().property_ids().unwrap(),
        ["storage", "delivery"]
    );
    assert!(matches!(
        execute_reviewed(&request, &review).unwrap(),
        ReviewedRun::Executed(RunExit::Success)
    ));

    fixture.respond(&format!("{}\n", description(&["storage", "delivery"])));
    assert!(matches!(
        execute_reviewed(&request, &review).unwrap(),
        ReviewedRun::Executed(RunExit::Success)
    ));
    fixture.respond(&description(&["delivery", "storage"]));
    let ReviewedRun::ReviewRequired(review) = execute_reviewed(&request, &review).unwrap() else {
        panic!("runner changed check priority");
    };
    assert_eq!(
        review.capabilities().property_ids().unwrap(),
        ["delivery", "storage"]
    );
    let path = fixture.root().join("adv.json");
    let mut config: RunnerConfig = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    config.target_config = json!({"changed": true});
    fs::write(path, serde_json::to_vec(&config).unwrap()).unwrap();
    fixture.commit("Change the reviewed runner configuration");
    let ReviewedRun::ReviewRequired(review) = execute_reviewed(&request, &review).unwrap() else {
        panic!("the configuration changed after review");
    };
    assert_eq!(
        review.capabilities().property_ids().unwrap(),
        ["delivery", "storage"]
    );
}

#[test]
fn bad_descriptions_and_failed_builds_surface_the_actual_diagnostic() {
    let fixture = Fixture::new();
    for (response, diagnostic) in [
        ("{".into(), "invalid runner description"),
        (description(&["duplicate", "duplicate"]), "property_ids[1]"),
        (
            r#"{"schema":1,"command":"describe","named_checks":false,"workload_recording":false,"read_failure_schemas":[1],"write_failure_schema":1}"#.into(),
            "missing field `property_ids`",
        ),
        ("access denied".into(), "permission denied while inspecting"),
        ("oversized".into(), "runner description output exceeds"),
    ] {
        fixture.respond(&response);
        let error = inspect_runner(&fixture.runner()).unwrap_err();
        assert!(error.message.contains(diagnostic), "{error}");
    }

    fs::write(
        fixture.root().join("src/main.rs"),
        r#"compile_error!("deliberate runner build failure");"#,
    )
    .unwrap();
    fixture.commit("Break the runner build");
    let error = inspect_runner(&fixture.runner()).unwrap_err();
    assert!(error.message.contains("runner build failed"), "{error}");
    assert!(
        error.message.contains("deliberate runner build failure"),
        "{error}"
    );
}
