# Working on Adversary

These instructions apply throughout this repository. Read the relevant section of [adv-spec.md](adv-spec.md) before changing product behavior. Use [tasks.md](tasks.md) to record progress on the work you take on. Distinguish the shipped Rust runner from proposed interfaces when writing examples or changing callers.

## Keep state explicit

- Give each lifecycle one owner. Represent mutually exclusive states with an enum and put state-specific data in its variants. For example, a running session owns a pending run ID, while a blocked session owns its reason. Independent facts can remain independent fields.
- Put the transition where the state changes. Match exhaustively on valid states and events. Return a typed error for invalid external input. Use assertions for internal invariants you can justify, such as a confirmed run having a violation. Keep assertions free of side effects.
- Write ordinary functions with clear inputs, outputs and bounded work. Name counts, units and limits explicitly, such as `max_steps` and `duration_ms`. Validate counts and lengths before allocation. Use checked or widened arithmetic for products and conversions.
- Keep the common path readable and give edge cases explicit outcomes. Introduce a trait when it represents a real boundary. A small function taking a value is usually enough to pass a clock reading, budget or already-read bytes.

These conventions draw on TigerStyle's use of simple control flow, bounded work and assertions. [TigerStyle](https://github.com/tigerbeetle/tigerbeetle/blob/main/docs/TIGER_STYLE.md)

## Keep simulation decisions reproducible

The engine owns action selection, seeded randomness and execution order. For the same source identity, seed, target configuration and check scope, two executions must produce the same ordered actions, observations, outcome and canonical trace hash.

| Boundary | Inputs and responsibilities |
|---|---|
| Deterministic core | Accept ordinary values. Validate budgets, canonicalize legal actions, apply transitions, check properties and construct traces. Use the existing seeded RNG and canonical serializer. |
| Target adapter | Create fresh target state per run, enumerate finite legal actions and apply exactly one chosen action. Keep observations and checks read-only. Drive real target APIs through controllable seams for time, delivery, storage and other effects. |
| Host wrapper | Own filesystem, environment, console, process, network, OS entropy, wall clock and cancellation. Capture external inputs, validate them and pass data inward. Route runtime effects through the existing host module or a narrow integration-specific wrapper. |

A retry timer illustrates the boundary. A target adapter can represent expiry as a legal action over a logical deadline. The engine records the selected action and replay applies it again. The host watchdog can terminate a stuck runner using real elapsed time. Treat that timeout as an infrastructure failure. Moving a wall-clock read into a wrapper and then consulting it to choose a simulated action still makes replay depend on the machine.

- Keep OS scheduling, directory listing order, randomized map iteration, output paths, timestamps and generated run IDs out of check priority and trace identity. Canonicalize unordered collections where their order becomes observable. Preserve order where it is part of target semantics.
- Check the initial state and each completed step. Route exploration, verification, replay and shrink through the same adapter semantics. When adding check selection, carry the resolved scope into every fresh instance. Keep the first failing selected check in documented order.
- Keep Cargo invocation, provider calls, UI rendering and future adapter transports on the host side. Report transport failures as infrastructure errors. If a mutating request loses its reply, treat its outcome as unknown. Recover from a known state before retrying.
- Validate input versions, sizes, provenance and trace identity at the boundary. Preserve the distinction between a property violation, an illegal replay action and a failed host operation. Publish complete artifacts without overwriting evidence from another run.

Current implementations show the boundaries in practice. [Engine](crates/adversary-core/src/engine.rs) · [Adapter](crates/adversary-core/src/adapter.rs) · [Host](crates/adversary-core/src/host.rs) · [Canonical encoding](crates/adversary-core/src/canonical.rs)

## Check the behavior you changed

Use the pinned Rust toolchain. For Rust changes, start with the affected crate or fixture. Use `cargo fmt --all -- --check` for formatting and `cargo test --workspace --locked` for workspace integration. When changing deterministic behavior, compare repeated executions and exact replay, including an initial-state failure or illegal action when relevant. Use the existing golden fixture to check compatibility. Explain any intentional wire-format or hash change and cover the old reader path.

For host changes, exercise the relevant partial failure, such as cancellation, an existing destination or an interrupted write. Record the command and outcome with the completed task. If a check could not run, record that explicitly. [Golden fixture](examples/fixture/tests/golden.rs) · [CLI integration tests](examples/fixture/tests/cli.rs)
