use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use serde_json::Value;

use adversary_core::host::TemporaryDirectory;

#[path = "../../adversary-core/src/host/test_git.rs"]
mod test_git;

fn test_directory() -> TemporaryDirectory {
    TemporaryDirectory::new("adversary-init-test").unwrap()
}

fn adv_command(root: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_adv"));
    command.current_dir(root);
    command
}

fn adv(root: &Path, arguments: &[&str]) -> Output {
    adv_command(root).args(arguments).output().unwrap()
}

fn initialize(root: &Path) -> Output {
    adv(root, &["init"])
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
        "vendor/adversary-core/Cargo.toml",
        "vendor/adversary-core/Cargo.toml.orig",
        "vendor/adversary-core/build.rs",
        "vendor/adversary-core/src/lib.rs",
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
    let directory = test_directory();

    let first = initialize(directory.path());
    assert_code(&first, 0);
    assert!(first.stderr.is_empty());
    let root = directory.path().canonicalize().unwrap();
    let destination = root.join(".adv");
    assert_eq!(
        String::from_utf8(first.stdout).unwrap(),
        format!(
            "Created {}/\nSetup guide: {}\nAdapter: {}\nAfter setup, run `adv verify` from {}.\n",
            destination.display(),
            destination.join("STARTUP.md").display(),
            destination.join("src/adapter.rs").display(),
            root.display(),
        ),
    );

    let snapshot = scaffold_snapshot(directory.path());

    let config: Value = serde_json::from_slice(&snapshot["adv.json"]).unwrap();

    assert_eq!(config["schema"], 1);
    assert_eq!(config["target_root"], "..");
    assert_eq!(config["lockfile"], "Cargo.lock");
    assert!(
        config["adapter_inputs"]
            .as_array()
            .unwrap()
            .contains(&Value::from("vendor/adversary-core/src/lib.rs"))
    );

    let manifest = String::from_utf8(snapshot["Cargo.toml"].clone()).unwrap();

    assert!(manifest.contains("path = \"vendor/adversary-core\""));
    assert!(manifest.contains("[workspace]"));
    assert!(manifest.contains("publish = false"));
    assert_eq!(
        snapshot["vendor/adversary-core/Cargo.toml.orig"],
        include_bytes!("../../adversary-core/Cargo.toml"),
    );
    assert_eq!(
        snapshot["src/adapter.rs"],
        include_bytes!("../templates/src/adapter.rs"),
    );
    assert_eq!(
        snapshot["rust-toolchain.toml"],
        include_bytes!("../../../rust-toolchain.toml"),
    );
    assert!(
        !destination
            .join("vendor/adversary-core/.cargo_vcs_info.json")
            .exists()
    );

    let second = initialize(directory.path());
    assert_code(&second, 2);

    assert_eq!(scaffold_snapshot(directory.path()), snapshot);

    assert!(String::from_utf8_lossy(&second.stderr).contains(".adv already exists"));
}

#[test]
fn init_accepts_relative_and_absolute_directories() {
    let directory = test_directory();
    for path in ["relative project", "absolute project"] {
        let target = directory.path().join(path);
        fs::create_dir(&target).unwrap();
        let argument = if path.starts_with("relative") {
            path
        } else {
            target.to_str().unwrap()
        };
        assert_code(&adv(directory.path(), &["init", argument]), 0);
    }
    assert_eq!(
        scaffold_snapshot(&directory.path().join("relative project")),
        scaffold_snapshot(&directory.path().join("absolute project")),
    );
    assert!(!directory.path().join(".adv").exists());
}

#[test]
fn init_reports_invalid_paths_and_arguments_without_writing() {
    let directory = test_directory();
    fs::write(directory.path().join("file"), "").unwrap();

    for (arguments, message) in [
        (&["init", "missing"][..], "target directory does not exist"),
        (&["init", "file"][..], "target path must be a directory"),
        (
            &["init", "--core-path", "somewhere"][..],
            "--core-path is no longer needed",
        ),
        (
            &["init", "--core-path"][..],
            "--core-path is no longer needed",
        ),
        (
            &["init", "--config", "config.json"][..],
            "init always creates .adv/adv.json",
        ),
        (
            &["--config", "config.json", "init"][..],
            "init always creates .adv/adv.json",
        ),
        (&["init", "--unknown"][..], "Usage: adv init [PATH]"),
        (&["init", "first", "second"][..], "Usage: adv init [PATH]"),
    ] {
        let output = adv(directory.path(), arguments);
        assert_code(&output, 2);
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(message), "{arguments:?}: {stderr}");
    }

    let help = adv(directory.path(), &["init", "--help"]);
    assert_code(&help, 0);
    let help = String::from_utf8(help.stdout).unwrap();
    assert!(help.contains("Usage: adv init [PATH]"));
    assert!(!help.contains("--config"));
    assert!(!help.contains("--core-path"));
    assert!(!directory.path().join(".adv").exists());
}

#[test]
fn concurrent_init_publishes_one_complete_scaffold() {
    let directory = test_directory();
    let start_init = || {
        use std::process::Stdio;

        adv_command(directory.path())
            .arg("init")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let first = start_init();
    let second = start_init();
    let one = first.wait_with_output().unwrap();
    let two = second.wait_with_output().unwrap();
    let (success, failure) = if one.status.success() {
        (one, two)
    } else {
        (two, one)
    };
    assert_code(&success, 0);
    assert_code(&failure, 2);
    assert!(String::from_utf8_lossy(&failure.stderr).contains(".adv already exists"));
    scaffold_snapshot(directory.path());
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
}

#[test]
fn init_preserves_existing_destination_entries() {
    let directory = test_directory();
    let destination = directory.path().join(".adv");
    fs::write(&destination, b"existing file").unwrap();
    let output = initialize(directory.path());
    assert_code(&output, 2);
    assert!(String::from_utf8_lossy(&output.stderr).contains(".adv already exists"));
    assert_eq!(fs::read(&destination).unwrap(), b"existing file");

    #[cfg(unix)]
    {
        fs::remove_file(&destination).unwrap();
        std::os::unix::fs::symlink("missing", &destination).unwrap();
        let output = initialize(directory.path());
        assert_code(&output, 2);
        assert!(String::from_utf8_lossy(&output.stderr).contains(".adv already exists"));
        assert_eq!(fs::read_link(&destination).unwrap(), Path::new("missing"));
    }
}

#[test]
fn runner_config_can_be_supplied_in_either_position() {
    let directory = test_directory();
    for arguments in [
        ["verify", "--config", "custom.json"],
        ["--config", "custom.json", "verify"],
    ] {
        let output = adv(directory.path(), &arguments);
        assert_code(&output, 2);
        assert!(
            String::from_utf8_lossy(&output.stderr)
                .contains("cannot locate configuration custom.json")
        );
    }

    let help = adv(directory.path(), &["verify", "--help"]);
    assert_code(&help, 0);
    assert!(String::from_utf8_lossy(&help.stdout).contains("--config <CONFIG>"));
}

#[test]
fn generated_runner_builds_and_reports_unimplemented_adapter() {
    let directory = test_directory();

    assert_code(&initialize(directory.path()), 0);

    // Use the dependency versions already resolved by this workspace.
    // Cargo may need to adapt the package entries for the standalone runner.
    let workspace_lock = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.lock");

    fs::copy(workspace_lock, directory.path().join(".adv/Cargo.lock")).unwrap();

    let preparation = Command::new("cargo")
        .current_dir(directory.path())
        .args(["check", "--manifest-path", ".adv/Cargo.toml", "--offline"])
        .output()
        .unwrap();

    assert_code(&preparation, 0);

    let build = Command::new("cargo")
        .current_dir(directory.path())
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
        directory.path().join("rust-toolchain.toml"),
        "[toolchain]\nchannel = \"0.0.0-unavailable\"\n",
    )
    .unwrap();

    // Provenance requires a clean committed repository.
    let git = |arguments: &[&str]| {
        let output = Command::new("git")
            .current_dir(directory.path())
            .args(arguments)
            .output()
            .unwrap();

        assert_code(&output, 0);
    };

    git(&["init", "--template="]);
    git(&["add", "."]);
    test_git::commit(directory.path(), "Generated adapter scaffold");

    let output = adv_command(directory.path())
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
    let directory = test_directory();

    assert_code(&initialize(directory.path()), 0);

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

    fs::write(directory.path().join(".adv/src/adapter.rs"), adapter).unwrap();

    let workspace_lock = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.lock");

    fs::copy(workspace_lock, directory.path().join(".adv/Cargo.lock")).unwrap();

    let build = Command::new("cargo")
        .current_dir(directory.path())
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

    fs::create_dir_all(directory.path().join(".adv/artifacts")).unwrap();

    let git = |arguments: &[&str]| {
        let output = Command::new("git")
            .current_dir(directory.path())
            .args(arguments)
            .output()
            .unwrap();

        assert_code(&output, 0);
    };

    git(&["init", "--template="]);
    git(&["add", "."]);
    test_git::commit(directory.path(), "Diagnostic test adapter");

    let output = adv(
        directory.path(),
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

    let destination = directory.path().join(".adv/artifacts/inconclusive");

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
        .current_dir(directory.path())
        .args(["status", "--porcelain=v1", "--untracked-files=all"])
        .output()
        .unwrap();

    assert_code(&status, 0);
    assert!(status.stdout.is_empty());
}
