use std::{env, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=RUSTC");

    let rustc = env::var_os("RUSTC").expect("Cargo must provide RUSTC");

    let output = Command::new(rustc)
        .arg("--version")
        .arg("--verbose")
        .output()
        .expect("failed to inspect the build compiler");

    assert!(
        output.status.success(),
        "build compiler version command failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let version = String::from_utf8(output.stdout).expect("compiler version must be UTF-8");

    // Cargo directives occupy one line. Preserve the verbose version
    // information while flattening its line breaks.
    let identity = version
        .lines()
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" | ");

    assert!(!identity.is_empty(), "compiler identity must not be empty");

    println!("cargo:rustc-env=ADVERSARY_BUILD_RUSTC={identity}");
}
