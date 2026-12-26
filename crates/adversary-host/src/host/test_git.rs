//! Git host access for integration tests that create synthetic repositories.

use std::{path::Path, process::Command};

pub fn commit(root: &Path, message: &str) {
    let output = Command::new("git")
        .current_dir(root)
        .env("GIT_AUTHOR_NAME", "Adversary Test")
        .env("GIT_AUTHOR_EMAIL", "adversary-test@example.invalid")
        .env("GIT_AUTHOR_DATE", "2000-01-01T00:00:00Z")
        .env("GIT_COMMITTER_NAME", "Adversary Test")
        .env("GIT_COMMITTER_EMAIL", "adversary-test@example.invalid")
        .env("GIT_COMMITTER_DATE", "2000-01-01T00:00:00Z")
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=.git/disabled-test-hooks",
            "commit",
            "-m",
            message,
        ])
        .output()
        .expect("run Git commit for test fixture");

    assert!(
        output.status.success(),
        "test fixture commit failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}
