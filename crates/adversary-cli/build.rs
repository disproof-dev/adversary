use std::{collections::BTreeMap, path::Path};

use adversary_core::{RunnerConfig, provenance::ENGINE_VERSION};

#[path = "../adversary-core/src/host/build/bundle.rs"]
mod host;

fn main() {
    host::write_scaffold(
        Path::new("templates"),
        Path::new("../../rust-toolchain.toml"),
        Path::new("../adversary-core/Cargo.toml"),
        ENGINE_VERSION,
        complete_runner_config,
    );
}

fn complete_runner_config(files: &mut BTreeMap<String, Vec<u8>>) {
    let template = files
        .get("adv.json")
        .expect("scaffold must contain adv.json");
    let mut config: RunnerConfig = serde_json::from_slice(template).expect("read scaffold config");

    config.adapter_inputs.extend(
        files
            .keys()
            .filter(|name| name.starts_with("vendor/adversary-core/"))
            .cloned(),
    );
    config.validate().expect("validate scaffold config");
    for input in &config.adapter_inputs {
        assert!(files.contains_key(input), "missing scaffold input: {input}");
    }

    let encoded = serde_json::to_vec_pretty(&config).expect("encode scaffold config");
    files.insert("adv.json".into(), encoded);
}
