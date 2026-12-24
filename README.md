# Rust style guide

A style and structure guide for large Rust projects. Machine-checked formatting, lint, and naming checks are defined in config files and scripts so CI runs them automatically. The markdown guides cover architecture, API design, and judgment calls.

Start with [Agent contract](agent-contract.md) for a one-page summary with links into each section.

## Target toolchain

This repository is validated in GitHub Actions ([validate.yml](.github/workflows/validate.yml)) against the pinned stable toolchain in [rust-toolchain.toml](rust-toolchain.toml).

| Component | Version |
| --- | --- |
| Toolchain channel | `1.100.1` |
| `rustc` | `1.100.1` |
| `cargo` | `1.100.1` |
| `rustfmt` | `1.11.0-stable` |
| `clippy` | `0.1.100` |
| Rust edition | `2024` |
| Cargo resolver | `3` |

When bumping to a newer stable release, update [rust-toolchain.toml](rust-toolchain.toml) and the table above, then let CI verify the configs, positive sample crates, and negative lint tests.

## Machine-checked config files

Copy these files into a project root to enforce formatting, complexity limits, panic bans, import rules, safety lints, and banned module names in CI.

- [rust-toolchain.toml](rust-toolchain.toml) pins the exact Rust release and components so Clippy updates arrive on your schedule.
- [rustfmt.toml](rustfmt.toml) sets deliberate Edition 2024 formatting overrides (Unix line endings and field-init shorthand) while keeping rustfmt defaults for everything else.
- [clippy.toml](clippy.toml) tightens line and boolean-parameter limits, bans placeholder local bindings, and exempts `#[cfg(test)]` and `tests/` from production panic bans.
- [workspace-lints.toml](workspace-lints.toml) provides the `[workspace.lints.*]` tables to paste into your root `Cargo.toml`.
- [scripts/check-structure.py](scripts/check-structure.py) checks `src/` trees for banned grab-bag or ticket-numbered file and module names and reports how many crates a branch modified.

## Goals

Design rules in this guide serve three goals in priority order.

1. Readability. A reader can follow the code without jumping across unrelated files.
2. Comprehensibility. Directory names and file names tell you where code belongs before you open it.
3. Compilability. Small edits recompile as little of the workspace as possible.

One practical constraint guides workspace design. Routine bug fixes and small features should fit inside a single crate. Cross-crate changes should stay rare, limited to thin proc-macro crates or additive changes to a shared leaf crate.

## Rule levels and adoption

Rules use three levels.

- **MUST** means the rule should be enforced in code review and CI.
- **SHOULD** means follow the default unless a clear reason calls for something else.
- **MAY** means the choice depends on context.

Large existing projects rarely pass every rule on day one. Adopt [workspace-lints.toml](workspace-lints.toml) one crate at a time using per-crate ratcheting in the [refactoring checklist](refactoring-checklist.md), and apply **MUST** rules to all new crates and new modules.

## Design and judgment guides

- [Agent contract](agent-contract.md) gives a compact one-page rule summary linking to every section below.
- [Crates and workspaces](crates-and-workspaces.md) covers single-crate defaults, crate split criteria, workspace manifests, MSRV, features, and build speed.
- [Modules and layout](modules-and-layout.md) covers binary and library splits, domain folders, file cohesion, privacy boundaries, generated code, and `#[cfg]` placement.
- [Naming and types](naming-and-types.md) covers domain types, constructors, trait and API design, and banned grab-bag names.
- [Errors and panics](errors-and-panics.md) covers error design for libraries and binaries, propagation, and panic rules.
- [Code and concurrency](code-and-concurrency.md) covers function and file sizes, imports, borrowing, macros, async hazards, and `unsafe` or FFI patterns.
- [Tests and tooling](tests-and-tooling.md) covers unit tests, fast integration test layouts, applying the config files, and CI commands.
- [Documentation](documentation.md) covers keeping comments minimal, avoiding comment debt, provisional markers, external links, and rustdoc rules.
- [Refactoring checklist](refactoring-checklist.md) gives a per-crate adoption sequence for large codebases and a pre-merge review checklist.

## References

This guide draws on the [Official Rust Style Guide](https://doc.rust-lang.org/nightly/style-guide/), the [Rust API Guidelines](https://rust-lang.github.io/api-guidelines/), and [The Cargo Book](https://doc.rust-lang.org/cargo/).
