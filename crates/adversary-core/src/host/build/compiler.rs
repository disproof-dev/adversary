//! Host access for the core build script, which Cargo compiles separately.

use std::{env, process::Command};

pub fn compiler_version() -> String {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/host/build/compiler.rs");
    println!("cargo:rerun-if-env-changed=RUSTC");

    let rustc = env::var_os("RUSTC").expect("Cargo must provide RUSTC");
    let output = Command::new(rustc)
        .args(["--version", "--verbose"])
        .output()
        .expect("failed to inspect the build compiler");

    assert!(
        output.status.success(),
        "build compiler version command failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    String::from_utf8(output.stdout).expect("compiler version must be UTF-8")
}

pub fn set_compiler_identity(identity: &str) {
    println!("cargo:rustc-env=ADVERSARY_BUILD_RUSTC={identity}");
}
