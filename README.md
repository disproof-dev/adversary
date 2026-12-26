# Adversary

Adversary tests Rust systems with deterministic simulation. You write an
adapter that drives a subsystem through its real APIs and checks properties
such as “retrying a message never applies its effect twice.” Adversary explores
legal action sequences with a seed and a budget, then saves a replayable
failure when it confirms a violation. Replay applies the recorded actions
exactly. Shrink tries to remove actions while preserving the failure.

## Try it on the included fixture

Clone this repository and run the following from its root. Rustup uses the
[pinned Rust toolchain](rust-toolchain.toml). The fixture exercises a queue
with a deliberate duplicate-apply bug and checks discovery, strict replay,
and shrinking.

```sh
cargo test --locked -p adversary-fixture --test cli discovery_replay_and_shrink_preserve_the_original_bundle
```

## Run it on your project

Install the `adv` command from this checkout. You need Git, Rustup, and Cargo's
bin directory on your `PATH`.

```sh
cargo install --locked --path crates/adversary-cli
```

From the root of the target Git repository, create the default runner.

```sh
adv init
```

Follow the generated `.adv/STARTUP.md` to implement `.adv/src/adapter.rs`.
Define legal actions, observations, and checks against the actual subsystem.
Record the intended properties and their assumptions in
`.adv/properties.json`. The starter reports that the adapter is unimplemented
until you supply its behavior.

After updating the runner manifest for your target, prepare its lockfile and
cache its dependencies from the target Git root.

```sh
(cd .adv && cargo generate-lockfile && cargo fetch --locked)
```

Commit the reviewed adapter and its inputs before running. The wrapper builds
the runner offline with its lockfile and verifies that the target checkout is
clean, so a saved failure identifies the source it ran against.

```sh
adv verify
adv test --seed 42 --runs 100 --steps 200
```

`verify` checks that repeated runs and replay agree. `test` explores within
the requested budget and reports its output directory in JSON. For a confirmed
violation, use the `failure.json` in that directory to replay and then shrink.
Keep the original bundle and replay the reduced failure to confirm the result.

```sh
adv replay path/to/failure.json
adv shrink path/to/failure.json
```

To add a separate simulation in the same checkout, use
`adv adapter add storage`. It creates `.adv/adapters/storage/` with its own
manifest and lockfile and uses the shared toolchain and engine. Creation
resolves the lockfile offline, so prepare the shared dependencies first.
Implement and commit the new adapter, then run `adv verify --adapter storage`
or add `--adapter storage` to the other runner commands.

## Rust crate layout

- [adversary-core](crates/adversary-core/src/lib.rs) owns seeded execution, verification, replay, shrinking and trace identity. It has no dependency on either host or CLI.
- [adversary-host](crates/adversary-host/src/lib.rs) owns configuration files, Git snapshots, clocks and bundle storage. Its `cli-host` feature adds project discovery, scaffolding and runner processes.
- [adversary-cli](crates/adversary-cli/src/lib.rs) parses commands and coordinates the host and engine. Generated runners include only the [runner entry point](crates/adversary-cli/src/runner.rs) from this crate.

When updating a hand-written runner, use `adversary_cli::runner::run::<Target>()` in
`main` and import config, provenance and bundle I/O from `adversary_host`.
The `Adapter` trait stays in `adversary_core`. Existing projects can keep their
vendored sources and lockfiles. Changing those inputs changes strict replay identity.

## Project status

The Rust CLI supports default and named runners, verification, seeded
exploration, strict replay, and shrinking. The property catalog documents the
checks implemented in Rust. Selecting a subset of checks, the interactive
terminal UI, and the optional agent harness are planned. [Studio](studio/README.md)
has a frontend starter, and artifact browsing is tracked in the delivery plan.

- [Adapter authoring guide](crates/adversary-cli/templates/STARTUP.md)
- [Product spec](adv-spec.md) and [delivery tracker](tasks.md)

Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked`
and `cargo test --workspace --locked` from
the Adversary repository root when contributing changes.
