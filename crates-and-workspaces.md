# Crates and workspaces

Back to [README](README.md).

## Single-crate default

Default to one crate per deployable program or library. Use modules to organize code inside that crate. A crate boundary adds a public API surface, orphan-rule limits for traits, and extra manifest wiring. Pay that cost only when a concrete build or sharing need calls for it.

Monorepo build systems like Bazel encourage tiny crates because each crate maps to a small cached build target. In Cargo, splitting a normal application into many tiny crates slows development because routine features end up editing several crates and rebuilding everything downstream.

## Crate split criteria

You **MUST** introduce a new crate only when at least one of these observable conditions holds today.

| Condition | Why it needs a crate |
| --- | --- |
| Proc macros | Rust requires `proc-macro = true` targets to live in their own crate. Keep `macro_rules!` in the main crate. |
| Shared across two or more targets today | Two or more binaries or deployable packages in the workspace already need the same code. |
| Independent release or publish cycle | The code ships on crates.io or an internal registry on its own version line. |
| Measured compile bottleneck | `cargo build --timings` confirms a heavy, slow-changing subsystem dominates incremental rebuilds. |

When you create a proc-macro crate, keep it as a thin shim that delegates helpers cleanly so edits across the macro crate and its caller stay tiny.

## Invalid crate splits

You **MUST NOT** add a crate for folder organization, for speculative future reuse, for a single ticket or feature, or to mirror team boundaries. When code is optional at compile time, prefer Cargo features over a separate crate.

## Workspace dependency depth

When a workspace has multiple crates, you **SHOULD** keep workspace-member dependency depth to 2 hops by default and 3 hops at most. Count edges between workspace crates only, ignoring external dependencies.

```text
app-cli --> app-core                 (depth 2, preferred)
app-web --> app-models --> app-core  (depth 3, upper limit)
```

Put stable, low-churn code at the leaves (wire formats, parsers, low-level protocol code). Keep fast-changing product logic and volatile domain workflows near the top. Avoid moving rapidly changing domain types into a leaf crate, because every field change forces edits and rebuilds across every consumer crate.

Run `python3 scripts/check-structure.py --diff-base main` to see how many crates a branch modified.

## Workspace manifest setup

Use one root `Cargo.lock` (commit `Cargo.lock` for applications and deployable workspaces). Declare shared dependency versions once in `[workspace.dependencies]`. On Edition 2024, Cargo uses feature resolver `3` by default, which is MSRV-aware and prevents dev-dependency or build-dependency features from leaking into normal builds.

```toml
# Cargo.toml at the workspace root
[workspace]
resolver = "3"
members = ["crates/*"]

[workspace.package]
edition = "2024"

[workspace.dependencies]
serde = "1"
tokio = "1"
```

Member crates inherit versions and select the exact features they need. Keep `default-features = false` in the member manifest so another member can still opt into default features without re-declaring the version.

```toml
# crates/app-cli/Cargo.toml
[package]
name = "app-cli"
version = "0.1.0"
edition.workspace = true

[dependencies]
serde = { workspace = true, features = ["derive"] }
tokio = { workspace = true, features = ["rt-multi-thread", "macros"] }
```

## Minimum supported Rust version

Set `rust-version` in `[workspace.package]` only when your project deliberately maintains and tests a minimum supported Rust version. Under resolver `3`, Cargo downgrades dependency versions to match `rust-version`, and `clippy::incompatible_msrv` rejects standard library APIs newer than that version. If you pin `rust-version`, test against it in CI (`cargo +<msrv> check --workspace`). If you always build on the pinned toolchain in [rust-toolchain.toml](rust-toolchain.toml), omit `rust-version`.

## Dependencies and compile speed

Crate layout is only one part of build speed. Apply these practices to keep incremental builds fast as a project grows.

- **SHOULD** keep Cargo features additive and positively named (`metrics`, `tls`) so enabling any combination compiles cleanly. [workspace-lints.toml](workspace-lints.toml) enforces `negative_feature_names` and `wildcard_dependencies` automatically.
- **SHOULD** test optional feature boundaries in CI so workspace feature unification cannot hide missing imports or dependencies.

```bash
cargo clippy --workspace --no-default-features -- -D warnings
cargo clippy -p my-crate --all-targets -- -D warnings
```

- **SHOULD** check whether a small helper fits in 20 lines of standard library code before pulling in a new crate and its transitive dependencies.
- **SHOULD** watch proc-macro and heavy generic monomorphization costs. On cold boundaries like startup wiring or plugin registries, `dyn Trait` often compiles faster than deeply nested generic parameters.
- **MAY** configure a faster linker (`lld` or `mold`) and tune `[profile.dev]` (for example `debug = "line-tables-only"`) in local or workspace Cargo config when link times dominate.
- **SHOULD** audit licenses, advisories, and duplicate dependency versions in CI with `cargo-deny` when a workspace grows large.
