# Adversary delivery tracker

**First milestone:** run a chosen subset of checks on a named Rust adapter from bare `adv`, copy the equivalent CLI command, and reproduce the same trace and violation from its saved failure. [Product spec](adv-spec.md)

Use `[ ]` for open work and `[x]` for a completed acceptance check. Add an indented progress note when starting or blocking an item. Include the owner if known, what is left, and the evidence needed to unblock it. On completion, link the change or test and record the verification result. Group order gives the delivery sequence. The Studio legacy reader can start from today's bundles.

## Existing baseline

Checked items here identify implementations and tests present in the tree. They are separate from a fresh test run.

- [x] Rust adapter API, bounded seeded exploration, deterministic verification and canonical traces. [Engine](crates/adversary-core/src/engine.rs) · [Engine tests](crates/adversary-core/tests/engine.rs)
- [x] Strict replay, deletion-based shrinking and v1 bundles with trace validation. [Replay](crates/adversary-core/src/replay.rs) · [Shrinker](crates/adversary-core/src/shrink.rs) · [Golden fixture](examples/fixture/tests/golden.rs)
- [x] Default runner scaffold, offline locked wrapper build, clean-checkout provenance and host watchdog. [Wrapper](crates/adversary-cli/src/main.rs) · [Scaffold tests](crates/adversary-cli/tests/init.rs) · [Watchdog](crates/adversary-host/src/host/watchdog.rs)
- [x] Add a [root README](README.md) with a fixture walkthrough and current setup instructions. Verified the documented fixture test, local `cargo install --locked`, default scaffolding, dependency setup, named scaffolding, and relative links.
- [x] Document the [Adversary domain](domain.md). Compared the glossary with the Rust adapter, engine, trace and fixture. Verified the link with `test -s domain.md` and checked whitespace with `git diff --check -- tasks.md`.
- [x] Add the [agent style guide](style.md) and link it from [AGENTS.md](AGENTS.md). Verified local links and the checks heading with Python and checked whitespace with `git diff --check`.
- [x] Enforce [workspace Rust lints](Cargo.toml), the [Clippy 70-line limit](clippy.toml) and [rustfmt settings](rustfmt.toml). Split nine long functions and documented the counting rules in [style.md](style.md).
  - Passed `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked` and `cargo test --workspace --locked`, including golden replay, shrink and existing-destination checks. The host refactor below resolved the Clippy warning about the size of `ReviewedRun`. Temporary probes accepted 70 lines, rejected 71 and triggered all eight other lint errors.
- [x] Isolate runtime effects in the Rust host adapters. [Workspace](crates/adversary-host/src/workspace.rs) · [Runner](crates/adversary-host/src/runner.rs) · [Source capture](crates/adversary-host/src/host/source.rs) · [Bundle publication](crates/adversary-host/src/host/bundle.rs)
  - Passed `cargo test -p adversary-core --locked`, `cargo test -p adversary-cli --locked`, `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked` and `cargo test --workspace --locked` (103 tests). Covered sorted discovery, catalogs without Git references, failed builds, watchdog termination, existing destinations, repeated verification, initial violations, illegal replay actions and two strict v1 golden replays.
  - Reviewed [core module dependencies](crates/adversary-core/src/lib.rs). Exploration, verification, replay and shrink have no direct host calls. At the time of review the crate included host modules. The split below isolates them. Target adapters still control their own effects. Passed `cargo test --locked -p adversary-core -p adversary-fixture` (79 tests).
- [x] Split the [deterministic core](crates/adversary-core/src/lib.rs), [host](crates/adversary-host/src/lib.rs) and [runner CLI](crates/adversary-cli/src/runner.rs). Updated [scaffolding](crates/adversary-cli/tests/init.rs) and [migration notes](README.md#rust-crate-layout).
  - Rust 1.100.0 passed `cargo fmt --all -- --check`, `cargo check --workspace --all-targets --locked`, `cargo build --workspace --release --locked`, `cargo clippy --workspace --all-targets --locked` and `cargo test --workspace --locked` (105 tests). The workspace and standalone host also passed Clippy with `-- -D warnings`. Fixed an unused Git import when building without the wrapper feature.
  - `cargo tree --locked --depth 1 -p adversary-core` confirmed the core has no host or CLI dependency. Tests covered repeated execution, initial failures, illegal replay, v1 golden replay, watchdog termination and existing destinations. A fresh default runner passed `cargo clippy --offline --locked --all-targets -- -D warnings`. A named runner added to a project initialized by the previous binary passed `cargo check --offline --locked`.

- [x] Check strict compilation on Rust 1.100.0. With `RUSTFLAGS="-D warnings"`, the [workspace](Cargo.toml) passed `cargo build --workspace --release --all-targets --all-features --locked` and `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings -D clippy::all`. Documentation passed `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --all-features --no-deps --locked`.
  - The additional `RUSTFLAGS="-F warnings" cargo build --workspace --all-targets --all-features --locked` and Clippy runs completed with `forbidden_lint_groups` diagnostics. Serde, Clap and thiserror derive macros emit local lint allowances that conflict with blanket forbid. Kept the workspace lint policy unchanged.

- [x] Remove duplicate [configuration](crates/adversary-host/src/config.rs) path lookups and copies, redundant runner handling and unnecessary dependency features. Moved the fixture’s direct host dependency to dev-dependencies.
  - Passed `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked`, `cargo test --workspace --locked` (105 tests) and `RUSTFLAGS="-D warnings -D unused" cargo build --workspace --all-targets --all-features --release --locked`. All-feature Clippy passed with unused code, redundant clones and needless pass-by-value denied. The standalone host passed without default features.

## 1. Host SDK, discovery and scaffold

Start here. Work primarily in `crates/adversary-cli` and its templates. Spec §§2–6.

- [x] Extract project discovery, typed command requests, validation and execution from the global CLI. Direct invocation still returns the existing JSON and exit codes. Cargo-specific build and launch stay behind the host boundary.
  - [Host SDK](crates/adversary-cli/src/lib.rs) · [CLI integration](crates/adversary-cli/tests/init.rs). Verified `cargo test -p adversary-cli --locked`, `cargo fmt --all -- --check` and `cargo test --workspace --locked` on Rust 1.100.0. Repeated verification at seed `18446744073709551615` produced identical JSON. Named test and both strict replays exited 1 and matched the initial-state trace hash. Shrink exited 0, and retrying the output path exited 2 with the original failure intact. The v1 golden bundle still round-trips and replays.
- [x] Resolve default, named and explicit config paths into a runner reference. Cover a malformed sibling, missing config, reserved names, traversal and conflicting flags. Preserve both existing placements of `--config`.
  - [Runner resolution](crates/adversary-host/src/project.rs) · [CLI integration](crates/adversary-cli/tests/init.rs). Default and named commands resolved from subdirectories. A standalone explicit config produced the same verification JSON as the named invocation. The tests cover both config placements and their precedence, name and flag errors, and a malformed sibling alongside a usable runner.
- [x] Implement atomic `adv adapter add NAME` with independent manifest/lockfile setup, shared vendor/toolchain paths and correct per-runner artifacts. Verify from a target path containing spaces and repeat the command against an existing runner.
  - [Named scaffold](crates/adversary-cli/src/scaffold.rs) · [CLI integration](crates/adversary-cli/tests/init.rs). In a checkout with spaces and no default lockfile, an empty Cargo cache caused exit 2 and left no named runner or temporary files. With the cache prepared, concurrent adds exited 0 and 2, and an additional retry preserved every runner file. Named verify built offline and reported the unimplemented starter (exit 2). Named test saved its infrastructure diagnostic under `.adv/artifacts/storage/` (exit 2) with a clean checkout.
  - Passed `cargo test -p adversary-cli --locked`, `cargo fmt --all -- --check` and `cargo test --workspace --locked` on Rust 1.100.0. The workspace suite passed all 96 tests, including the v1 golden replay.
- [x] Generate the property catalog and update the guide/report handoff. Validate IDs, assumptions, source references and config versions. Verify that all new behavior-affecting sources and shared engine inputs are in the generated input list.
  - [Catalog reader](crates/adversary-host/src/catalog.rs) · [Guide](crates/adversary-cli/templates/STARTUP.md) · [Report](crates/adversary-cli/templates/ADAPTER_REPORT.md). Both scaffolds load an empty schema 1 catalog, list it in their provenance inputs, and include the same shared engine inputs. The catalog-free runner layout still builds and reaches the starter adapter.
  - Passed `cargo test -p adversary-cli --test catalog --locked`, `cargo fmt --all -- --check` and `cargo test --workspace --locked --quiet` on Rust 1.100.0. The 98 workspace tests cover malformed fields, tracked literal filenames, missing and untracked sources, symlinks, the file size limit, and v1 golden replay.
- [x] Implement the runner capability description and legacy fallback. Revalidate when runner identity changes. A malformed description or failed build surfaces its actual error.
  - [Runner description](crates/adversary-core/src/description.rs) · [Host inspection](crates/adversary-cli/src/capabilities.rs). A generated runner with an unimplemented adapter describes opaque All and failure schema 1 without initializing the adapter. The SDK recognizes the legacy unknown-command reply, reinspects changed runner sources and configuration, and requires review before executing a changed scope or config.
  - Passed `cargo test -p adversary-cli --test capabilities --locked`, `cargo fmt --all -- --check` and `cargo test --workspace --locked --quiet` on Rust 1.100.0. The 100 workspace tests cover malformed and oversized descriptions, a permission diagnostic, compiler error details, scope reorder, unchanged scope after a source change, and v1 golden replay.

## 2. Check selection and replay compatibility

Use the SDK runner reference from §1. Put simulation behavior in `adversary-core`. Spec §§5–8.

- [ ] Expose one ordered registry for implemented check IDs and dispatch. Resolve all/selected once. Reject unknown, duplicate and empty explicit selections. Legacy adapters offer opaque All.
- [ ] Carry resolved scope through initialization, every step, determinism verification, both confirmation replays and shrink candidates. A first unselected failing check must allow a later selected failure to be reported.
- [ ] Read failure schema 1 and schema 2 before enabling v2 writes. Record the resolved scope in new failures. Replay and shrink inherit it from the input. Cover zero-action failures and a missing historical check.
- [ ] Connect repeatable `--property` to verify/test and carry the resolved scope through the runner selected by `--adapter`. Reject scope overrides for recorded failures. Compare two named runners with overlapping property IDs.
  - All four direct commands already accept `--adapter` through the host SDK. Property selection and recorded scope are pending.
- [ ] Run the fixture through selection → confirmed failure → strict replay → existing shrink → strict replay of reduced failure. Record the selected IDs and results. Retain the v1 golden compatibility check.

## 3. Integrated CLI and terminal UI

Depends on shared requests and check selection. Spec §4.

- [ ] Route on explicitly supplied arguments and host terminal/CI state. Cover bare adv, bare operational commands, direct calls with flags or positional paths, help/version, redirected I/O and forced noninteractive execution.
- [ ] Implement runner/check/failure pickers, options and review. Reset selection on runner change, preserve valid inputs on Back, and make recorded inputs read-only for replay/shrink. Exercise first-run, empty-list and malformed-input states.
- [ ] Implement Run and Copy CLI command from the same validated request. Round-trip paths containing spaces, the maximum u64 seed, multiple properties and default values. Verify terminal cancellation restores the terminal and stops the child process tree.
- [ ] Demonstrate the first milestone from a terminal and a separate noninteractive process. Compare semantic request, scope, trace hash and violation. Record both command outcomes.

## 4. Run artifacts and workload evidence

Depends on command/result types and v1/v2 readers. Spec §§6–8.

- [ ] Implement the completion record, command-specific payload rules and source links. Persist verify/replay reports while preserving direct CLI stdout. Match status and exit code for clean, confirmed, inconclusive, infrastructure and nondeterministic outcomes.
- [ ] Stage, sync and publish each bundle once. Exercise concurrent writers, an existing explicit output, cancellation, storage failure and stale staging directories. Return the published path only after completion.
- [ ] Add optional workload counters from original test executions. Check totals, unclassified actions and per-scenario run denominators. Demonstrate that recording changes neither action order nor trace hash.
- [ ] Validate initial and step records, canonical hashes, u64 precision, size limits and selection consistency across files. Exercise corrupt, partial, oversized, legacy and unknown-version inputs with the shared readers.

## 5. Studio

Start discovery with legacy fixtures. New result views depend on §4. Spec §10.

- [x] Scaffold the React, TypeScript and Vite frontend in the root pnpm workspace. Add shadcn components and a read-only run-list starter screen. See the [Studio README](studio/README.md).
  - Verified with `pnpm install --frozen-lockfile --offline`, `pnpm format:check`, `pnpm lint`, `pnpm typecheck` (TypeScript 7.0.2), and `pnpm build`. A loopback HTTP smoke check confirmed that Vite serves the HTML, React modules and compiled theme CSS.
- [x] Configure [root TypeScript project discovery](tsconfig.json) and the [workspace TypeScript version in VS Code](.vscode/settings.json).
  - Passed `pnpm install --frozen-lockfile` and `pnpm typecheck --verbose` with TypeScript 7.0.2. The workspace language server (`tsc --lsp --stdio`) resolved hover types in `App.tsx` and `vite.config.ts`. VS Code itself requires the current TypeScript 7 extension to use these settings.
- [ ] Add `adv studio`, local server, embedded UI and explicit CI artifact import. Browse artifacts without a target checkout, build or provider login. Check overlapping roots, path escape and malformed sibling bundles.
- [ ] Build the filtered run list, summary/diagnostic views, step timeline, state diff and optional display hints. Exercise initial-state violations, unknown dynamic fields, stale pointers and missing metrics.
- [ ] Add source/reduced comparison, session links and read-only replay command copying. Handle missing or ambiguous sources, conflicting UUIDs, synthetic fixtures and unsupported schemas. Confirm refresh discovers completed publications and skips staging.

## 6. Portable agent workflow and optional harness

The guide can ship with the scaffold. Session linking and recovery depend on §4. Spec §§1 and 9.

- [ ] Package the portable skill around the canonical guide. Exercise a guide-only workflow from a property brief through implementation, clean checkpoint, verification and bounded exploration. Record unsupported properties and inconclusive outcomes accurately.
- [ ] Validate session budgets and persist round state, pending ID and completion links. Test interrupted execution on both sides of bundle publication, resume with unchanged scope and deadline, single-writer ownership and user cancellation.
- [ ] Add the optional Pi integration and `adv agent` entry point. Load project context, runner and properties. Exercise supported login/API-key setup, unavailable integration and headless auth errors with credentials kept outside project artifacts.
- [ ] Compare a first-party and external agent run at identical deterministic inputs. Open their artifacts in Studio. Confirm that both respect scope and report the observed outcome and budget.

## 7. Release verification

- [ ] Run workspace formatting and locked tests on the pinned toolchain. Exercise the installed wrapper against a freshly initialized target, a named runner and an older runner. Record actual commands, exit codes and compatibility results.
- [ ] Exercise the operational cases from spec §11, including build/provenance drift, missing dependencies, timeout, duplicate/no legal actions, initialization error and unwritable output. Verify exact classification and artifact availability.
- [ ] Verify the core and generated runner build offline with prepared locked dependencies, independently of Studio and the optional AI integration.

## Deferred decisions

Keep today's seeded exploration, confirmation and deletion-based shrinker throughout these milestones. Track future work separately from release completion.

- [ ] Future language adapters. Specify and version the engine-to-adapter request/response protocol, fallible process boundary, runtime provenance and cross-language integer encoding. Compare a reference adapter with the Rust fixture before adding further languages. The runner description query serves the host CLI and has a separate purpose.
- [ ] Future optimization. Evaluate new shrinking or automated workload feedback algorithms after the current workflow produces evidence for a concrete change.
