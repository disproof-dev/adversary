use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};

use serde_json::Value;

static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        loop {
            let sequence = NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "adversary init test {} {sequence}",
                std::process::id()
            ));

            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    continue;
                }
                Err(error) => panic!("create test directory: {error}"),
            }
        }
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn core_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../adversary-core")
        .canonicalize()
        .unwrap()
}

fn adv(root: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_adv"))
        .current_dir(root)
        .args(arguments)
        .output()
        .unwrap()
}

fn initialize(root: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_adv"))
        .current_dir(root)
        .arg("init")
        .arg("--core-path")
        .arg(core_path())
        .output()
        .unwrap()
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

fn scaffold_snapshot(root: &Path) -> BTreeMap<String, Vec<u8>> {
    [
        "Cargo.toml",
        "adv.json",
        "rust-toolchain.toml",
        ".gitignore",
        "src/main.rs",
        "src/adapter.rs",
        "STARTUP.md",
        "ADAPTER_REPORT.md",
    ]
    .into_iter()
    .map(|name| {
        (
            name.to_owned(),
            fs::read(root.join(".adv").join(name)).unwrap(),
        )
    })
    .collect()
}

#[test]
fn init_creates_scaffold_and_refuses_to_overwrite_it() {
    let directory = TestDirectory::new();

    let first = initialize(&directory.0);
    assert_code(&first, 0);

    let snapshot = scaffold_snapshot(&directory.0);

    let config: Value = serde_json::from_slice(&snapshot["adv.json"]).unwrap();

    assert_eq!(config["schema"], 1);
    assert_eq!(config["target_root"], "..");
    assert_eq!(config["lockfile"], "Cargo.lock");

    let manifest = String::from_utf8(snapshot["Cargo.toml"].clone()).unwrap();

    assert!(!manifest.contains("{{CORE_PATH}}"));
    assert!(manifest.contains("[workspace]"));
    assert!(manifest.contains("publish = false"));

    let second = initialize(&directory.0);
    assert_code(&second, 2);

    assert_eq!(scaffold_snapshot(&directory.0), snapshot);

    assert!(String::from_utf8_lossy(&second.stderr).contains("never overwritten"));
}

#[test]
fn invalid_core_path_does_not_create_a_scaffold() {
    let directory = TestDirectory::new();

    let output = adv(&directory.0, &["init", "--core-path", "missing-core"]);

    assert_code(&output, 2);
    assert!(!directory.0.join(".adv").exists());
}

#[test]
fn generated_runner_builds_and_reports_unimplemented_adapter() {
    let directory = TestDirectory::new();

    assert_code(&initialize(&directory.0), 0);

    // Use the dependency versions already resolved by this workspace.
    // Cargo may need to adapt the package entries for the standalone runner.
    let workspace_lock = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.lock");

    fs::copy(workspace_lock, directory.0.join(".adv/Cargo.lock")).unwrap();

    let preparation = Command::new("cargo")
        .current_dir(&directory.0)
        .args(["check", "--manifest-path", ".adv/Cargo.toml", "--offline"])
        .output()
        .unwrap();

    assert_code(&preparation, 0);

    let build = Command::new("cargo")
        .current_dir(&directory.0)
        .args([
            "build",
            "--manifest-path",
            ".adv/Cargo.toml",
            "--release",
            "--offline",
            "--locked",
        ])
        .output()
        .unwrap();

    assert_code(&build, 0);

    // A historical checkout may pin an unavailable toolchain. The nested
    // adapter pin must control the wrapper's Cargo invocation.
    fs::write(
        directory.0.join("rust-toolchain.toml"),
        "[toolchain]\nchannel = \"0.0.0-unavailable\"\n",
    )
    .unwrap();

    // Provenance requires a clean committed repository.
    let git = |arguments: &[&str]| {
        let output = Command::new("git")
            .current_dir(&directory.0)
            .args(arguments)
            .output()
            .unwrap();

        assert_code(&output, 0);
    };

    git(&["init", "--template="]);
    git(&["add", "."]);
    git(&[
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
        "Generated adapter scaffold",
    ]);

    let output = Command::new(env!("CARGO_BIN_EXE_adv"))
        .current_dir(&directory.0)
        .env_remove("RUSTUP_TOOLCHAIN")
        .arg("verify")
        .output()
        .unwrap();

    assert_code(&output, 2);
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("adapter not implemented"),
        "stderr:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn failed_confirmation_saves_inconclusive_diagnostics() {
    let directory = TestDirectory::new();

    assert_code(&initialize(&directory.0), 0);

    // Deliberately nondeterministic adapter, confined to this temporary
    // project. Each initialization produces different observed evidence.
    let adapter = r#"
use std::sync::atomic::{AtomicU64, Ordering};

use adversary_core::{Adapter, AdapterError, Violation};
use serde_json::{Value, json};

static NEXT_INSTANCE: AtomicU64 = AtomicU64::new(0);

pub struct Target {
    instance: u64,
}

impl Adapter for Target {
    type Action = Value;

    fn new(_seed: u64, _config: &Value) -> Result<Self, AdapterError> {
        Ok(Self {
            instance: NEXT_INSTANCE.fetch_add(1, Ordering::Relaxed),
        })
    }

    fn enabled(&self) -> Vec<Self::Action> {
        vec![]
    }

    fn step(&mut self, _action: &Self::Action) -> Result<(), AdapterError> {
        Err(AdapterError::new("no actions are enabled"))
    }

    fn observe(&self) -> Value {
        json!({"instance": self.instance})
    }

    fn check(&self) -> Result<(), Violation> {
        Err(Violation {
            id: "test_property".into(),
            class: "test_failure".into(),
            message: "deliberately changing evidence".into(),
            evidence: self.observe(),
        })
    }
}
"#;

    fs::write(directory.0.join(".adv/src/adapter.rs"), adapter).unwrap();

    let workspace_lock = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.lock");

    fs::copy(workspace_lock, directory.0.join(".adv/Cargo.lock")).unwrap();

    let build = Command::new("cargo")
        .current_dir(&directory.0)
        .args([
            "build",
            "--manifest-path",
            ".adv/Cargo.toml",
            "--release",
            "--offline",
        ])
        .output()
        .unwrap();

    assert_code(&build, 0);

    fs::create_dir_all(directory.0.join(".adv/artifacts")).unwrap();

    let git = |arguments: &[&str]| {
        let output = Command::new("git")
            .current_dir(&directory.0)
            .args(arguments)
            .output()
            .unwrap();

        assert_code(&output, 0);
    };

    git(&["init", "--template="]);
    git(&["add", "."]);
    git(&[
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
        "Diagnostic test adapter",
    ]);

    let output = adv(
        &directory.0,
        &[
            "test",
            "--runs",
            "1",
            "--steps",
            "1",
            "--output",
            ".adv/artifacts/inconclusive",
        ],
    );

    assert_code(&output, 2);

    let printed: Value = serde_json::from_slice(&output.stdout).unwrap();

    assert_eq!(printed["status"], "inconclusive");
    assert_eq!(printed["confirmed"], false);

    let destination = directory.0.join(".adv/artifacts/inconclusive");

    assert!(destination.join("summary.json").is_file());
    assert!(!destination.join("failure.json").exists());

    let saved: Value =
        serde_json::from_slice(&fs::read(destination.join("summary.json")).unwrap()).unwrap();

    assert_eq!(saved["status"], "inconclusive");
    assert_eq!(saved["confirmed"], false);
    assert!(
        saved["reason"]
            .as_str()
            .unwrap()
            .contains("failed replay confirmation")
    );

    let discovery = &saved["campaign"]["failing_run"];
    assert_eq!(discovery["outcome"], "violation");
    assert_eq!(discovery["violation"]["id"], "test_property");

    let confirmations = saved["confirmation_reports"].as_array().unwrap();

    assert_eq!(confirmations.len(), 1);
    assert_eq!(confirmations[0]["outcome"], "nondeterministic");

    assert_ne!(
        discovery["trace"]["initial"],
        confirmations[0]["trace"]["initial"]
    );
    assert_ne!(
        discovery["violation"]["evidence"],
        confirmations[0]["violation"]["evidence"]
    );

    // Generated artifacts must not dirty the target checkout.
    let status = Command::new("git")
        .current_dir(&directory.0)
        .args(["status", "--porcelain=v1", "--untracked-files=all"])
        .output()
        .unwrap();

    assert_code(&status, 0);
    assert!(status.stdout.is_empty());
}
