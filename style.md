# Adversary Rust style

Adapted from [TigerStyle](https://github.com/tigerbeetle/tigerbeetle/blob/main/docs/TIGER_STYLE.md). New crates inherit [workspace lints](Cargo.toml) with `[lints]` and `workspace = true`.

## Layout and names

- Use [rustfmt](rustfmt.toml). Indent with four spaces and target 100 columns. Separate logical phases with one blank line. Keep related statements together.
- Use [domain names](domain.md). Spell out counts, limits and units, e.g. `run_seed`, `max_steps`, `duration_ms`. Bind values near first use.
- Write `// Sentence.` comments for invariants, ordering and trade-offs. Explain why.
- Limit functions to [70 lines](clippy.toml) by Clippy’s count. It skips blank lines and comments and does not check closures separately.

## Control flow and safety

- Give each lifecycle one owner. Store state-specific data in enum variants. Match every domain variant explicitly so new states force a decision.
- Keep branching in the caller. Extract named operations with explicit inputs. Use `let … else` for early exits and `?` for error propagation.
- Use loops for ordered effects and early stops. Keep iterator chains for simple transformations. Bound work and define the outcome at each limit.
- Validate sizes before allocation. Use checked arithmetic or widen before multiplying. Use `TryFrom` for narrowing.
- Return typed errors for external failures. Reserve assertions and `expect` for internal invariants. State the invariant and keep assertions free of side effects.
- **Unsafe Rust is forbidden** across workspace targets, including tests and build scripts. Use safe APIs. Keep OS operations in the host.
- Return exit codes from the CLI. Handle must-use results. Remove `dbg!`, `todo!` and `unimplemented!` before review.

## Preserve replay

- The engine canonicalizes legal actions and chooses with the seeded RNG. Preserve semantic order.
- Start each run fresh. Apply one action per step. Observe and check read-only at initialization and after each step. Report the first failure in documented order.
- Keep clocks, I/O and cancellation in the host. Preserve recorded steps on errors. Publish complete artifacts without overwriting evidence.

## Check the change

Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked` and `cargo test --workspace --locked`. Test the changed boundary and follow [replay and host checks](AGENTS.md#check-the-behavior-you-changed).
