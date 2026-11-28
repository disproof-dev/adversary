use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};

use serde_json::{Value, json};

static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);

struct TestRepository {
    root: PathBuf,
}

impl TestRepository {
    fn new(buggy: bool) -> Self {
        let root = loop {
            let sequence = NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed);
            let candidate = std::env::temp_dir().join(format!(
                "adversary cli test {} {sequence}",
                std::process::id()
            ));

            match fs::create_dir(&candidate) {
                Ok(()) => break candidate,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    continue;
                }
                Err(error) => panic!("create test directory: {error}"),
            }
        };

        let repository = Self { root };

        repository.git(&["init", "--template="]);

        fs::create_dir(repository.root.join("src")).unwrap();
        fs::create_dir(repository.root.join("artifacts")).unwrap();

        // Preserve the fixture's actual source bytes for identity checks.
        // The executable is built by Cargo for this integration test.
        // This temporary repository is not independently compiled.
        fs::write(
            repository.root.join("src/lib.rs"),
            include_bytes!("../src/lib.rs"),
        )
        .unwrap();

        fs::write(
            repository.root.join("src/main.rs"),
            include_bytes!("../src/main.rs"),
        )
        .unwrap();

        fs::write(
            repository.root.join("Cargo.toml"),
            include_bytes!("../Cargo.toml"),
        )
        .unwrap();

        fs::write(
            repository.root.join("Cargo.lock"),
            include_bytes!("../../../Cargo.lock"),
        )
        .unwrap();

        fs::write(repository.root.join(".gitignore"), "/artifacts/\n").unwrap();

        let config = json!({
            "schema": 1,
            "target_root": ".",
            "runner_manifest": "Cargo.toml",
            "adapter_root": ".",
            "adapter_inputs": [
                "Cargo.toml",
                "adv.json",
                "src/lib.rs",
                "src/main.rs"
            ],
            "lockfile": "Cargo.lock",
            "artifacts_dir": "artifacts",
            "target_config": {"buggy": buggy}
        });

        fs::write(
            repository.root.join("adv.json"),
            serde_json::to_vec_pretty(&config).unwrap(),
        )
        .unwrap();

        repository.git(&["add", "."]);
        repository.git(&[
            "-c",
            "user.name=Adversary Test",
            "-c",
            "user.email=adversary-test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=.git/disabled-test-hooks",
            "commit",
            "-m",
            "CLI test fixture",
        ]);

        repository
    }

    fn git(&self, args: &[&str]) {
        let output = Command::new("git")
            .current_dir(&self.root)
            .args(args)
            .output()
            .unwrap();

        assert_code(&output, 0);
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_adversary-fixture"))
            .current_dir(&self.root)
            .env_remove("ADVERSARY_EXPECTED_SOURCE")
            .args(["--config", "adv.json"])
            .args(args)
            .output()
            .unwrap()
    }

    fn bundle_bytes(&self, name: &str) -> Vec<Vec<u8>> {
        ["failure.json", "trace.jsonl", "summary.json"]
            .iter()
            .map(|file| fs::read(self.root.join("artifacts").join(name).join(file)).unwrap())
            .collect()
    }
}

impl Drop for TestRepository {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn assert_code(output: &Output, expected: i32) {
    assert_eq!(
        output.status.code(),
        Some(expected),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}

fn stdout_json(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn verification_matches_across_separate_processes() {
    for buggy in [false, true] {
        let repository = TestRepository::new(buggy);

        let first = repository.run(&["verify", "--seeds", "10", "--steps", "200", "--seed", "42"]);
        let second = repository.run(&["verify", "--seeds", "10", "--steps", "200", "--seed", "42"]);

        assert_code(&first, 0);
        assert_code(&second, 0);

        let first = stdout_json(&first);
        let second = stdout_json(&second);

        assert_eq!(first, second);
        assert_eq!(first["status"], json!("verified"));
        assert_eq!(first["verification"]["seeds"].as_array().unwrap().len(), 10);
    }
}

#[test]
fn clean_campaign_saves_summary_and_exits_zero() {
    let repository = TestRepository::new(false);

    let output = repository.run(&[
        "test",
        "--runs",
        "10",
        "--steps",
        "200",
        "--output",
        "artifacts/clean",
    ]);

    assert_code(&output, 0);

    let printed = stdout_json(&output);
    assert_eq!(printed["status"], json!("budget_complete"));
    assert_eq!(printed["runs_started"], json!(10));

    let destination = repository.root.join("artifacts/clean");

    assert!(destination.join("summary.json").is_file());
    assert!(!destination.join("failure.json").exists());

    let summary: Value =
        serde_json::from_slice(&fs::read(destination.join("summary.json")).unwrap()).unwrap();

    assert_eq!(summary["status"], json!("budget_complete"));
    assert_eq!(summary["runs_started"], json!(10));
}

#[test]
fn discovery_replay_and_shrink_preserve_the_original_bundle() {
    let repository = TestRepository::new(true);

    let discovery = repository.run(&[
        "test",
        "--runs",
        "1000",
        "--steps",
        "200",
        "--seed",
        "42",
        "--output",
        "artifacts/original",
    ]);

    assert_code(&discovery, 1);
    assert_eq!(
        stdout_json(&discovery)["status"],
        json!("confirmed_violation")
    );

    let original_bytes = repository.bundle_bytes("original");

    for _ in 0..2 {
        let replay = repository.run(&["replay", "artifacts/original/failure.json"]);

        assert_code(&replay, 1);
        assert_eq!(
            stdout_json(&replay)["report"]["outcome"],
            json!("violation")
        );
    }

    let shrink = repository.run(&[
        "shrink",
        "artifacts/original/failure.json",
        "--attempts",
        "500",
        "--output",
        "artifacts/minimized",
    ]);

    assert_code(&shrink, 0);

    let summary = stdout_json(&shrink);
    assert!(
        summary["minimized_actions"].as_u64().unwrap()
            <= summary["original_actions"].as_u64().unwrap()
    );

    for _ in 0..2 {
        let replay = repository.run(&["replay", "artifacts/minimized/failure.json"]);
        assert_code(&replay, 1);
    }

    assert_eq!(repository.bundle_bytes("original"), original_bytes);

    let repeated = repository.run(&["test", "--output", "artifacts/original"]);

    assert_code(&repeated, 2);
    assert_eq!(repository.bundle_bytes("original"), original_bytes);

    fs::write(
        repository.root.join("src/main.rs"),
        "// deliberately modified source\n",
    )
    .unwrap();

    let dirty_replay = repository.run(&["replay", "artifacts/original/failure.json"]);

    assert_code(&dirty_replay, 2);
    assert!(String::from_utf8_lossy(&dirty_replay.stderr).contains("modified or untracked"));
}

#[test]
fn runner_checks_wrapper_source_snapshot() {
    let repository = TestRepository::new(false);

    let baseline = repository.run(&["verify", "--seeds", "1", "--steps", "1"]);

    assert_code(&baseline, 0);

    let provenance = stdout_json(&baseline)["provenance"].clone();

    let run_with_snapshot = |snapshot: &Value| {
        Command::new(env!("CARGO_BIN_EXE_adversary-fixture"))
            .current_dir(&repository.root)
            .args([
                "--config", "adv.json", "verify", "--seeds", "1", "--steps", "1",
            ])
            .env(
                "ADVERSARY_EXPECTED_SOURCE",
                serde_json::to_string(snapshot).unwrap(),
            )
            .output()
            .unwrap()
    };

    let matching = run_with_snapshot(&provenance);
    assert_code(&matching, 0);
    assert_eq!(stdout_json(&matching)["status"], "verified");

    // Each recorded source identity must be checked independently.
    for field in [
        "target_commit",
        "target_patch_sha256",
        "adapter_sha256",
        "lock_sha256",
    ] {
        let mut changed = provenance.clone();

        let actual = changed[field].as_str().unwrap();
        let replacement = if actual.starts_with('0') { "1" } else { "0" };
        let altered = format!("{replacement}{}", &actual[1..]);

        // Keep the value structurally valid while changing its identity.
        changed[field] = serde_json::json!(altered);

        let rejected = run_with_snapshot(&changed);

        assert_code(&rejected, 2);
        assert!(
            String::from_utf8_lossy(&rejected.stderr)
                .contains("differ from the wrapper build snapshot"),
            "expected source mismatch for {field}; stderr:\n{}",
            String::from_utf8_lossy(&rejected.stderr)
        );
    }

    let malformed = Command::new(env!("CARGO_BIN_EXE_adversary-fixture"))
        .current_dir(&repository.root)
        .args([
            "--config", "adv.json", "verify", "--seeds", "1", "--steps", "1",
        ])
        .env("ADVERSARY_EXPECTED_SOURCE", "not-json")
        .output()
        .unwrap();

    assert_code(&malformed, 2);
    assert!(String::from_utf8_lossy(&malformed.stderr).contains("invalid wrapper source snapshot"));
}
