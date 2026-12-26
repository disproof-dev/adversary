#![forbid(unsafe_code)]

#[path = "src/host/build/compiler.rs"]
mod host;

fn main() {
    let version = host::compiler_version();

    // Cargo directives occupy one line. Preserve the verbose version
    // information while flattening its line breaks.
    let identity = version
        .lines()
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" | ");

    assert!(!identity.is_empty(), "compiler identity must not be empty");

    host::set_compiler_identity(&identity);
}
