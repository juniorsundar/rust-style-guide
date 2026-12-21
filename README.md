# Rust style guide

A style and structure guide for large Rust projects. Deterministic formatting and lint rules live in tool config files so CI checks them automatically. The markdown guides cover architecture, naming, and design choices that require human judgment.

## Target toolchain

This repository is tested in GitHub Actions ([validate.yml](.github/workflows/validate.yml)) against the pinned stable toolchain in [rust-toolchain.toml](rust-toolchain.toml).

| Component | Version |
| --- | --- |
| Toolchain channel | `1.100.1` |
| `rustc` | `1.100.1` |
| `cargo` | `1.100.1` |
| `rustfmt` | `1.11.0-stable` |
| `clippy` | `0.1.100` |
| Rust edition | `2024` |
| Cargo resolver | `3` |

When bumping to a newer stable release, update the channel in [rust-toolchain.toml](rust-toolchain.toml) and the version table above, then let CI verify that [rustfmt.toml](rustfmt.toml), [clippy.toml](clippy.toml), and [workspace-lints.toml](workspace-lints.toml) still pass cleanly with zero warnings.

## Deterministic config files

Copy these files into a project root to enforce formatting, complexity limits, panic bans, import hygiene, and safety lints in CI.

- [rust-toolchain.toml](rust-toolchain.toml) pins the exact Rust release and components so Clippy updates arrive on your schedule.
- [rustfmt.toml](rustfmt.toml) sets stable formatting rules (line width, Unix line endings, import sorting, shorthand syntax).
- [clippy.toml](clippy.toml) sets complexity thresholds, disallowed names, and test-only exemptions for `.unwrap()`, `.expect()`, and indexing.
- [workspace-lints.toml](workspace-lints.toml) provides the `[workspace.lints.*]` tables to paste into your root `Cargo.toml`.

## Goals

Design rules in this guide serve three goals in priority order.

1. Readability. A reader can follow the code without jumping across unrelated files.
2. Comprehensibility. Directory names and file names tell you where code lives before you open it.
3. Compilability. Small edits recompile as little of the workspace as possible.

One practical constraint guides workspace design. Routine bug fixes and small features should fit inside a single crate. Cross-crate changes should stay rare, limited to thin proc-macro crates or additive changes to a shared leaf crate.

## Rule levels and adoption

Rules use three levels.

- **MUST** means the rule should be enforced in code review and CI.
- **SHOULD** means follow the default unless a clear reason calls for something else.
- **MAY** means the choice depends on context.

Large existing projects rarely pass every rule on day one. Apply **MUST** rules to all new files and to any module you touch. Migrate older modules over time using the [refactoring checklist](refactoring-checklist.md). When a lint needs a local exception, use `#[expect(lint_name, reason = "...")]` so the exception stays documented and gets removed once it stops firing.

## Design and judgment guides

- [Crates and workspaces](crates-and-workspaces.md) covers single-crate defaults, when to split a crate, workspace manifests, dependencies, and build speed.
- [Modules and layout](modules-and-layout.md) covers binary and library splits, domain folders, file grouping, privacy boundaries, generated code, and `#[cfg]` placement.
- [Naming and types](naming-and-types.md) covers newtypes, unit-safe types, constructors, conversion prefixes, and banned grab-bag names.
- [Errors and panics](errors-and-panics.md) covers error design for libraries and binaries, propagation, and panic rules.
- [Code and concurrency](code-and-concurrency.md) covers function and file sizes, imports, borrowing over cloning, macros, async hazards, and `unsafe`.
- [Tests and tooling](tests-and-tooling.md) covers unit tests, fast integration test layouts, applying the config files, and CI commands.
- [Documentation](documentation.md) covers keeping comments minimal, avoiding comment debt, provisional markers, external links, and when rustdoc comments earn their place.
- [Refactoring checklist](refactoring-checklist.md) gives an incremental cleanup order for large codebases and a short pre-merge checklist.

## References

This guide draws on the [Official Rust Style Guide](https://doc.rust-lang.org/nightly/style-guide/), the [Rust API Guidelines](https://rust-lang.github.io/api-guidelines/), and [The Cargo Book](https://doc.rust-lang.org/cargo/).
