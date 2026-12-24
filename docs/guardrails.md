# Deterministic guardrails

Back to [README](../README.md) · [Agent contract](../agent-contract.md) · [Philosophy](philosophy.md) · [Domain profiles](profiles.md) · [Adoption](adoption.md)

This catalog lists every machine-enforced Deterministic Guardrail in the Universal Core. Each check exits non-zero in local runs (`cargo rsg check`) and CI, backed by positive and negative tests. Profile-specific additions are documented in [Domain profiles](profiles.md), and installation and workflow wiring are in [Adoption](adoption.md).

## Two-tier lint semantics

The Universal Core keeps two lint levels in `[workspace.lints]`.

- `deny` enforces hard invariants even during plain `cargo clippy` and IDE (`rust-analyzer`) sessions. Rules default to `deny` instead of `forbid` so narrow local exceptions (such as an isolated `unsafe` FFI wrapper) stay possible under the anti-evasion policy below.
- `warn` marks refactoring and hygiene signals (`pedantic`, `too_many_lines`, `cognitive_complexity`, and similar lints) that do not block mid-edit iteration locally, while still failing `cargo rsg check` and CI because both pass `-D warnings`.

## 1. Compiler (`rustc`) and `rustdoc` lints

These lints are configured in `[workspace.lints.rust]` and `[workspace.lints.rustdoc]` (or `[lints.*]` in single-crate repositories).

| Table | Lint | Level | Purpose |
| --- | --- | --- | --- |
| `rust` | `unsafe_code` | `deny` | Isolates `unsafe` behind explicit, reasoned local wrappers |
| `rust` | `unfulfilled_lint_expectations` | `deny` | Fails immediately when an `#[expect(...)]` becomes stale |
| `rust` | `unreachable_pub` | `warn` | Prevents accidental `pub` leakage inside private modules |
| `rust` | `redundant_imports` | `warn` | Keeps imports minimal |
| `rust` | `unused_qualifications` | `warn` | Removes redundant path prefixes |
| `rust` | `unused_macro_rules` | `warn` | Flags dead macro arms |
| `rust` | `trivial_casts` | `warn` | Flags no-op `as` casts |
| `rust` | `trivial_numeric_casts` | `warn` | Flags no-op numeric `as` casts |
| `rustdoc` | `broken_intra_doc_links` | `deny` | Fails on broken rustdoc links |
| `rustdoc` | `private_intra_doc_links` | `warn` | Flags public docs linking to private items |

Rustdoc is always verified with `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --document-private-items`.

## 2. Clippy lints and `clippy.toml`

### Baseline groups and intentional relaxations

| Lint | Level | Notes |
| --- | --- | --- |
| `clippy::all` | `warn` (`priority = -1`) | Core correctness and style baseline |
| `clippy::pedantic` | `warn` (`priority = -1`) | High-signal refactoring and clarity baseline |
| `clippy::module_name_repetitions` | `allow` | Avoids fighting domain-specific type names |
| `clippy::missing_errors_doc` | `allow` | Prevents boilerplate doc debt on obvious `Result` APIs |
| `clippy::missing_panics_doc` | `allow` | Prevents boilerplate doc debt |
| `clippy::doc_markdown` | `allow` | Avoids noisy backtick churn in prose |
| `clippy::must_use_candidate` | `allow` | Avoids blanket `#[must_use]` noise on every getter |

### Production panic, debug, and error-swallowing bans

| Lint | Level | Purpose |
| --- | --- | --- |
| `clippy::unwrap_used` | `deny` | Bans `.unwrap()` in production (`allow-unwrap-in-tests = true`) |
| `clippy::panic` | `deny` | Bans `panic!()` in production (`allow-panic-in-tests = true`, while `assert!` and `debug_assert!` remain permitted for internal bugs) |
| `clippy::todo` | `deny` | Bans `todo!()` in production |
| `clippy::unimplemented` | `deny` | Bans `unimplemented!()` in production |
| `clippy::unreachable` | `deny` | Bans `unreachable!()` with no test exemption (use `panic!` or `assert!` in tests) |
| `clippy::dbg_macro` | `deny` | Bans leftover `dbg!()` calls |
| `clippy::get_unwrap` | `deny` | Bans `.get(...).unwrap()` |
| `clippy::let_underscore_must_use` | `deny` | Bans `let _ = ...` silently discarding `#[must_use]` values and `Result`s |
| `clippy::unused_result_ok` | `deny` | Bans `.ok()` silently discarding a `Result` |
| `clippy::string_slice` | `deny` | Bans `&s[a..b]` UTF-8 byte-slicing panics |
| `clippy::mem_forget` | `deny` | Bans `std::mem::forget` resource leaks |
| `clippy::unwrap_in_result` | `warn` | Flags `Result::unwrap`/`expect` inside `Result`-returning functions |
| `clippy::map_err_ignore` | `warn` | Flags `.map_err(\|_\| ...)` dropping underlying error context |

### Imports, manifests, code shape, concurrency, `unsafe`, and suppression hygiene

| Category | Lint | Level | Purpose |
| --- | --- | --- | --- |
| Imports and manifests | `clippy::wildcard_imports` | `deny` | Bans `use foo::*` |
| Imports and manifests | `clippy::wildcard_dependencies` | `deny` | Bans `"*"` version requirements in `Cargo.toml` |
| Imports and manifests | `clippy::negative_feature_names` | `deny` | Keeps Cargo features positively named |
| Imports and manifests | `clippy::redundant_feature_names` | `warn` | Avoids `use-foo` / `with-foo` feature prefixes |
| Code shape and allocs | `clippy::cognitive_complexity` | `warn` | Refactoring signal (Clippy default threshold is 25) |
| Code shape and allocs | `clippy::too_many_lines` | `warn` | Refactoring signal (`too-many-lines-threshold = 80`) |
| Code shape and allocs | `clippy::large_futures` | `warn` | Flags oversized `Future` state machines (escalated to `deny` in `async`) |
| Code shape and allocs | `clippy::verbose_file_reads` | `warn` | Prefers `std::fs::read` / `read_to_string` |
| Code shape and allocs | `clippy::rc_buffer` | `warn` | Avoids `Rc<String>` / `Rc<Vec<T>>` double indirection |
| Concurrency | `clippy::await_holding_lock` | `deny` | Bans holding `std::sync` lock guards across `.await` |
| Concurrency | `clippy::await_holding_refcell_ref` | `deny` | Bans holding `RefCell` borrows across `.await` |
| Concurrency | `clippy::mutex_atomic` | `warn` | Prefers atomics over `Mutex<bool>` / `Mutex<usize>` |
| Concurrency | `clippy::rc_mutex` | `warn` | Flags `Rc<Mutex<T>>` where `RefCell` suffices |
| `unsafe` hygiene | `clippy::undocumented_unsafe_blocks` | `deny` | Requires `// SAFETY:` on every `unsafe` block |
| `unsafe` hygiene | `clippy::multiple_unsafe_ops_per_block` | `deny` | Limits each `unsafe` block to a single unsafe operation |
| Suppression and tests | `clippy::allow_attributes` | `deny` | Requires `#[expect(...)]` instead of `#[allow(...)]` |
| Suppression and tests | `clippy::allow_attributes_without_reason` | `deny` | Requires `reason = "..."` on every lint suppression |
| Suppression and tests | `clippy::ignore_without_reason` | `deny` | Requires an explicit reason on any `#[ignore]` attribute |

### Managed root `clippy.toml` settings

`cargo-rsg` generates and verifies the root `clippy.toml` with these settings.

- `too-many-lines-threshold = 80`
- `max-fn-params-bools = 2`
- `disallowed-names = ["..", "misc", "temp", "tmp"]`
- `allow-unwrap-in-tests = true`, `allow-expect-in-tests = true`, `allow-panic-in-tests = true`, `allow-print-in-tests = true`

Placing `allow-print-in-tests = true` in the Universal Core root `clippy.toml` keeps `library`-only crates from needing a crate-local `clippy.toml`. Project-local additive `disallowed-methods` and `disallowed-names` declared in `Cargo.toml` metadata are merged into every generated `clippy.toml`.

## 3. Formatting (`rustfmt.toml`)

`cargo rsg check` runs `cargo fmt --all --check` against a managed `rustfmt.toml`.

- `style_edition` is auto-derived from the repository's Cargo edition (`"2024"` or `"2021"`).
- `newline_style = "Unix"`
- `use_field_init_shorthand = true`

All other options stay at `rustfmt` Edition defaults (100-column width, 4-space indentation, sorted imports and modules).

## 4. Custom `cargo-rsg` AST, manifest, and config guardrails

`cargo-rsg` implements all non-Clippy Deterministic Guardrails in pure Rust using `syn`, `toml`/`toml_edit`, and `cargo metadata`.

| Guardrail | Rule |
| --- | --- |
| Grab-bag and ticket filenames | Rejects files and directories under `src/` named `utils`, `common`, `misc`, `helpers`, `shared`, `data`, `info`, `obj`, `item`, `val`, `temp`, `foo`, or ticket-numbered stems (for example `fix_1423.rs`). |
| `mod.rs` ban | Rejects `mod.rs` files under `src/` in favor of Rust 2018+ sibling module files (`foo.rs` and `foo/`). |
| Logic-free parent modules | `lib.rs` and any module declaring child `mod` items may contain only attributes, `mod`, `use`/`pub use`, `extern crate`, and doc comments. Exempts `proc-macro = true` crate roots and single-file crates without submodules. |
| Single integration test target | Fails when a crate defines two or more top-level Cargo integration test targets (`tests/*.rs`). Place suites under `tests/integration/main.rs`. |
| `default-features = false` | Requires `default-features = false` on runtime `[dependencies]` that actually define a `default` feature in resolved Cargo metadata. Exempts `[dev-dependencies]`, crates without a `default` feature, and explicit `allow-default-features` metadata entries. |
| Workspace dependency depth | Fails when the longest directed dependency path among workspace members exceeds 3 hops (3 edges or 4 crates). |
| Unapproved `#[ignore]` | Bans `#[ignore]` in default test targets unless the test is gated behind an opt-in Cargo feature or listed in `allow-ignored-tests` metadata. |
| Anti-evasion suppression rules | Rejects crate-root `#![allow(...)]` / `#![expect(...)]` weakening style-guide lints (outside generated code) and rejects lint-group suppressions (`warnings`, `clippy::all`, `clippy::pedantic`, `clippy::restriction`). |
| Workspace lint inheritance | Verifies every non-exempt workspace member declares `[lints] workspace = true`. |
| Profile and config integrity | Verifies exact `cargo-rsg` version-pin parity with `Cargo.toml` and any reusable workflow caller tag, pinned stable toolchain `>=` baseline (rejecting floating `"stable"`/`"nightly"`), managed root config integrity, and exact parity between `[package.metadata.rust-style-guide] profiles`, crate-root `rsg:profile-begin`/`end` blocks, and merged crate-local `clippy.toml` files. |

## 5. Four-part anti-evasion policy

Four controls prevent hurried edits from silently weakening guardrails.

1. Require reasoned `#[expect]` attributes everywhere, with stale-expect denial. `clippy::allow_attributes`, `clippy::allow_attributes_without_reason`, and `rust::unfulfilled_lint_expectations` are all `deny`. Every suppression must use `#[expect(lint_name, reason = "...")]` and fails once it is no longer needed.
2. Ban blanket and crate-root escapes. `cargo-rsg` rejects crate-root `#![allow(...)]` and `#![expect(...)]` attributes that weaken style-guide lints (outside generated code) and rejects lint-group suppressions (`warnings`, `clippy::all`, `clippy::pedantic`, `clippy::restriction`).
3. Keep escape hatches local via `deny` instead of `forbid`. Legitimate local exceptions (isolated `unsafe` FFI wrappers, clamped casts, or blocking-pool calls) stay scoped to the smallest possible item or expression with an explicit reason.
4. Print a deterministic Production-vs.-Test suppression audit. Every `cargo rsg check` run lists all active `#[expect]` and `#[allow]` attributes (with their `reason` strings) grouped into Production and Test, alongside any active `exempt-crates` entries.

## 6. Generated-code exemptions

Generated source files are exempt from style and suppression checks only when included from `OUT_DIR` (standard `build.rs` codegen) or listed in `[workspace.metadata.rust-style-guide] generated-paths` (or `[package.metadata.rust-style-guide] generated-paths` in single-crate repos). Inline magic comments such as `// @generated` are never trusted as an exemption mechanism because they can be fabricated to bypass checks.

## 7. Informational signals and explicit exclusions

### Non-failing informational signals

- `--diff-base <ref>` reports which workspace crates changed relative to a git ref.
- Large-file hints flag oversized source files for human review without imposing a hard line ceiling.

### Universal Core exclusions

- `clippy::panic_in_result_fn` and `clippy::expect_used` are excluded because `panic_in_result_fn` flags `assert!` inside `Result`-returning functions, conflicting with our [Philosophy](philosophy.md) permitting targeted internal-invariant assertions (`assert!`, `debug_assert!`, `.expect("invariant")`). `clippy::unwrap_in_result` already flags `Result::unwrap`/`expect` inside `Result`-returning functions.
- `clippy::indexing_slicing` is excluded from the Universal Core to avoid noisy false positives on idiomatic slice indexing. It is reserved for future high-assurance profiles.
- A Core-level `std::sync::mpsc::channel` ban is excluded because `disallowed-methods` fires inside `#[cfg(test)]` and mechanical `sync_channel(N)` replacement risks deadlocks in synchronous graphs. It is enforced in the `async` Domain Profile where it is both unbounded and executor-blocking.
- Hard file-LOC caps, diff blast-radius hard fails, and per-crate suppression budgets are excluded because numeric ceilings encourage gaming the threshold instead of fixing the design.
- `[workspace.lints.cargo]` (`cargo::unused_dependencies`, `cargo::missing_lints_inheritance`) still requires nightly `-Zcargo-lints` on Cargo `1.100.1`. Workspace lint inheritance is enforced directly by `cargo-rsg`. Hard unused-dependency gating waits for stable Cargo support, with `cargo-machete` available as an optional CI advisory.
