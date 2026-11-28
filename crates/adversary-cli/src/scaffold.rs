use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::Path,
};

use adversary_core::{AdapterError, RunnerConfig};
use serde_json::json;

const MANIFEST: &str = include_str!("../templates/Cargo.toml");
const MAIN: &str = include_str!("../templates/main.rs");
const ADAPTER: &str = include_str!("../templates/adapter.rs");
const STARTUP: &str = include_str!("../templates/STARTUP.md");
const REPORT: &str = include_str!("../templates/ADAPTER_REPORT.md");

const TOOLCHAIN: &str = r#"[toolchain]
channel = "1.100.0"
profile = "minimal"
components = ["rustfmt", "clippy"]
"#;

pub fn init(target_root: &Path, core_path: &Path) -> Result<(), AdapterError> {
    let target_root =
        fs::canonicalize(target_root).map_err(|error| AdapterError::new(error.to_string()))?;

    if !target_root.is_dir() {
        return Err(AdapterError::new("target root must be a directory"));
    }

    let core_path = fs::canonicalize(core_path).map_err(|error| {
        AdapterError::new(format!("cannot locate adversary-core directory: {error}"))
    })?;

    if !core_path.join("Cargo.toml").is_file() || !core_path.join("src/lib.rs").is_file() {
        return Err(AdapterError::new(
            "--core-path must point to the adversary-core crate directory",
        ));
    }

    let core_path_text = core_path
        .to_str()
        .ok_or_else(|| AdapterError::new("core dependency path must be valid UTF-8"))?;

    // JSON string quoting also provides a TOML basic string for this path.
    // In particular, quotes and Windows backslashes must be escaped.
    let quoted_path = serde_json::to_string(core_path_text)
        .map_err(|error| AdapterError::new(error.to_string()))?;

    if MANIFEST.matches("{{CORE_PATH}}").count() != 1 {
        return Err(AdapterError::new(
            "manifest template must contain exactly one core-path placeholder",
        ));
    }

    let manifest = MANIFEST.replace("{{CORE_PATH}}", &quoted_path);

    let config = RunnerConfig {
        schema: 1,
        target_root: "..".into(),
        runner_manifest: "Cargo.toml".into(),
        adapter_root: ".".into(),
        adapter_inputs: vec![
            "Cargo.toml".into(),
            "adv.json".into(),
            "rust-toolchain.toml".into(),
            "src/main.rs".into(),
            "src/adapter.rs".into(),
        ],
        lockfile: "Cargo.lock".into(),
        artifacts_dir: "artifacts".into(),
        target_config: json!({}),
    };

    config.validate()?;

    let config_bytes =
        serde_json::to_vec_pretty(&config).map_err(|error| AdapterError::new(error.to_string()))?;

    let destination = target_root.join(".adv");

    // Exclusive creation also rejects an existing empty directory.
    fs::create_dir(&destination).map_err(|error| {
        AdapterError::new(format!(
            "cannot create {}: {error}; existing scaffolds are never overwritten",
            destination.display()
        ))
    })?;

    fs::create_dir(destination.join("src"))
        .map_err(|error| AdapterError::new(error.to_string()))?;

    write_new(&destination.join("Cargo.toml"), manifest.as_bytes())?;
    write_new(&destination.join("src/main.rs"), MAIN.as_bytes())?;
    write_new(&destination.join("src/adapter.rs"), ADAPTER.as_bytes())?;
    write_new(&destination.join("STARTUP.md"), STARTUP.as_bytes())?;
    write_new(&destination.join("ADAPTER_REPORT.md"), REPORT.as_bytes())?;
    write_new(
        &destination.join("rust-toolchain.toml"),
        TOOLCHAIN.as_bytes(),
    )?;
    write_new(&destination.join(".gitignore"), b"/target/\n/artifacts/\n")?;

    write_new(&destination.join("adv.json"), &config_bytes)?;

    Ok(())
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<(), AdapterError> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| AdapterError::new(format!("create {}: {error}", path.display())))?;

    file.write_all(bytes)
        .map_err(|error| AdapterError::new(format!("write {}: {error}", path.display())))
}
