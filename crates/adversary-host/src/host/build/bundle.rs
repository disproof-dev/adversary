//! Host access for bundling the CLI scaffold at build time.

use std::{
    collections::BTreeMap,
    env, fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    process::Command,
};

use flate2::read::GzDecoder;

pub fn write_scaffold(
    templates: &Path,
    toolchain: &Path,
    runner: &Path,
    version: &str,
    complete_config: impl FnOnce(&mut BTreeMap<String, Vec<u8>>),
) {
    let packages = ["adversary-core", "adversary-host"];
    for input in [
        templates,
        toolchain,
        runner,
        Path::new("../../Cargo.toml"),
        Path::new("../../Cargo.lock"),
    ] {
        println!("cargo:rerun-if-changed={}", input.display());
    }

    let output = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo build output directory"));
    let mut files = BTreeMap::new();
    read_templates(templates, templates, &mut files);
    files.insert(
        "rust-toolchain.toml".into(),
        fs::read(toolchain).expect("read pinned toolchain configuration"),
    );
    for name in packages {
        let root = Path::new("..").join(name);
        println!("cargo:rerun-if-changed={}", root.display());
        let package = package_crate(&root.join("Cargo.toml"), name, version, &output);
        read_package(&package, name, version, &mut files);
    }
    // Only the target runner entry point belongs in the vendored CLI.
    files.insert(
        "vendor/adversary-cli/src/runner.rs".into(),
        fs::read(runner).expect("read runner entry point"),
    );
    complete_config(&mut files);

    let archive = fs::File::create(output.join("scaffold.tar")).expect("create scaffold archive");
    let mut archive = tar::Builder::new(archive);
    for (name, contents) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(contents.len() as u64);
        header.set_mode(0o644);
        header.set_mtime(0);
        header.set_uid(0);
        header.set_gid(0);
        archive
            .append_data(&mut header, name, Cursor::new(contents))
            .expect("append scaffold file");
    }
    archive.finish().expect("finish scaffold archive");
}

fn read_templates(root: &Path, directory: &Path, files: &mut BTreeMap<String, Vec<u8>>) {
    for entry in fs::read_dir(directory).expect("read scaffold templates") {
        let entry = entry.expect("read scaffold template entry");
        let kind = entry.file_type().expect("inspect scaffold template");
        let path = entry.path();
        if kind.is_dir() {
            read_templates(root, &path, files);
        } else {
            assert!(kind.is_file(), "expected a regular scaffold template");
            let name = portable_path(
                path.strip_prefix(root)
                    .expect("template is within its root"),
            );
            files.insert(name, fs::read(path).expect("read scaffold template"));
        }
    }
}

fn package_crate(manifest: &Path, name: &str, version: &str, output: &Path) -> PathBuf {
    let directory = output.join("cargo-package");
    let cargo = env::var_os("CARGO").expect("Cargo must provide its executable path");
    let result = Command::new(cargo)
        .args([
            "package",
            "--offline",
            "--locked",
            "--allow-dirty",
            "--no-verify",
            "--no-metadata",
            "--exclude-lockfile",
            "--manifest-path",
        ])
        .arg(manifest)
        .arg("--target-dir")
        .arg(&directory)
        .output()
        .expect("run Cargo packaging");

    assert!(
        result.status.success(),
        "Cargo packaging for {name} failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    directory
        .join("package")
        .join(format!("{name}-{version}.crate"))
}

fn read_package(package: &Path, name: &str, version: &str, files: &mut BTreeMap<String, Vec<u8>>) {
    let package = fs::File::open(package).expect("open Cargo package");
    let mut archive = tar::Archive::new(GzDecoder::new(package));
    let package_root = format!("{name}-{version}");

    for entry in archive.entries().expect("read Cargo package entries") {
        let mut entry = entry.expect("read Cargo package entry");
        if entry.header().entry_type().is_dir() {
            continue;
        }
        assert!(
            entry.header().entry_type().is_file(),
            "expected a regular Cargo package file"
        );

        let path = entry.path().expect("read Cargo package path");
        let relative = path
            .strip_prefix(&package_root)
            .expect("file is within the Cargo package");
        // This metadata reflects the checkout and is not needed to build the runner.
        if relative == Path::new(".cargo_vcs_info.json") {
            continue;
        }

        let name = Path::new("vendor").join(name).join(relative);
        let name = portable_path(&name);
        let mut contents = Vec::new();
        entry
            .read_to_end(&mut contents)
            .expect("read Cargo package file");
        assert!(
            files.insert(name, contents).is_none(),
            "duplicate scaffold file"
        );
    }
}

fn portable_path(path: &Path) -> String {
    path.to_str()
        .expect("scaffold path must be UTF-8")
        .replace(std::path::MAIN_SEPARATOR, "/")
}
