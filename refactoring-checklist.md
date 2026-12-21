# Refactoring checklist

Back to [README](README.md).

## Incremental cleanup sequence

Work incrementally and keep CI green after every step. Enabling `[workspace.lints]` with `-D warnings` across a large legacy workspace on day one produces hundreds of diagnostics. Ratchet adoption one crate at a time.

1. Inventory crates and modules. Write a one-line note for each crate and top-level module saying what it owns.
2. Pin the toolchain and formatting first. Copy [rust-toolchain.toml](rust-toolchain.toml), [rustfmt.toml](rustfmt.toml), [clippy.toml](clippy.toml), and [scripts/check-structure.py](scripts/check-structure.py) into the workspace root. Enable `cargo fmt --all --check` and baseline `cargo clippy` in CI.
3. Add [workspace-lints.toml](workspace-lints.toml) to the root `Cargo.toml` without adding `[lints] workspace = true` to legacy crates yet. Opt every new crate in immediately so new code starts clean.
4. Fix compile-time traps. Collapse scattered `tests/<name>.rs` binaries into `tests/integration/main.rs` (with `pub(crate)` helpers in `support.rs`) and run `cargo build --timings` to spot real rebuild bottlenecks.
5. Simplify crate boundaries. Merge crates that exist only for folder organization and move fast-changing domain logic out of leaf crates so routine edits stay in one crate.
6. Break up oversized files and grab-bags. Split monolithic `lib.rs` files into thin module declarations plus domain files, and move code out of `utils.rs`, `common.rs`, `misc.rs`, and ticket-named files into cohesive domain modules.
7. Ratchet crates into `[lints] workspace = true` one crate at a time. Clean up production `.unwrap()` calls, `pub` leaks, and `#[cfg]` placement inside that crate before flipping it on. Avoid spamming `#[expect]` across hundreds of legacy lines, because `#[expect]` fails inside macro expansions and turns into an `unfulfilled_lint_expectations` error whenever a future Clippy upgrade tightens a lint.

## Pre-merge review checklist

Run through these checks before opening a pull request or finishing an agent-authored change. For a shorter standalone list, see [Agent contract](agent-contract.md).

- Did this routine feature stay inside one crate, or does a new crate meet an observable trigger in [Crates and workspaces](crates-and-workspaces.md)?
- Did the code extend an existing domain module, avoiding grab-bags, parallel duplicates, and ticket-named files ([Modules and layout](modules-and-layout.md), [Naming and types](naming-and-types.md))?
- Are `lib.rs` and parent modules still free of business logic, with generated code and `#[cfg]` gates isolated ([Modules and layout](modules-and-layout.md))?
- Are new errors typed appropriately for libraries vs. binaries, and are there zero new `.unwrap()`, `panic!()`, `todo!()`, or `unreachable!()` calls in non-test code ([Errors and panics](errors-and-panics.md))?
- Are inputs borrowed before cloning, locks dropped before `.await`, and any `unsafe` blocks backed by `#[expect(unsafe_code, reason = "...")]` and a `// SAFETY:` comment ([Code and concurrency](code-and-concurrency.md))?
- Do new integration tests live under `tests/integration/` with `pub(crate)` helpers in `support.rs`, avoiding extra top-level `tests/*.rs` binaries ([Tests and tooling](tests-and-tooling.md))?
- Do comments explain only non-obvious constraints or intent, and were stale comments updated or removed ([Documentation](documentation.md))?
- Do `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --document-private-items`, `cargo test --workspace`, `cargo test --doc`, and `python3 scripts/check-structure.py` pass cleanly ([Tests and tooling](tests-and-tooling.md))?
