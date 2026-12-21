# Refactoring checklist

Back to [README](README.md).

## Incremental cleanup sequence

Work incrementally and keep CI green after every step.

1. Inventory crates and modules. Write a one-line note for each crate and top-level module saying what it owns.
2. Pin tooling and enable baseline lints. Copy [rust-toolchain.toml](rust-toolchain.toml), [rustfmt.toml](rustfmt.toml), [clippy.toml](clippy.toml), and [workspace-lints.toml](workspace-lints.toml) into the workspace root. Run `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings`. Use `#[expect(..., reason = "...")]` on legacy violations so new code cannot add more.
3. Fix compile-time traps first. Collapse scattered `tests/<name>.rs` binaries into `tests/integration/main.rs` and run `cargo build --timings` to spot real rebuild bottlenecks.
4. Simplify crate boundaries. Merge crates that exist only for folder organization and move fast-changing domain logic out of leaf crates so routine edits stay in one crate.
5. Break up oversized files and grab-bags. Split monolithic `lib.rs` files into thin module declarations plus domain files, and move code out of `utils.rs`, `common.rs`, `misc.rs`, and ticket-named files into cohesive domain modules.
6. Tighten privacy and error handling. Change unneeded `pub` items to `pub(crate)`, replace production `.unwrap()` calls with `?` or justified `.expect(...)`, and move `#[cfg]` gates to module boundaries.
7. Ratchet lints over time. Turn on `clippy::unwrap_used` and `unreachable_pub` (plus `missing_docs` on externally published libraries) crate by crate as each module gets cleaned up.

## Pre-merge review checklist

Run through these checks before opening a pull request or finishing an agent-authored change.

- Did this routine feature stay inside one crate, or does a new crate meet an observable rule in [Crates and workspaces](crates-and-workspaces.md)?
- Did the code extend an existing domain module, avoiding grab-bags, parallel duplicates, and ticket-named files ([Modules and layout](modules-and-layout.md), [Naming and types](naming-and-types.md))?
- Are `lib.rs` and parent modules still free of business logic, with generated code and `#[cfg]` gates isolated ([Modules and layout](modules-and-layout.md))?
- Are new errors typed appropriately for libraries vs. binaries, and are there zero new `.unwrap()` or `todo!()` calls in non-test code ([Errors and panics](errors-and-panics.md))?
- Are inputs borrowed before cloning, locks dropped before `.await`, and any `unsafe` blocks backed by a `// SAFETY:` comment ([Code and concurrency](code-and-concurrency.md))?
- Do new integration tests live under `tests/integration/`, avoiding extra top-level `tests/*.rs` binaries ([Tests and tooling](tests-and-tooling.md))?
- Do comments explain only non-obvious constraints or intent, and were stale comments updated or removed ([Documentation](documentation.md))?
- Do `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` pass cleanly ([Tests and tooling](tests-and-tooling.md))?
