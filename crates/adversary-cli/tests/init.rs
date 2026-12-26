use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use serde_json::Value;

use adversary_cli::{
    capabilities::{RunnerCapabilities, inspect_runner},
    catalog::load_catalog,
    project::{AdapterName, Project, RunnerSelection},
};
use adversary_host::TemporaryDirectory;

#[path = "../../adversary-host/src/host/test_git.rs"]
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
        "properties.json",
        "rust-toolchain.toml",
        ".gitignore",
        "src/main.rs",
        "src/adapter.rs",
        "STARTUP.md",
        "ADAPTER_REPORT.md",
        "vendor/adversary-core/Cargo.toml",
        "vendor/adversary-core/Cargo.toml.orig",
        "vendor/adversary-host/build.rs",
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
    let inputs = config["adapter_inputs"].as_array().unwrap();
    for input in [
        "vendor/adversary-core/src/lib.rs",
        "vendor/adversary-host/src/lib.rs",
        "vendor/adversary-cli/src/runner.rs",
        "properties.json",
    ] {
        assert!(inputs.contains(&Value::from(input)), "missing {input}");
    }

    let manifest = String::from_utf8(snapshot["Cargo.toml"].clone()).unwrap();

    assert!(manifest.contains("path = \"vendor/adversary-core\""));
    assert!(manifest.contains("[workspace]"));
    assert!(manifest.contains("publish = false"));
    let runner = RunnerSelection::Config(destination.join("adv.json"))
        .resolve(directory.path())
        .unwrap();
    let catalog = load_catalog(&runner).unwrap().unwrap();
    assert_eq!(catalog.schema, 1);
    assert!(catalog.properties.is_empty());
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
        &["verify", "--config", "custom.json"][..],
        &["--config", "custom.json", "verify"],
        &[
            "--config",
            "ignored.json",
            "verify",
            "--config",
            "custom.json",
        ],
    ] {
        let output = adv(directory.path(), arguments);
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
fn direct_runner_selection_rejects_bad_inputs_before_building() {
    let directory = test_directory();
    let root = directory.path();
    assert_code(&initialize(root), 0);
    assert_code(
        &Command::new("git")
            .current_dir(root)
            .arg("init")
            .output()
            .unwrap(),
        0,
    );
    let nested = root.join("nested");
    fs::create_dir(&nested).unwrap();

    // The scaffold has no lockfile and has not been committed. These errors
    // must surface before wrapper provenance or Cargo can fail.
    for (arguments, message) in [
        (&["verify", "--adapter", "default"][..], "omit --adapter"),
        (&["verify", "--adapter", "sessions"][..], "is reserved"),
        (
            &["verify", "--adapter", "../storage"][..],
            "invalid adapter name",
        ),
        (
            &["verify", "--adapter", "storage"][..],
            "cannot locate configuration",
        ),
        (
            &["--config", "custom.json", "verify", "--adapter", "storage"][..],
            "--adapter and --config cannot be used together",
        ),
        (
            &["verify", "--config", "custom.json", "--adapter", "storage"][..],
            "--adapter and --config cannot be used together",
        ),
        (
            &["verify", "--seeds", "10000", "--steps", "1000"][..],
            "verification total step budget exceeded",
        ),
    ] {
        let output = adv(&nested, arguments);
        assert_code(&output, 2);
        assert!(output.stdout.is_empty());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(message),
            "expected {message:?} in {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn adapter_add_requires_shared_setup_and_a_valid_name() {
    let directory = test_directory();
    let root = directory.path();
    assert_code(
        &Command::new("git")
            .current_dir(root)
            .arg("init")
            .output()
            .unwrap(),
        0,
    );
    for (arguments, message) in [
        (&["adapter", "add", "storage"][..], "Run `adv init`"),
        (
            &["adapter", "add", "../storage"][..],
            "invalid adapter name",
        ),
        (&["adapter", "add", "default"][..], "is reserved"),
        (
            &["--config", "custom.json", "adapter", "add", "storage"][..],
            "without --config",
        ),
    ] {
        let output = adv(root, arguments);
        assert_code(&output, 2);
        assert!(String::from_utf8_lossy(&output.stderr).contains(message));
        assert!(!root.join(".adv").exists());
    }
}

#[test]
fn adapter_add_is_atomic_and_builds_with_shared_setup() {
    let directory = test_directory();
    let root = directory.path().join("target with spaces");
    let nested = root.join("source directory");
    fs::create_dir_all(&nested).unwrap();
    fs::write(nested.join("README.md"), b"tracked invocation directory\n").unwrap();
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert_code(&output, 0);
        output
    };
    git(&["init", "--template="]);
    assert_code(&initialize(&root), 0);
    let shared = root.join(".adv");
    // A previously initialized project only ignores its own target directory.
    fs::write(shared.join(".gitignore"), b"/target/\n/artifacts/\n").unwrap();
    fs::write(
        shared.join("src/adapter.rs"),
        b"compile_error!(\"This default runner is unfinished.\");\n",
    )
    .unwrap();

    fs::write(shared.join("vendor/unrelated.txt"), "not an engine input").unwrap();
    assert_atomic_add(directory.path(), &shared, &nested);
    assert_storage_scaffold(&root, &shared, &nested);
    git(&["add", "."]);
    test_git::commit(&root, "Track the default and named scaffolds");
    let verification = adv(&nested, &["verify", "--adapter", "storage"]);
    assert_code(&verification, 2);
    assert!(String::from_utf8_lossy(&verification.stderr).contains("adapter not implemented"));
    let campaign = adv(
        &nested,
        &[
            "test",
            "--adapter",
            "storage",
            "--runs",
            "1",
            "--steps",
            "1",
        ],
    );
    assert_code(&campaign, 2);
    let report: Value = serde_json::from_slice(&campaign.stdout).unwrap();
    assert_eq!(report["status"], "infra_error");
    let output = Path::new(report["output"].as_str().unwrap());
    assert_eq!(
        output.parent().unwrap().canonicalize().unwrap(),
        shared.join("artifacts/storage").canonicalize().unwrap(),
    );
    assert!(output.join("summary.json").is_file());
    assert!(
        git(&["status", "--porcelain=v1", "--untracked-files=all"])
            .stdout
            .is_empty()
    );
}

fn assert_atomic_add(cache_root: &Path, shared: &Path, nested: &Path) {
    use std::process::Stdio;

    let adapters = shared.join("adapters");
    let named = adapters.join("storage");
    let default_lock = shared.join("Cargo.lock");
    assert!(!default_lock.exists());

    let cold_cache = adv_command(nested)
        .env("CARGO_HOME", cache_root.join("empty cargo cache"))
        .args(["adapter", "add", "storage"])
        .output()
        .unwrap();
    assert_code(&cold_cache, 2);
    let error = String::from_utf8_lossy(&cold_cache.stderr);
    assert!(error.contains("could not generate Cargo.lock offline"));
    assert!(error.contains("cargo fetch"));
    assert!(!named.exists());
    assert_eq!(fs::read_dir(&adapters).unwrap().count(), 0);

    let start = || {
        adv_command(nested)
            .args(["adapter", "add", "storage"])
            .stderr(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let one = start();
    let two = start();
    let one = one.wait_with_output().unwrap();
    let two = two.wait_with_output().unwrap();
    let (success, collision) = if one.status.success() {
        (one, two)
    } else {
        (two, one)
    };
    assert_code(&success, 0);
    assert_code(&collision, 2);
    assert!(String::from_utf8_lossy(&collision.stderr).contains("storage already exists"));
    let success = String::from_utf8_lossy(&success.stdout);
    assert!(success.contains(&named.display().to_string()));
    assert!(success.contains("src/adapter.rs"));
    assert!(success.contains("adv verify --adapter storage"));
    assert_eq!(fs::read_dir(&adapters).unwrap().count(), 1);
    assert!(!default_lock.exists());
    assert!(!named.join("vendor").exists());
    assert!(!named.join("rust-toolchain.toml").exists());
}
fn assert_storage_scaffold(root: &Path, shared: &Path, nested: &Path) {
    let named = shared.join("adapters/storage");
    let files = [
        "Cargo.lock",
        "Cargo.toml",
        "adv.json",
        "ADAPTER_REPORT.md",
        ".gitignore",
        "src/main.rs",
        "src/adapter.rs",
        "properties.json",
    ];
    let snapshot = || files.map(|file| fs::read(named.join(file)).unwrap());
    let original = snapshot();
    assert!(!original[0].is_empty());
    let config: Value = serde_json::from_slice(&original[2]).unwrap();
    assert_eq!(config["artifacts_dir"], "../../artifacts/storage");
    let inputs = config["adapter_inputs"].as_array().unwrap();
    for input in [
        "adapters/storage/Cargo.toml",
        "adapters/storage/adv.json",
        "adapters/storage/properties.json",
        "adapters/storage/src/main.rs",
        "adapters/storage/src/adapter.rs",
        "rust-toolchain.toml",
        "vendor/adversary-core/Cargo.toml",
        "vendor/adversary-core/src/lib.rs",
    ] {
        assert!(inputs.contains(&Value::from(input)), "missing {input}");
    }
    let default: Value =
        serde_json::from_slice(&fs::read(shared.join("adv.json")).unwrap()).unwrap();
    let vendor_inputs = |config: &Value| {
        config["adapter_inputs"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .filter(|path| path.starts_with("vendor/"))
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(vendor_inputs(&config), vendor_inputs(&default));
    let runner = RunnerSelection::Named(AdapterName::parse("storage".into()).unwrap())
        .resolve(nested)
        .unwrap();
    assert!(
        load_catalog(&runner)
            .unwrap()
            .unwrap()
            .properties
            .is_empty()
    );
    let retry = adv(root, &["adapter", "add", "storage"]);
    assert_code(&retry, 2);
    assert!(String::from_utf8_lossy(&retry.stderr).contains("storage already exists"));
    assert_eq!(snapshot(), original);
}

#[test]
fn generated_runner_builds_and_reports_unimplemented_adapter() {
    let directory = test_directory();

    assert_code(&initialize(directory.path()), 0);
    // Recreate the catalog-free layout emitted by older CLI versions.
    let config = directory.path().join(".adv/adv.json");
    let mut legacy: Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
    legacy["adapter_inputs"]
        .as_array_mut()
        .unwrap()
        .retain(|entry| entry != "properties.json");
    fs::write(&config, serde_json::to_vec_pretty(&legacy).unwrap()).unwrap();
    fs::remove_file(directory.path().join(".adv/properties.json")).unwrap();
    let runner = RunnerSelection::Config(config)
        .resolve(directory.path())
        .unwrap();
    assert!(load_catalog(&runner).unwrap().is_none());

    build_legacy_runner(directory.path());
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

    let inspected = inspect_runner(&runner).unwrap();
    assert_eq!(
        inspected.capabilities(),
        &RunnerCapabilities::Described(adversary_core::description::RunnerDescription::current())
    );

    let output = adv_command(&directory.path().join(".adv/src"))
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

fn build_legacy_runner(root: &Path) {
    // Use the dependency versions already resolved by this workspace.
    // Cargo may need to adapt the package entries for the standalone runner.
    let workspace_lock = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.lock");

    fs::copy(workspace_lock, root.join(".adv/Cargo.lock")).unwrap();

    let preparation = Command::new("cargo")
        .current_dir(root)
        .args(["check", "--manifest-path", ".adv/Cargo.toml", "--offline"])
        .output()
        .unwrap();

    assert_code(&preparation, 0);

    let build = Command::new("cargo")
        .current_dir(root)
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
}
#[test]
fn wrapper_preserves_diagnostics_and_routes_named_runner_from_subfolder() {
    let directory = test_directory();

    assert_code(&initialize(directory.path()), 0);

    install_diagnostic_adapter(directory.path());
    build_diagnostic_runner(directory.path());
    fs::create_dir_all(directory.path().join(".adv/artifacts")).unwrap();
    let adapter_dir = directory.path().join(".adv/adapters");
    fs::create_dir_all(adapter_dir.join("storage")).unwrap();
    fs::create_dir_all(adapter_dir.join("broken")).unwrap();
    fs::write(adapter_dir.join("broken/adv.json"), b"{").unwrap();
    let default_config = fs::read(directory.path().join(".adv/adv.json")).unwrap();
    let mut named_config: Value = serde_json::from_slice(&default_config).unwrap();
    named_config["target_root"] = "../../../".into();
    named_config["runner_manifest"] = "../../Cargo.toml".into();
    named_config["adapter_root"] = "../..".into();
    named_config["lockfile"] = "../../Cargo.lock".into();
    named_config["artifacts_dir"] = "../../artifacts/storage".into();
    named_config["target_config"] = serde_json::json!({"stable": true});
    named_config["adapter_inputs"]
        .as_array_mut()
        .unwrap()
        .push("adapters/storage/adv.json".into());
    fs::write(
        adapter_dir.join("storage/adv.json"),
        serde_json::to_vec(&named_config).unwrap(),
    )
    .unwrap();
    let nested = directory.path().join("nested dir");
    fs::create_dir(&nested).unwrap();
    fs::write(nested.join("README.md"), "A tracked invocation directory.").unwrap();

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

    assert_inconclusive_diagnostic(directory.path());
    assert_named_verification(&nested, &adapter_dir);
    assert_named_reproduction(&nested);
    // Generated artifacts must not dirty the target checkout.
    let status = Command::new("git")
        .current_dir(directory.path())
        .args(["status", "--porcelain=v1", "--untracked-files=all"])
        .output()
        .unwrap();

    assert_code(&status, 0);
    assert!(status.stdout.is_empty());
}

fn build_diagnostic_runner(root: &Path) {
    let workspace_lock = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.lock");

    fs::copy(workspace_lock, root.join(".adv/Cargo.lock")).unwrap();

    let build = Command::new("cargo")
        .current_dir(root)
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
}

fn install_diagnostic_adapter(root: &Path) {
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

    fn new(_seed: u64, config: &Value) -> Result<Self, AdapterError> {
        Ok(Self {
            instance: if config["stable"] == true {
                0
            } else {
                NEXT_INSTANCE.fetch_add(1, Ordering::Relaxed)
            },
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

    fs::write(root.join(".adv/src/adapter.rs"), adapter).unwrap();
}

fn assert_inconclusive_diagnostic(root: &Path) {
    let output = adv(
        root,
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
    assert_eq!(printed["output"], ".adv/artifacts/inconclusive");

    let destination = root.join(".adv/artifacts/inconclusive");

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
}

fn assert_named_verification(nested: &Path, adapter_dir: &Path) {
    let runners = Project::discover(nested).unwrap().runners().unwrap();
    let [default, broken, storage] = runners.as_slice() else {
        panic!("expected the default and both named runners");
    };
    assert_eq!(default.selection, RunnerSelection::Default);
    assert!(default.runner.is_ok());
    assert!(
        broken
            .runner
            .as_ref()
            .unwrap_err()
            .message
            .contains("broken")
    );
    assert!(storage.runner.is_ok());

    let verify = [
        "verify",
        "--adapter",
        "storage",
        "--seeds",
        "1",
        "--steps",
        "1",
        "--seed",
        "18446744073709551615",
    ];
    let first = adv(nested, &verify);
    let second = adv(nested, &verify);
    assert_code(&first, 0);
    assert_code(&second, 0);
    assert_eq!(first.stdout, second.stdout);
    let report: Value = serde_json::from_slice(&first.stdout).unwrap();
    assert_eq!(report["config"]["master_seed"], u64::MAX);
    assert_eq!(report["target_config"]["stable"], true);

    let outside = test_directory();
    let config = adapter_dir.join("storage/adv.json");
    let explicit = adv_command(outside.path())
        .args(["--config", "ignored.json", "verify", "--config"])
        .arg(config)
        .args([
            "--seeds",
            "1",
            "--steps",
            "1",
            "--seed",
            "18446744073709551615",
        ])
        .output()
        .unwrap();
    assert_code(&explicit, 0);
    assert_eq!(first.stdout, explicit.stdout);
}

fn assert_named_reproduction(nested: &Path) {
    let original = "../.adv/artifacts/named failure";
    let output = adv(
        nested,
        &[
            "test",
            "--adapter",
            "storage",
            "--runs",
            "1",
            "--steps",
            "1",
            "--output",
            original,
        ],
    );
    assert_code(&output, 1);
    let original_bundle = adversary_host::load_failure_bundle(&nested.join(original)).unwrap();
    assert!(original_bundle.failure.actions.is_empty());
    let minimized = "../.adv/artifacts/minimized named failure";
    let shrink = adv(
        nested,
        &[
            "shrink",
            "../.adv/artifacts/named failure/failure.json",
            "--adapter",
            "storage",
            "--attempts",
            "1",
            "--output",
            minimized,
        ],
    );
    assert_code(&shrink, 0);
    for failure in [
        "../.adv/artifacts/named failure/failure.json",
        "../.adv/artifacts/minimized named failure/failure.json",
    ] {
        let replay = adv(nested, &["replay", "--adapter", "storage", failure]);
        assert_code(&replay, 1);
        let replay: Value = serde_json::from_slice(&replay.stdout).unwrap();
        assert_eq!(replay["report"]["outcome"], "violation");
        assert_eq!(replay["report"]["violation"]["id"], "test_property");
        let trace: adversary_core::Trace =
            serde_json::from_value(replay["report"]["trace"].clone()).unwrap();
        assert_eq!(
            trace.sha256().unwrap(),
            original_bundle.trace.sha256().unwrap()
        );
    }

    let retry = adv(
        nested,
        &["test", "--adapter", "storage", "--output", original],
    );
    assert_code(&retry, 2);
    assert!(String::from_utf8_lossy(&retry.stderr).contains("output directory already exists"));
    assert_eq!(
        adversary_host::load_failure_bundle(&nested.join(original))
            .unwrap()
            .failure,
        original_bundle.failure,
    );
}

#[test]
fn discovery_keeps_default_first_and_sorts_only_valid_directories() {
    let directory = test_directory();
    let root = directory.path();
    let status = Command::new("git")
        .current_dir(root)
        .args(["init", "--quiet", "--template="])
        .status()
        .unwrap();
    assert!(status.success());
    let project = Project::discover(root).unwrap();
    let initial = project.runners().unwrap();
    assert_eq!(initial.len(), 1);
    assert_eq!(initial[0].selection, RunnerSelection::Default);

    let adapters = root.join(".adv/adapters");
    fs::create_dir_all(&adapters).unwrap();
    for name in ["zulu", "sessions", "Invalid", "default", "alpha"] {
        fs::create_dir(adapters.join(name)).unwrap();
    }
    fs::write(adapters.join("file"), b"").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("alpha", adapters.join("link")).unwrap();

    let selections = project
        .runners()
        .unwrap()
        .into_iter()
        .map(|entry| entry.selection)
        .collect::<Vec<_>>();
    assert_eq!(
        selections,
        [
            RunnerSelection::Default,
            RunnerSelection::Named(AdapterName::parse("alpha".into()).unwrap()),
            RunnerSelection::Named(AdapterName::parse("zulu".into()).unwrap()),
        ]
    );
}
