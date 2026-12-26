use std::path::PathBuf;

use crate::project::{AdapterName, Project};
use adversary_core::AdapterError;
use adversary_host::{RunnerConfig, config::CONFIG_SCHEMA, workspace::scaffold};

const DEFAULT_MANIFEST: &str = include_str!("../templates/Cargo.toml");

/// Creates one runner using the shared setup in an initialized Git project.
pub fn add_adapter(project: &Project, name: &AdapterName) -> Result<PathBuf, AdapterError> {
    let shared = project.root().join(".adv");
    scaffold::publish(&shared, name, |inputs| runner_files(name, inputs))
}

fn runner_files(
    name: &AdapterName,
    mut adapter_inputs: Vec<String>,
) -> Result<scaffold::RunnerFiles, AdapterError> {
    let (manifest, main) = runner_templates(&adapter_inputs)?;
    adapter_inputs.push("rust-toolchain.toml".into());
    for file in [
        "Cargo.toml",
        "adv.json",
        "properties.json",
        "src/main.rs",
        "src/adapter.rs",
    ] {
        adapter_inputs.push(format!("adapters/{}/{file}", name.as_str()));
    }
    adapter_inputs.sort_unstable();
    let config = RunnerConfig {
        schema: CONFIG_SCHEMA,
        target_root: "../../..".into(),
        runner_manifest: "Cargo.toml".into(),
        adapter_root: "../..".into(),
        adapter_inputs,
        lockfile: "Cargo.lock".into(),
        artifacts_dir: format!("../../artifacts/{}", name.as_str()).into(),
        target_config: serde_json::json!({}),
    };
    let config = serde_json::to_vec_pretty(&config)
        .map_err(|error| AdapterError::new(format!("cannot encode runner config: {error}")))?;
    Ok(scaffold::RunnerFiles {
        manifest,
        main,
        config,
        adapter: include_bytes!("../templates/src/adapter.rs"),
        report: include_bytes!("../templates/ADAPTER_REPORT.md"),
        catalog: include_bytes!("../templates/properties.json"),
    })
}

fn runner_templates(inputs: &[String]) -> Result<(String, String), AdapterError> {
    let has = |path: &str| inputs.iter().any(|name| name == path);
    let main = include_str!("../templates/src/main.rs");
    let manifest = DEFAULT_MANIFEST.replace(r#"path = "vendor/"#, r#"path = "../../vendor/"#);
    if has("vendor/adversary-core/src/cli.rs") && !has("vendor/adversary-host/Cargo.toml") {
        // Older projects bundled the runner and host inside adversary-core.
        let legacy = manifest
            .lines()
            .filter(|line| !line.starts_with("adversary-cli ="))
            .collect::<Vec<_>>()
            .join("\n");
        return Ok((
            legacy,
            main.replace("adversary_cli::runner", "adversary_core::cli"),
        ));
    }
    for required in [
        "vendor/adversary-host/Cargo.toml",
        "vendor/adversary-host/src/lib.rs",
        "vendor/adversary-host/build.rs",
        "vendor/adversary-cli/src/lib.rs",
        "vendor/adversary-cli/Cargo.toml",
        "vendor/adversary-cli/src/runner.rs",
    ] {
        if !has(required) {
            return Err(AdapterError::new(format!(
                "shared Adversary setup is missing {required}"
            )));
        }
    }
    Ok((manifest, main.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_projects_use_their_bundled_runner_entry_point() {
        let inputs = vec!["vendor/adversary-core/src/cli.rs".to_owned()];
        let (manifest, main) = runner_templates(&inputs).unwrap();
        assert!(manifest.contains("../../vendor/adversary-core"));
        assert!(!manifest.contains("adversary-cli"));
        assert!(main.contains("adversary_core::cli::run"));
    }

    #[test]
    fn incomplete_split_layout_is_not_accepted_as_a_legacy_project() {
        let inputs = vec!["vendor/adversary-core/src/lib.rs".to_owned()];
        let error = runner_templates(&inputs).unwrap_err();
        assert!(error.message.contains("vendor/adversary-host/Cargo.toml"));
    }
}
