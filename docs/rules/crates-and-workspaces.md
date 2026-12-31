# Crates and workspaces

Back to [README](../../README.md) · [Agent contract](../../agent-contract.md) · [Philosophy](../philosophy.md) · [Deterministic guardrails](../guardrails.md) · [Domain profiles](../profiles.md) · [Adoption](../adoption.md)

## Single-crate default

Default to one crate per deployable program or library. Use modules to organize code inside that crate. A crate boundary adds a public API surface, orphan-rule limits for traits, and extra manifest wiring. Pay that cost only when a concrete build or sharing need calls for it.

Splitting a normal application into many tiny crates slows development in Cargo because routine features end up editing several crates and rebuilding everything downstream.

## Crate split criteria

You **MUST** introduce a new crate only when at least one of these observable conditions is already true.

| Condition | Reason |
| --- | --- |
| Proc macros | Rust requires `proc-macro = true` targets to be in their own crate. Keep `macro_rules!` in the main crate. |
| Already shared across two or more targets | Two or more binaries or deployable packages in the workspace already need the same code. |
| Independent release or publish cycle | The code ships on crates.io or an internal registry on its own version line. |
| Measured compile bottleneck | `cargo build --timings` confirms a heavy, slow-changing subsystem dominates incremental rebuilds. |
| Async I/O beside synchronous code | Async I/O would otherwise force the [`async` profile](../profiles.md#crates-that-need-async) onto a synchronous crate. One consumer is enough. |

When you create a proc-macro crate, keep it as a thin shim that delegates to helpers, so that edits to the macro crate and its caller are small.

## Invalid crate splits

You **MUST NOT** add a crate for folder organization, for speculative future reuse, for a single ticket or feature, or to mirror team boundaries. When code is optional at compile time, prefer Cargo features over a separate crate.

## Workspace dependency depth

When a workspace has multiple crates, you **SHOULD** keep workspace-member dependency depth to 2 hops by default and **MUST** stay within 3 hops at most (enforced in [Deterministic guardrails](../guardrails.md)). Count edges between workspace crates only, ignoring external dependencies.

```text
app-cli --> app-core                              (1 hop)
app-web --> app-models --> app-core               (2 hops, the default limit)
app-web --> app-api --> app-models --> app-core   (3 hops, the upper limit)
```

Put stable, low-churn code at the leaves (wire formats, parsers, low-level protocol code). Keep fast-changing product logic and volatile domain workflows near the top. Avoid moving rapidly changing domain types into a leaf crate, because every field change forces edits and rebuilds across every consumer crate.

Use `cargo rsg check --diff-base main` to see which workspace crates a branch modified (see [Adoption](../adoption.md)).

## Workspace manifest setup

Use one root `Cargo.lock` and commit it for applications and deployable workspaces. Declare shared dependency versions once in `[workspace.dependencies]`. On Edition 2024, Cargo uses feature resolver `3` by default, which is MSRV-aware and prevents dev-dependency or build-dependency features from leaking into normal builds.

```toml
# Cargo.toml at the workspace root
[workspace]
resolver = "3"
members = ["crates/*"]

[workspace.package]
edition = "2024"

[workspace.dependencies]
serde = { version = "1", default-features = false }
tokio = { version = "1", default-features = false }
```

Every non-exempt workspace member **MUST** inherit workspace lints with `[lints] workspace = true` (enforced in [Deterministic guardrails](../guardrails.md)).

Every runtime dependency whose `default` feature is not empty **MUST** set `default-features = false`, and each crate selects the exact features it needs (enforced in [Deterministic guardrails](../guardrails.md)). For an inherited dependency, set it in `[workspace.dependencies]`. Cargo does not let a member turn defaults off when the workspace entry leaves them on.

```toml
# crates/app-cli/Cargo.toml
[package]
name = "app-cli"
version = "0.1.0"
edition.workspace = true

[lints]
workspace = true

[dependencies]
serde = { workspace = true, features = ["derive"] }
tokio = { workspace = true, features = ["rt-multi-thread", "macros"] }
```

## Publish setting

Every crate with a library target, including a proc-macro crate, **MUST** set `publish = false` or `publish = true` (enforced in [Deterministic guardrails](../guardrails.md)). Cargo publishes a crate by default, so an internal library that says nothing would count as public and be allowed to use `dyn Trait`.

```toml
[package]
name = "app-core"
version = "0.1.0"
edition = "2024"
publish = false
```

## `clippy-checks` entries

The default Clippy pass builds the workspace with every member's features unified, so it can pass while a narrower build is broken. You **SHOULD** declare a [`clippy-checks`](../adoption.md#extra-clippy-passes) entry for each such build that you ship or that users can select.

- A crate must build on its own, without features that other members switch on for a shared dependency.
- An optional dependency is off by default.
- Some code compiles only with an opt-in Cargo feature.
- The workspace must build with `--no-default-features`.

A `library` crate already gets `--no-default-features` and `--all-features` passes (see [Domain profiles](../profiles.md#library)).

## Minimum supported Rust version

Set `rust-version` in `[workspace.package]` only when your project maintains and tests a minimum supported Rust version. Under resolver `3`, Cargo downgrades dependency versions to match `rust-version`, and `clippy::incompatible_msrv` rejects standard library APIs newer than that version. If you pin `rust-version`, test against it in CI (`cargo +<msrv> check --workspace`). If you always build on the pinned toolchain in `rust-toolchain.toml`, omit `rust-version`.

## Dependencies and compile speed

These practices also keep incremental builds fast as a project grows.

- **MUST** keep Cargo features additive and positively named (`metrics`, `tls`) so any combination compiles. Clippy rejects negative names, and `library` crates also get a [feature matrix](../profiles.md#library).
- **SHOULD** check whether a small helper fits in 20 lines of standard library code before pulling in a new crate and its transitive dependencies.
- **SHOULD** watch proc-macro and heavy generic monomorphization costs. On cold boundaries such as startup wiring, a concrete type or a closed enum avoids deeply nested generic parameters.
- **SHOULD** audit licenses, advisories, and duplicate dependency versions in CI with `cargo-deny` when a workspace grows large. A crate-local `deny.toml` can also keep a dependency out of one crate (see [Adoption](../adoption.md#dependency-policy-with-denytoml)).
