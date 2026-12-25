# Rust style guide

A style, architecture, and guardrail guide for Rust projects. Design values are documented in [Philosophy](docs/philosophy.md), concrete design guidance is in the Universal Core Judgment Rules under `docs/rules/`, and machine-enforced checks are automated by `cargo-rsg` and documented in [Deterministic guardrails](docs/guardrails.md).

Start with [Agent contract](agent-contract.md) for a concise one-page summary with links into each section.

## The Four Cs

When design goals conflict, resolve trade-offs in strict priority order.

1. Correctness. Make invalid states unrepresentable and fail explicitly.
2. Clarity. Optimize for local reasoning.
3. Confidence. Test what types and enums cannot prove, and verify every compiler-blind boundary.
4. Cost. Keep runtime behavior and compile times predictable.

## Quickstart with `cargo rsg`

Install `cargo-rsg` from GitHub Releases, which carry Linux binaries, or from source (see [Adoption](docs/adoption.md)). Then initialize and verify a repository.

```bash
cargo rsg init
cargo rsg check --quick
cargo rsg check
cargo rsg contract
```

A crate with a library target must set `publish = false` or `publish = true` under `[package]`. `init` does not add it, so set it before the first `check`.

Use `--profile library` or `--profile async` during `cargo rsg init` to opt crates into Domain Profiles, or `--ratchet` to adopt the guide incrementally in an existing workspace. After upgrading `cargo-rsg` or editing profile metadata in `Cargo.toml`, run `cargo rsg sync` to reconcile managed config files. If you are coming from v0.1.0, `sync` adds the new lints, but there are [further steps](docs/adoption.md#6-upgrading-to-v020).

## Target toolchain

This repository is validated in GitHub Actions ([validate.yml](.github/workflows/validate.yml)) against the pinned stable toolchain in [rust-toolchain.toml](rust-toolchain.toml).

## Rule levels

Judgment Rules use two levels.

- **MUST** marks a non-negotiable rule enforced in code review and CI.
- **SHOULD** marks the default choice unless a clear, documented reason calls for something else.

## Documentation map

### Core architecture and operations

- [Agent contract](agent-contract.md) provides the single-source summary embedded in `cargo rsg contract`.
- [Philosophy](docs/philosophy.md) defines The Four Cs, twelve principles, admission filter, and design stances.
- [Deterministic guardrails](docs/guardrails.md) catalogs every compiler, Clippy, rustdoc, rustfmt, and `cargo-rsg` check plus the four-part anti-evasion policy.
- [Domain profiles](docs/profiles.md) defines the monotonic stacking model, active `library` and `async` profiles, and reserved profile slots.
- [Adoption](docs/adoption.md) covers `cargo-rsg` installation, subcommands, configuration keys, per-file ownership, `exempt-crates` ratcheting, upgrading, and CI integration.

### Universal Core Judgment Rules

- [Crates and workspaces](docs/rules/crates-and-workspaces.md) covers single-crate defaults, crate split criteria, workspace dependency depth, manifests, MSRV, and compile speed.
- [Modules and layout](docs/rules/modules-and-layout.md) covers binary and library splits, domain folders, `foo.rs` layout, file cohesion, privacy boundaries, generated code, and `#[cfg]` placement.
- [Naming and types](docs/rules/naming-and-types.md) covers domain types, fixed-width integers, full-word naming, constructors, trait design, and banned grab-bag names.
- [Errors and panics](docs/rules/errors-and-panics.md) covers domain error enums, application error boundaries, propagation, panic bans, and internal-invariant assertions.
- [Code and concurrency](docs/rules/code-and-concurrency.md) covers function and file size, imports, borrowing, boundedness at external boundaries, macros, lock boundaries, and `unsafe` or FFI wrappers.
- [Testing](docs/rules/testing.md) covers type-first testing, structural testability, boundary and negative-case verification, unit tests, and single-binary integration tests.
- [Documentation](docs/rules/documentation.md) covers keeping comments minimal, avoiding comment debt, provisional markers, external links, and rustdoc rules.

## References

This guide draws on the [Official Rust Style Guide](https://doc.rust-lang.org/nightly/style-guide/), the [Rust API Guidelines](https://rust-lang.github.io/api-guidelines/), and [The Cargo Book](https://doc.rust-lang.org/cargo/).
