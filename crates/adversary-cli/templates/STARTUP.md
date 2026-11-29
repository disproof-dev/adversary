# Build an Adversary adapter

Read this guide and the target repository source. Connect Adversary to the
actual implementation; do not replace production behavior with a simplified
model. Keep the coding agent outside simulation execution.

1. Identify the target revision, build instructions, relevant APIs, and
   existing tests. Classify the target as a direct state machine, existing
   simulator, injectable I/O, or unsupported. Record source references.

2. Choose the smallest useful subsystem with controllable inputs. Document
   the simulation boundary, excluded behavior, legal actions, and bounded
   workload.

3. Identify clocks, randomness, threads, networking, filesystem access, and
   ordering dependencies. Use existing abstractions or minimal test-only
   seams. Do not change production correctness logic or hide meaningful
   nondeterminism from observations.

4. Implement src/adapter.rs. Initialize fresh state for each run. Give
   messages stable identities and apply only legal actions. Model retries
   explicitly. Preserve the target's real transport and storage semantics.

5. Define at least one primary and one supporting correctness property.
   Give each a stable ID, assumptions, and independent justification.
   Prefer safety properties. A bounded timeout alone is not a bug.
   Add normal-workload tests and a negative checker test.

6. Add the target dependency and list every adapter input that affects
   execution in adv.json. Update Cargo.lock after manifest changes.
   Record all patches, commands, assumptions, and limitations in
   ADAPTER_REPORT.md.

7. Prepare dependencies, then build with --offline --locked. Verify ten
   seeds and compare results from two fresh runner processes. If execution
   cannot be controlled, report unsupported rather than claiming success.

8. Ask the user to review the adapter, invariants, fault assumptions, and
   patches before discovery. Commit reviewed source changes: the current
   provenance implementation requires a clean target checkout. Keep build
   output and generated artifacts ignored.

Do not consult future fixes or hard-code known failing sequences when
performing a blind evaluation. Preserve failures and non-discoveries.
Never weaken an invariant merely to make a failure disappear.

The generated adapter intentionally returns a not-implemented error.
Replace every placeholder before claiming readiness. Report status as
ready, unsupported, or blocked, supported by actual verification results.
The runner uses the copy of `adversary-core` bundled in `vendor/adversary-core`.
Commit that directory with the adapter so verification and replay can identify
the exact engine source. Build from this directory (`cd .adv` from the target root) so this runner's
rust-toolchain.toml controls Cargo, including in historical checkouts. Record
both the original upstream SHA and the later adapter/harness commit in the report.
After updating the manifest, run `cargo generate-lockfile`, `cargo fetch --locked`,
and `cargo build --offline --locked` from `.adv`.
The wrapper uses offline, locked builds. Its build timeout defaults to 900 seconds
and runner timeout to 300 seconds; set ADV_BUILD_TIMEOUT_SECS or ADV_TIMEOUT_SECS
to a positive integer to override. Timeouts are infrastructure errors (exit 2),
never evidence of a target bug. Direct runner execution has no wrapper watchdog.

## Exploration, replay, and shrinking

Design the adapter for exploration, strict replay, and deletion-based shrinking.

### Action semantics

- Actions must describe meaningful target operations.
- Do not require an action's identifier to equal its position in the trace
  unless the target's actual semantics require that relationship.
- Distinguish operation/message identity from execution order.
- Preserve real dependencies: never allow delivery of an uncreated message
  or silently repair an invalid action.
- Do not weaken correctness checks to make replay or shrinking succeed.

### Shrinking validation

- Create a legal scripted failure containing deliberately removable noise,
  using a test-only faulty mode or synthetic test adapter if necessary.
- Show that removing the noise leaves legal actions and the same failure ID
  and class.
- Run the engine's shrinker and demonstrate fewer actions.
- Replay the reduced artifact twice.
- If the real target's dependencies prevent reduction, document why.
  Do not claim that an unchanged trace proves effective minimization.
- Never hard-code a historical failing sequence into exploration.
- Keep synthetic failures and test-only faulty modes separate from the
  production adapter's discovery configuration. Label their results as
  shrinker validation, not evidence of a real target bug.

### Coverage

- State exactly which production APIs and behaviors the adapter exercises.
- State what it excludes.
- For a guided evaluation, cover the assigned subsystem.
- For a source-only evaluation, document the chosen scope without claiming
  repository-wide coverage.

### Handoff

- Provide exact commands using an explicit --config path for every
  verify, test, replay, and shrink command.
- Identify the runner, config, and artifact directory.
- Separate commands actually executed from commands still to run.
- Report build/tests, determinism, discovery, and shrinking independently.
  Compilation alone does not establish adapter readiness.
