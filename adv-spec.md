# Adversary product and workflow specification

**Product decision.** A developer gives Adversary a subsystem and the properties it must satisfy. One adapter drives that subsystem through its real APIs. The developer selects checks, runs a deterministic campaign, and inspects the evidence. A coding agent can write and revise the adapter between campaigns. A run can be reproduced from its recorded inputs after the agent session ends.

**Delivery boundary.** The repository already ships the Rust engine, single-runner scaffold, wrapper, verification, seeded exploration, strict replay, deletion-based shrinking, and version 1 failure bundles. This spec defines the additional SDK, integrated terminal UI, named runners, property selection, Studio, and optional AI harness. Use the existing exploration, confirmation and shrink implementations. Feedback in this release means reviewing observed results between bounded rounds. Automated coverage optimization, ranking candidate changes, and new shrink strategies are deferred.

## 1. A complete developer workflow

1. Run `adv init` in the target repository. It creates the default runner and a starter guide. The generated adapter is a placeholder until it calls the target and implements its checks. In an uninitialized project, bare `adv` offers Initialize or Exit.
2. Give a coding agent the target scope and properties in chat, or enter them in `.adv/properties.json`. A suitable brief is “Retrying a queue message may deliver it again, but the consumer applies its effect at most once. An acknowledged message survives restart.” The agent reads `STARTUP.md`, records both properties, their source and assumptions, and determines whether the target exposes enough state to check them.
3. Reuse the queue adapter for both properties. It implements initialization, legal actions, target operations, observations, and ordered checks. A separate simulation with different state or actions gets `adv adapter add storage`. Record the actual APIs, excluded behavior, checker tests and reproduction commands in the runner's `ADAPTER_REPORT.md`. Identify properties lacking an observable or justified check as unsupported.
4. Prepare the runner's lockfile and dependencies, exercise the normal workload and a negative case for each checker, and checkpoint the reviewed harness in a clean worktree. Run verify and compare results across two fresh runner processes as described by the scaffold. Record the target's original revision and the harness checkpoint. Changes to tracked reports must also be checkpointed before another provenance-checked run. Runtime notes can live in the ignored session directory.
5. Type `adv`, select a runner, select Test, choose properties, and set the seed and budget. Review the resolved options. **Run** submits the request. **Copy CLI command** produces a shell-quoted, noninteractive equivalent. Scripts and agents can invoke that command directly.
6. A completed campaign yields either a bounded clean result, a replay-confirmed violation, or a diagnostic. For a confirmed violation, inspect the exact actions, run replay, optionally run the current shrinker and replay its output. Check the target's contract before classifying a reproduced violation as a target defect. Keep the original bundle.
7. Open `adv studio` to browse results. For another round, use the recorded evidence to identify a specific workload gap, revise the adapter in its worktree, checkpoint it, and compare runs at a documented budget. Finishing with no observed violation is a valid outcome. Session budgets and cancellation bound the loop.

## 2. Ownership inside this repository

Paths in this table are the proposed implementation boundaries. Modules can be added incrementally. The Rust runner and its vendored dependencies must still build offline without Studio or an AI runtime.

| Location | Responsibility |
|---|---|
| `crates/adversary-core/src/{adapter,engine,verify,replay,shrink}.rs` | Adapter authoring API, resolved check selection, deterministic execution and the existing algorithms. Carry identical check scope into every fresh adapter, including verification repetitions and shrink candidates. |
| `crates/adversary-core/src/{artifact,trace,canonical}.rs` | Failure validation, trace encoding and canonical hashes over ordinary values. |
| `crates/adversary-host/src/` | Runtime effects, config loading, project discovery, source identity, runner processes and bundle storage. The `cli-host` feature enables wrapper operations. |
| `crates/adversary-cli/src/runner.rs` | Target runner entry point. Dispatch to shared typed operations. Keep output JSON and exit codes usable by today's callers. |
| `crates/adversary-cli/src/lib.rs` and sibling modules `capabilities`, `request`, `execute` | Orchestrate runner inspection, validate typed command requests and delegate execution. Re-export project discovery and catalogs for embedded clients. |
| `crates/adversary-cli/src/main.rs` and `src/tui/` | Argument routing, terminal lifecycle and forms. Both the flags and forms submit the same typed request to the host SDK. |
| `crates/adversary-cli/templates/` and `build.rs` | Target-project scaffold, pinned engine bundle, shared guide, property and report templates. Generate explicit input paths including vendored files. |
| `crates/adversary-studio/` | Proposed local read-only server. Use core decoders and the SDK's artifact discovery. Embed built UI assets for installed use. |
| `studio/` | React and TypeScript frontend in the root pnpm workspace. Vite builds the static assets for the local server. |
| `integrations/agent-skills/adversary/SKILL.md` | Portable instructions for skill-aware agents, referring to the installed guide and CLI. Agents can also read the guide directly. |
| `integrations/pi/` | Optional first-party harness launched by `adv agent`. Package provider integration, session UI, context loading and command tools here. |
| `examples/fixture/` and existing CLI/core tests | Exercise end-to-end selection, replay, artifact compatibility and comparable results across entry points. Reuse the synthetic golden bundle for Studio and legacy loading. |

## 3. Layout inside a target repository

The default runner works on its own. Named packages share the guide, toolchain and vendored crates. Names use lowercase ASCII matching `^[a-z][a-z0-9_-]{0,63}$`. Reserve `default` for the root runner and `sessions` for session storage. Reject separators, traversal, collisions and existing destinations.

```text
.adv/
├── .gitignore                 # artifacts and build output for every runner
├── STARTUP.md                 # canonical instructions for any coding agent
├── ADAPTER_REPORT.md          # default runner's evidence and limitations
├── properties.json            # default runner's property catalog
├── adv.json                   # default runner config
├── agent.json                 # optional project-wide session defaults
├── studio.json                # optional default-runner view hints
├── Cargo.toml
├── Cargo.lock                 # Cargo-generated, tracked after dependency setup
├── rust-toolchain.toml
├── vendor/
│   ├── adversary-core/
│   ├── adversary-host/
│   └── adversary-cli/         # target runner entry point only
├── src/
│   ├── main.rs
│   ├── adapter.rs
│   └── invariants.rs          # optional module for multiple checks
├── adapters/
│   └── storage/
│       ├── adv.json
│       ├── properties.json
│       ├── ADAPTER_REPORT.md
│       ├── studio.json        # optional
│       ├── Cargo.toml
│       ├── Cargo.lock
│       └── src/{main.rs,adapter.rs}
└── artifacts/
    ├── default/<run-id>/
    ├── storage/<run-id>/
    └── sessions/<session-id>/session.json
```

Each scaffolded runner is an independent Cargo workspace with one binary and its own lockfile. Named runners use shared path dependencies under `../../vendor/`. In older projects with only `adversary-core`, named runners use that crate’s bundled entry point. Generate a named runner in a sibling temporary directory and publish it once complete, with the same no-overwrite behavior as init. A second init preserves existing work. Legacy default artifact roots and explicit config paths continue to resolve from their actual configs.

`adv adapter add NAME` finds the Git root from the invocation directory and uses the shared files created by `adv init`. It generates the named runner's lockfile offline using the shared toolchain before publishing. The default runner can still be unfinished and does not need a lockfile. If the pinned toolchain or dependency cache is missing, report how to prepare them and leave the name available for retry. On success, print the adapter source path and the named verify command.

## 4. CLI and terminal state machine

Dispatch on the arguments the user **supplied**, before applying parser defaults. Interactive means both stdin and stdout are terminals, CI mode is inactive, and the user has not supplied `--non-interactive`. For this contract, a nonempty `CI` environment value other than `0` or `false` (case-insensitive) activates CI mode.

| Invocation | Interactive | Noninteractive, redirected or CI |
|---|---|---|
| `adv` | Project menu or first-run screen | Print help and exit 0 |
| Bare `adv verify` or `adv test` | Open that command's form | Run default runner, all checks, CLI defaults |
| Bare `adv replay` or `adv shrink` | Select a completed failure, then resolve its runner | Usage error, exit 2, missing failure path |
| Operational command with an explicit flag or positional argument | Validate and execute directly | Same behavior |
| `--help`, `--version`, `init [PATH]`, `adapter add NAME`, `agent`, `studio` | Dispatch directly to the requested operation | Same dispatch. Headless Studio prints its local URL. An interactive agent login in a headless session reports the required setup. |
| Unknown command, flag or conflicting inputs | Usage error with a corrective example | Same error, exit 2 |

Global `--config FILE` before a runner command and `--config FILE` after it both count as explicit input. `--adapter NAME` and `--config FILE` conflict. Default config is `.adv/adv.json`. A named config is `.adv/adapters/NAME/adv.json`. Project-mode invocations use the target repo root as their working directory. Standalone explicit configs also work from their invocation directory. A malformed named runner is listed with its error while healthy runners remain selectable.

| Command | Valid options beyond runner selection and noninteractive mode |
|---|---|
| verify | Repeatable `--property ID`, `--seeds` (10), `--steps` (200), `--seed` (42) |
| test | Repeatable `--property ID`, `--runs` (1000), `--steps` (200), `--seed` (42), `--output DIR`, proposed `--record-workload` |
| replay | Positional `failure.json`, optional `--allow-target-mismatch` |
| shrink | Positional `failure.json`, `--attempts` (500), `--output DIR` |
| studio | Optional `--artifacts DIR` to inspect an exported or CI bundle collection |
| agent | Optional runner and repeatable property selection to scope verify/test across the session |

An explicit output directory resolves from the invocation directory. Its parent must exist. Reject an existing destination even on retry. Defaults come from the command, except that an agent session may supply its budget as explicit options. A direct test with default flags never silently inherits an AI session budget.

```mermaid
stateDiagram-v2
    [*] --> Discover
    Discover --> ProjectMenu
    ProjectMenu --> RunnerPicker: verify or test
    ProjectMenu --> FailurePicker: replay or shrink
    RunnerPicker --> CheckPicker
    CheckPicker --> Options
    FailurePicker --> Options: resolve compatible runner
    Options --> Review: valid request
    Review --> Running: Run
    Review --> Review: Copy CLI command
    Running --> Result
    Result --> ProjectMenu
```

Command-only entry skips the main menu. Back restores the previous form. Changing runner resets property selection to All and clears runner-specific inputs. A malformed catalog or invalid budget keeps the form editable and disables Run. An empty failure picker explains how to create or open a bundle. Replay and shrink display the recorded configuration, seed and property scope as read-only. Prefer the recorded runner hint, then validate provenance. Prompt for a runner when the hint is missing or ambiguous. Direct CLI use requires an explicit runner when the default cannot reproduce a legacy artifact.

Esc before execution exits the form without starting a run. Ctrl-C during execution cancels the child process tree, restores the terminal and returns 130. A successfully published bundle survives an interruption. Discard an unpublished staging directory on safe cleanup or leave it ignored for later inspection. TUI rendering and progress stay out of noninteractive JSON stdout. Result screens offer artifact location, raw diagnostic, and a reproducible command when available.

## 5. SDK and property selection

The host SDK exposes discovery, capability inspection, request resolution, validation, execution and artifact inspection. Use a discriminated request with a runner reference and one command-specific option set from §4. Execution emits progress events and one terminal result with status, exit code, artifact location when published, and diagnostic when available. The TUI and first-party harness call this path. External agents can use CLI JSON and the filesystem contract. A direct target runner continues to use the generic core entry point.

The runner-level capability query is `adv-runner describe --config FILE`. On success it returns a single object of this shape on stdout and exits 0. The example IDs are project-defined and illustrate the planned selection and recording capabilities. Keys, schema version and boolean types are fixed.

```json
{"schema":1,"command":"describe","named_checks":true,"property_ids":["at_most_once_apply","fifo_delivery"],"workload_recording":true,"read_failure_schemas":[1,2],"write_failure_schema":2}
```

Description evaluates static capability metadata without creating simulation state. A new opaque runner returns `named_checks:false` and `property_ids:null`. Enumerable IDs must be unique and in dispatch order. An old binary can lack the query entirely. Cache a description only for the captured runner identity. Revalidate against the built runner at execution if identity changed since the form opened. Preserve the user's selections where valid and require a new review if the resolved scope changed.

The current Rust runner describes opaque All, `workload_recording:false`, and failure schema 1 for reads and writes. The host SDK falls back to opaque All for the recognized legacy unknown-command diagnostic. It reports other nonzero exits and invalid descriptions as errors.

The catalog describes intent. A named-check-capable runner exposes the ordered IDs it actually implements and a way to execute a resolved subset. Derive both enumeration and dispatch from the same ordered registry. Validate catalog and implemented IDs before executing a named-check-capable runner. The adapter's ordinary all-check entry point and subset entry point share check implementations. For a legacy runner expose All only, even if an author has drafted a catalog beside it. Capability inspection of unknown runner code is an execution operation. Studio reads artifacts without building or invoking a runner.

**Resolved selection contract.** Every key is required.

```json
{"mode":"selected","ids":["at_most_once_apply","fifo_delivery"]}
```

Omitting property flags means `{"mode":"all","ids":[…]}` in registry order, or `{"mode":"all","ids":null}` for a legacy opaque adapter. Explicit selection requires at least one unique known ID. Reject duplicates, unknown IDs and explicit selection on an opaque adapter. Resolve IDs into registry order irrespective of flag order. Keep a selection of every ID marked selected if supplied explicitly. Perform selection **before** checking invariants. If several selected checks fail, report the first in registry order. An unselected check cannot mask a selected failure. Run all selected checks on initial state and after each successful action until one fails. Adapter execution errors remain visible for every selection.

Carry the resolved selection through verification, campaign exploration, strict confirmation, replay and every shrink candidate. Never infer historical scope from a current checkout. For a recorded enumerable scope, fail explicitly if it cannot be resolved faithfully on the runner. This is an execution parameter alongside the seed and target config.

## 6. Configuration contracts

All config files use UTF-8 JSON. Adversary owns the field names, types, versions and enums. The scaffold supplies initial configured values. The project author or agent maintains its paths, properties and optional settings. In the following contracts every listed key is required unless marked optional. Reject unknown keys and duplicate object keys in new config formats. Show the file and field path in diagnostics. Versions are integers. Identifiers use the name grammar in §3. Missing optional files give the defaults below. A present malformed file reports an error to its consumer.

### Runner config · adv.json

| Key | Type | Value and validation |
|---|---|---|
| schema | integer | Literal 1, current format |
| target_root | path string | Config-relative or absolute, resolves to Git root |
| runner_manifest | path string | Config-relative or absolute Cargo manifest |
| adapter_root | path string | Base for hashing adapter inputs |
| adapter_inputs | array of strings | Nonempty unique relative regular-file paths below adapter_root. No symlinks in input paths, empty components, dot components or backslashes. |
| lockfile | path string | Actual locked dependency file, hashed independently |
| artifacts_dir | path string | Output root, created as needed for default outputs |
| target_config | JSON value | Target-defined shape, validated by the adapter and preserved verbatim as a JSON value for replay |

The config file limit is 1 MiB. Each provenance input has a 16 MiB limit. New default paths in table order are `..`, `Cargo.toml`, `.`, the generated file list, `Cargo.lock`, `artifacts/default`, and `{}` for target config. For a named runner under `.adv/adapters/storage`, use `../../..`, `Cargo.toml`, `../..`, paths such as `adapters/storage/src/main.rs` plus shared engine inputs, `Cargo.lock`, `../../artifacts/storage`, and `{}`. Include the manifest, config, toolchain, check catalog used for selection, all behavior-affecting modules and bundled engine inputs. The build script expands vendored files individually. Add newly created check source files to the list. Validate a clean target, lockfile and expected source identities before and after the build and execution as the current wrapper does. Tracked submodules are currently unsupported.

### Property catalog · properties.json

```json
{
  "schema": 1,
  "properties": [
    {
      "id": "at_most_once_apply",
      "statement": "The consumer applies each operation ID at most once.",
      "assumptions": ["A retry preserves the operation ID."],
      "source_refs": [{"path": "docs/queue.md", "anchor": "Delivery guarantees"}]
    }
  ]
}
```

`properties` is an ordered array. Each ID is unique within its runner. Statements and assumptions are nonblank strings. Each source has a repository-relative path to a tracked file and an optional nonblank anchor for human navigation. The example path is illustrative. Empty assumptions and source lists are valid, including a user-supplied property without an existing written spec. Report its basis in the adapter report. An empty catalog is valid while authoring. A selectable runner must expose at least one implemented check for execution. Preserve stable IDs across wording edits. A new meaning warrants a new ID. Studio labels a property from a historical catalog only when it can match the recorded revision, otherwise it displays the recorded ID.

New default and named runners start with an empty catalog and list it in their provenance inputs. A catalog can be absent on existing runners. The reader limits the file to 1 MiB and validates each source as a regular file in the target checkout and Git index. The existing all-check commands execute the Rust adapter independently of the catalog.

### Agent defaults · agent.json

```json
{"schema":1,"budget":{"max_rounds":5,"max_wall_seconds":1800,"verify_seeds":10,"test_runs":1000,"steps_per_run":200,"shrink_attempts":500}}
```

The example specifies all keys and default values. All budget fields are positive integers. Apply engine bounds in §7 before starting a session. Round and wall budgets span the session including resumes. A round starts when the agent begins work on a workload change or baseline. Check remaining wall time before invoking a tool and cap the invocation by the remaining time. Account sign-in can happen before session start. Credentials stay in the harness or provider's user-level credential store.

### Studio hints · studio.json

```json
{"schema":1,"action_label_pointer":"/kind","observation_series":[{"label":"Queue depth","pointer":"/queue/depth","unit":"messages"}]}
```

Only `schema` is required. `action_label_pointer` is an optional JSON Pointer into an action. `observation_series` is an optional array of objects containing a nonblank label, a valid JSON Pointer into an observation, and an optional nonblank unit. Absent file or array gives a generic inspector. Missing fields or nonnumeric chart values create gaps. Display exact raw values on inspection. Hints are declarative, have no execution privileges, and do not contribute to deterministic trace identity.

## 7. Engine and command state machines

| State | Transition | Terminal result or next state |
|---|---|---|
| Resolve | Parse config, catalog, selection, budgets and artifact input when required | Invalid or incompatible request → diagnostic, exit 2. Otherwise build. |
| Build | Capture clean provenance, compile the one binary with the pinned runner toolchain and offline locked dependencies. Compare source snapshots. | Dirty checkout, missing dependencies, timeout, zero/multiple binaries or source drift → infrastructure error. Otherwise execute. |
| Initialize seed | Construct fresh state, observe it, run selected checks | Initialization error → infrastructure result with no trace. Initial violation → confirm a zero-action failure. Otherwise choose an action. |
| Choose action | Enumerate concrete legal actions, validate bounds, reject duplicates, canonicalize order, use the current seeded RNG | Empty set → exhausted for this seed. Invalid actions → infrastructure error. Otherwise apply one action. |
| Apply | Step the real target, record action and observation, run selected checks | Violation → stop exploration. Execution error → preserve recorded prefix. Step bound → pass for this seed. Otherwise choose again. |
| Advance campaign | Pass or exhaustion advances to the next deterministic seed | All requested runs finished → budget_complete. First violation → confirmation. First infrastructure error → stop. |
| Confirm test failure | Check provenance and perform two strict replays of the original | Matching results and stable provenance → publish confirmed violation. Drift, replay error or disagreement → publish inconclusive diagnostic. |
| Publish | Write completed payloads, finalize record, publish bundle | Report published path only after completion. I/O failure → infrastructure error. |

Per invocation, seeds/runs are 1–10,000, steps are 1–100,000, attempts are 1–100,000, seed is a u64. Test requires runs × steps ≤ 10,000,000. Verify requires seeds × steps × 3 ≤ 10,000,000. The enabled-action cap is 10,000 per state. Check products with widened arithmetic. Build and execution watchdogs default to 900 and 300 seconds through the wrapper, configurable by positive `ADV_BUILD_TIMEOUT_SECS` and `ADV_TIMEOUT_SECS`. A timeout is infrastructure evidence.

**Verify.** For each seed compare two explorations and one exact-action replay within one process. Identical reports, including matching violations, can verify successfully. Disagreement yields nondeterminism. A separate fresh-process comparison in the adapter guide checks an additional boundary.

**Replay.** Validate bundle contents first. Strict mode requires matching provenance, recorded configuration and selection. Start fresh with the recorded run seed. Reject undecodable, changed-on-decoding or disabled actions as invalid replay. Reproduction requires matching violation ID, class and evidence at the same position, plus matching trace hash in strict mode. A missing violation on the same source yields nondeterminism. With explicit target mismatch permission, only the target commit and patch identity may differ. A changed target completing the prefix cleanly yields pass. Record the identity differences.

**Shrink.** Use today's deletion-based implementation, budgets and statuses. Confirm the input twice in strict mode, preserve legal candidates ending at the same violation ID and class, and confirm the resulting artifact twice. Candidate executions consume the attempt budget. Confirmation runs are outside it. Preserve the candidate's actual evidence and trace hash. Zero actions, an unchanged result, or a budget-limited reduction are valid. Publish a new bundle linked to its source. New check scope propagates through the existing shrink path. Algorithm changes are deferred.

## 8. Artifact format and publication

### Common completion record · run.json

One invocation produces one logical run bundle, potentially containing summaries for many seeds. The host SDK assigns the ID before execution. Default destination is the runner's artifact root followed by the ID. Create a private staging directory on the destination filesystem. After validating and syncing payloads, write the completion record, sync, and publish without overwriting another writer's destination. Readers ignore staging names. Preserve the engine's legacy failure completion marker inside the staged bundle. Keep raw stdout machine-readable for direct CLI use.

| Field | Fixed type and generated value |
|---|---|
| schema | Literal 1 for this record |
| run_id | Lowercase UUID v4, unique per invocation including retries |
| runner | Resolved name, or null for an unrecognized custom config |
| config_path | Nonempty path, repo-relative when available. Display hint for imported data. |
| command | verify, test, replay, shrink |
| started_at, duration_ms | UTC RFC 3339 timestamp, nonnegative integer elapsed milliseconds |
| exit_code | Integer 0, 1 or 2 for a completed operational command |
| status | Command-specific value in the table below |
| property_selection | Resolved object from §5, including inherited scope for replay/shrink |
| files | Unique array of allowed payload basenames. Every named file must exist. |
| source | Null for verify/test. For replay/shrink, object with run_id (UUID or null for legacy) and trace_sha256 (64 lowercase hex digits). |

| Command | Status and exit code | Published payloads |
|---|---|---|
| verify | verified 0, nondeterministic 2, infra_error 2 | summary.json |
| test | budget_complete 0, confirmed_violation 1, inconclusive 2, infra_error 2 | summary.json. Confirmed violations also require failure.json and trace.jsonl. Optional workload.json. |
| replay | reproduced 1, passed 0, invalid_replay 2, nondeterministic 2, infra_error 2 | summary.json. Include trace.jsonl if an execution report has a trace. |
| shrink | deletion1_minimal 0, budget_limited 0, infra_error 2 | summary.json. Both successful statuses include failure.json and trace.jsonl. |

Usage errors, unreadable configs, unavailable input identities, cancellation and failures before a writable destination or resolved selection exists may produce only stderr and an exit code. Never invent provenance or a failure file. A session can record such a blocker without a run link. A failure observed in test is provisional until confirmation. If persistence fails after execution, report the write error and avoid advertising a completed destination.

### Payload contracts

The following shorthand specifies required JSON keys. `T?` denotes a nullable value, `T[]` an array, `json` an adapter-defined JSON value, `count` a nonnegative integer, and `hash` 64 lowercase hexadecimal characters. Quoted enum values in §7–8 use their snake_case wire spelling. All reported measurements are generated by the runner.

```text
Provenance = {engine_version:string, target_commit:string, target_patch_sha256:hash,
              adapter_sha256:hash, lock_sha256:hash, toolchain:string}
RunConfig  = {master_seed:u64, runs:count, max_steps:count}
Violation  = {id:string, class:string, message:string, evidence:json}
Error      = {message:string}
Trace      = {initial:json, steps:[{action:json, observation:json}]}
Outcome    = pass | exhausted | violation | invalid_replay | nondeterministic | infra_error
RunSummary = {run_seed:u64, outcome:Outcome, steps_executed:count, trace_sha256:hash?,
              violation:Violation?, error:Error?}
RunReport  = {run_seed:u64, outcome:Outcome, trace:Trace, violation:Violation?, error:Error?}
Campaign   = {config:RunConfig, target_config:json, runs:RunSummary[], steps_executed:count,
              failing_run:RunReport?}
Replay     = {outcome:Outcome, reason:string, identity_changes:string[], trace:Trace,
              violation:Violation?}
```

The Git commit is a full lowercase 40- or 64-character Git object ID. Toolchain, engine version, violation ID and class are nonempty. Preserve u64 integers losslessly, including in browsers and copied commands. Use the Rust canonical trace hash, which covers the initial state and all ordered steps. Hashing the raw JSONL bytes yields a different contract.

**summary.json.** Reuse the current per-command report fields, persisting the verify and replay JSON currently printed to stdout. Every form below includes `schema:1` and the corresponding `command`. Fields listed per row are additional required keys. Support readers for existing summary fixtures separately.

| Form | Fields |
|---|---|
| Verify success | status = verified, scope = single_process, provenance:Provenance, config:RunConfig, target_config:json, verification:{seeds:[{run_seed:u64,outcome:Outcome,steps_executed:count,trace_sha256:hash}]} |
| Test result | status, provenance:Provenance, config:RunConfig, target_config:json, runs_started:count, steps_executed:count, elapsed_seconds:number, runs:RunSummary[], infrastructure_failure:RunReport? |
| Test inconclusive | status = inconclusive, confirmed = false, reason:string, provenance_at_start:Provenance, campaign:Campaign, confirmation_reports:Replay[] |
| Replay result | failure:string (input path), current_provenance:Provenance, report:Replay |
| Shrink result | source_failure:string, source_trace_sha256:hash, provenance:Provenance, original_actions:count, minimized_actions:count, attempt_budget:count, attempts:count, status, elapsed_seconds:number |
| Handled command error without a normal report | status = infra_error or nondeterministic as applicable, error:Error |

**failure.json.** Version 1 has exactly `schema`, `provenance`, `master_seed`, `run_seed`, `config`, `actions`, `violation`, `trace_sha256` and `trace_file`. The seeds are u64, config is the recorded target JSON, actions is an ordered array of JSON values, violation and provenance use the types above, and trace_file is the literal `trace.jsonl`. New failure schema **2** adds required `property_selection` and sets schema to 2. Write v2 for new capable runners, including when all checks ran. Read v1 using legacy all-check semantics. A wrapper driving an old runner may index its v1 output with a new run record carrying opaque All. Replay always uses the bundle's recorded config. Cross-check new run and failure records for matching selections.

**trace.jsonl.** Line one is exactly an initial record with `kind:"initial"` and `observation:json`. Each later line contains `kind:"step"`, `action:json`, `observation:json`. A zero-action trace still has its initial line. Reject missing, duplicate or misplaced initial records, invalid JSON, excess steps, mismatched failure actions, or a canonical hash mismatch. Cap files at the current 64 MiB per bundle file and enforce engine step bounds. Enforce existing file and path validation before deserializing. Summary-only runs supply no step timeline.

**workload.json.** Optional measurement contract for `test --record-workload`, separate from the deferred feedback algorithm. Required keys are `schema:1`, `runs_observed:count`, `steps_observed:count`, `action_counts:{[label]:count}`, `unclassified_steps:count`, `scenario_hits:{[scenario_id]:count}`. Measure successfully recorded actions on the original test executions, excluding verification, replay and shrink. Each action gets at most one adapter-provided label. Unlabelled actions contribute to unclassified_steps. Sum of action counts plus unclassified steps equals steps observed. A declared scenario counts at most once per seed run, with zero for declared but unreached scenarios. An empty map means no declared signals. Show the denominator. Current runs without this file have unknown workload measurements. Keep probes observational and deterministic. Their values never steer the scheduler in this release.

## 9. Agent sessions and recovery

The portable skill hands an agent the guide, project brief, scope, CLI, exit-code meanings and artifact paths. Any harness with repo access and a shell can perform the workflow. Sessions add a history across commands. Opening or replaying a bundle requires neither a session nor model access.

`adv agent` starts an optional Pi-based integration with the same instructions and validated SDK requests. Load project settings, selected runner and properties, the latest relevant session and completed artifact summaries. Offer the provider's supported subscription/account sign-in or API-key flow. Resolve credentials through the user's harness or environment. Keep secrets and provider tokens outside configs, logs and artifacts. Report unavailable integrations and expired credentials at the agent entry point. Pi's extension and RPC interfaces are the initial integration boundary. A fork can be evaluated if a concrete runtime requirement calls for one. [Pi extensions](https://docs.pi.dev/latest/extensions) · [Pi RPC](https://docs.pi.dev/latest/rpc) · [Provider authentication](https://docs.pi.dev/latest/models)

### Session state machine

| State or event | Action and next state |
|---|---|
| Start | Fix runner, property scope and budget. Allocate session ID and wall-clock deadline. Check a new or resumed session has a single writer. |
| Prepare | Read context and existing implementation, checkpoint authorized changes, verify the exact revision. Unsupported simulation, auth failure, build failure or verification disagreement → blocked with evidence. |
| Explore | Run a bounded test with resolved options. On confirmed violation, replay and triage it and optionally shrink. Record inconclusive or infrastructure results explicitly. |
| Review round | Link completed commands. Record hypothesis, change and observed result. Continue only while within scope and budget. Current manual/agent interpretation of evidence supplies the next workload. |
| Finish | Report confirmed_violation for a confirmed in-scope violation, budget_complete at a round/time boundary, blocked on an unresolved dependency or inconclusive result, cancelled on user stop. Record a harness/checker defect in the round and correct it before making a target-defect claim. |
| Interruption | Preserve previously published bundles. Resume a running or blocked session explicitly with the same scope and remaining deadline. Recover stale writer ownership only after establishing the previous process stopped. An expired deadline closes the session as budget_complete. |

### session.json

```json
{
  "schema": 1,
  "session_id": "1fe55354-715a-4010-b5ab-56463cafdef4",
  "runner": "default",
  "started_at": "2026-11-29T10:00:00Z",
  "budget": {"max_rounds":5,"max_wall_seconds":1800,"verify_seeds":10,"test_runs":1000,"steps_per_run":200,"shrink_attempts":500},
  "property_selection": {"mode":"selected","ids":["at_most_once_apply"]},
  "property_ids": ["at_most_once_apply"],
  "status": "running",
  "rounds": [
    {"number":1,"hypothesis":"Retry after restart may be unexercised.","change":"Baseline workload.","run_ids":[],"result":""}
  ]
}
```

One session covers one discovered runner. Required keys and types are shown above. IDs and start times use the run-record formats. Budget and selection are resolved snapshots. `property_ids` equals the resolved IDs, or null for opaque All. The repeated list supports simple session readers and must agree with the selection. Each round has a consecutive number from 1, three strings and a list of completed run IDs in execution order. Result may be empty while a round is in progress. Use an optional nonblank `reason` string at session level, required for blocked or cancelled. The status enum is running, confirmed_violation, budget_complete, blocked or cancelled. Publish session updates by atomic replacement. Before launch atomically set optional session field `pending_run` to `{round:count,run_id:UUID}`, referencing the current round with the ID reserved by the SDK. After publication add the ID to that round once and remove pending_run in a single update. On resume, link an already published run once. If its process has stopped without publication, record the interruption and use a fresh ID for an explicit retry. Reopening a sealed successful or cancelled session is a new session. Concurrent inspections are read-only. An imported session may reference runs unavailable on the local machine.

## 10. Studio discovery and view state machine

`adv studio` starts a local, loopback-bound read-only server. Open the browser on an interactive desktop and print the URL. In headless mode print the URL. Scan configured artifact roots and the session root, or scan the explicit import directory without requiring a target repo. Deduplicate nested roots by canonical path. Load summaries for lists and load large payloads when selected. Filesystem notifications trigger rescan of the affected bundle. A refresh must also work without notifications.

| Reader state | Evidence | Display or transition |
|---|---|---|
| Discovering | Staging directory or incomplete new-format publication | Skip staging. On publication, validate the completion record and declared payloads. |
| Indexed | Supported run record and consistent summary | Filter by runner, command, commit, status and reported property IDs. Display opaque legacy scope as All (IDs unavailable). |
| Summary | Successful campaign, verify result or diagnostic with no standalone trace | Display actual counts, seed outcomes, scope or confirmation diagnostics. Missing metrics display as unavailable. |
| Failure / replay | Valid trace and associated report | Timeline from initial observation, action details and structural state diff at each step. Show terminal evidence and source identity. A zero-action failure selects initial state. |
| Shrink comparison | Reduced bundle and available compatible input | Compare original/reduced lengths, evidence and actions. Resolve source UUID first. For legacy lookup, match hash and provenance, and show ambiguity if multiple matches remain. |
| Session | Valid session record | Show scope, rounds, linked runs, budget and recorded interpretation. Surface missing links individually. |
| Unsupported | Valid JSON with an unknown schema | Offer bounded raw inspection and identify the version. Disable specialized interpretations and replay shortcuts until validated. |
| Damaged | Missing declared file, invalid hash, oversized file or malformed recognized record | Show affected path and reason. Keep other runs browsable. |

For legacy failures, use the current failure completion marker and Rust bundle loader. For a legacy confirmed test or shrink summary arriving before its failure marker, postpone indexing as complete. After an explicit rescan, show an incomplete-bundle diagnostic if the marker is still absent. Legacy summary-only test outcomes and inconclusive summaries can stand alone. A synthetic golden summary has its own kind and must retain its synthetic label. An unsupported new record must not be silently reinterpreted as legacy. Duplicate run IDs with differing content are conflicts. Keep both locations available for diagnosis and avoid guessing at parent links.

Use validated logical fields to choose a view. Action, observation, target config and evidence remain arbitrary JSON. Render scalars directly, arrays in order and objects with expandable keys. Distinguish missing keys, explicit null, and removed values in a diff. Optional hints can add labels and charts wherever fields resolve. Studio must bound parsing, avoid following symlinks outside a selected root, escape artifact strings and treat historical paths as display data. Provide replay commands for compatible local inputs. Inspection never executes a target or sends artifacts to a provider.

## 11. Compatibility, rollout and acceptance

Introduce read support before new writers. Existing `.adv/adv.json`, explicit configs and v1 failures remain usable. New scaffold files arrive through new init or explicit named-runner creation. Opening a project performs read-only discovery. A wrapper delegating to an older runner sends only flags that runner understands. Ordinary all-check runs continue through the existing entry point. Reject unavailable capabilities such as check selection or workload recording before launching the campaign. Implement capability discovery as an explicit machine-readable runner description in new binaries, with legacy fallback only for a recognized unsupported description command. A permission error, failed build or malformed description is a diagnostic.

| Delivery slice | Acceptance evidence |
|---|---|
| Shared request model, discovery and integrated TUI | Bare interactive adv opens the picker, bare test/verify open forms, bare replay/shrink open the failure picker. Flagged and piped commands never wait for input. Copying a request preserves runner, filters, seed, limits and output semantics, including paths with spaces. Cancelling restores the terminal. |
| Multiple properties and multiple simulations | Two properties share one adapter. Put an unselected failing check first and verify that selecting the second still evaluates it. A named runner sees only its own catalog. Switching runners resets selection. Invalid IDs, an empty explicit selection, unavailable checks and traversal names fail before simulation. |
| Persistence and backward compatibility | A v2 selected-scope failure survives strict replay and the existing shrinker. A v1 golden failure loads and replays with historical scope. Tampered traces, incomplete writes and unknown versions remain distinguishable. Two concurrent writers to one explicit destination produce at most one completed bundle. |
| Studio | Open a passing summary, a zero-action failure, the duplicate-apply fixture, an inconclusive diagnostic and a budget-limited shrink. Exercise missing source bundle, corrupt sibling, max-u64 seed, stale view pointer, and offline CI import. All usable runs remain inspectable. |
| Agent interoperability | A guide-only external agent and the Pi integration can issue equivalent bounded requests. Confirm matching trace hashes for identical deterministic inputs. Different run IDs and timing values are expected. Expired credentials, exhausted time, interrupted writers and stale links yield recoverable diagnostics. |
| Operational edges | Exercise missing manifest/lockfile, dirty checkout, source drift during build or confirmation, multiple binaries, watchdog expiry, zero legal actions, duplicate actions, initialization error, unsupported submodule, and full or unwritable artifact storage. Distinguish an infrastructure error from a confirmed correctness violation. |

### Source of truth for existing behavior

- CLI defaults, persisted test/shrink summaries and replay/verify stdout payloads. [Runner CLI](crates/adversary-cli/src/runner.rs)
- Wrapper build, delegation and single-binary resolution. [Global CLI](crates/adversary-cli/src/main.rs)
- Current simulation, determinism and reproduction contracts. [Engine](crates/adversary-core/src/engine.rs) · [Verification](crates/adversary-core/src/verify.rs) · [Replay](crates/adversary-core/src/replay.rs) · [Shrinking](crates/adversary-core/src/shrink.rs)
- Current config, artifact validation and clean source identity. [Config](crates/adversary-host/src/config.rs) · [Failure type](crates/adversary-core/src/artifact.rs) · [Bundle storage](crates/adversary-host/src/storage.rs) · [Provenance](crates/adversary-host/src/provenance.rs)
- Generated setup instructions and a real on-disk test fixture. [Startup guide](crates/adversary-cli/templates/STARTUP.md) · [Golden failure](examples/fixture/tests/golden/duplicate_apply/failure.json)
