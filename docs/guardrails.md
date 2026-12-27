# Deterministic guardrails

Back to [README](../README.md) · [Agent contract](../agent-contract.md) · [Philosophy](philosophy.md) · [Domain profiles](profiles.md) · [Adoption](adoption.md)

This page lists every Deterministic Guardrail in the Universal Core. When a check fails, `cargo rsg check` exits non-zero, both locally and in CI. The checks are tested on code they should accept and code they should reject. See [Domain profiles](profiles.md) for the checks that profiles add, and [Adoption](adoption.md) for installation and CI setup.

## Scope

`cargo-rsg` reads every `.rs` file under `src/`, `tests/`, `benches/`, and `examples/` of each non-exempt crate. It also follows `mod` declarations, including `#[path]`, from every library, proc-macro, binary, test, benchmark, and example target, so files in other directories are checked too. Build scripts are not checked. Directory names are checked only inside those four directories.

Many rules apply to production code only. Which code that is depends on the Cargo targets that compile the file. The directory only matters when no target does.

- A file is production code when a library, proc-macro, or binary target compiles it, even from `tests/` or `examples/`.
- A file is test code when only test, benchmark, or example targets reach it, or only a `#[cfg(test)]` declaration does.
- Inside a production file, `#[cfg(test)]` items and `#[test]` functions are test code. A predicate counts as test-only when it cannot be true without `test`, so `cfg(any(test, feature = "x"))` is production code.
- A file that no target reaches is production code under `src/` and test code under `tests/`, `benches/`, or `examples/`.

## Lint levels

The Universal Core keeps two lint levels in `[workspace.lints]`.

- `deny` enforces hard invariants even during plain `cargo clippy` and IDE (`rust-analyzer`) sessions. Rules use `deny` because `forbid` would rule out the narrow local exceptions (such as an isolated `unsafe` FFI wrapper) that the anti-evasion policy below allows.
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

Rustdoc is verified with `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --document-private-items`, leaving out exempt crates.

## 2. Clippy lints and `clippy.toml`

### Baseline groups and intentional relaxations

| Lint | Level | Notes |
| --- | --- | --- |
| `clippy::all` | `warn` (`priority = -1`) | Core correctness and style baseline |
| `clippy::pedantic` | `warn` (`priority = -1`) | Refactoring and clarity baseline |
| `clippy::module_name_repetitions` | `allow` | Avoids fighting domain-specific type names |
| `clippy::missing_errors_doc` | `allow` | Avoids boilerplate docs on obvious `Result` APIs |
| `clippy::missing_panics_doc` | `allow` | Avoids boilerplate docs |
| `clippy::doc_markdown` | `allow` | Avoids edits that only add backticks to prose |
| `clippy::must_use_candidate` | `allow` | Avoids blanket `#[must_use]` noise on every getter |

### Production panic, debug, and error-swallowing bans

| Lint | Level | Purpose |
| --- | --- | --- |
| `clippy::unwrap_used` | `deny` | Bans `.unwrap()` in production (`allow-unwrap-in-tests = true`) |
| `clippy::expect_used` | `deny` | Bans `.expect()` in production (`allow-expect-in-tests = true`). A real internal invariant takes a [reasoned exception](#reasoned-exceptions) |
| `clippy::panic` | `deny` | Bans `panic!()` in production (`allow-panic-in-tests = true`, while `assert!` and `debug_assert!` remain permitted for internal bugs) |
| `clippy::todo` | `deny` | Bans `todo!()` in production |
| `clippy::unimplemented` | `deny` | Bans `unimplemented!()` in production |
| `clippy::unreachable` | `deny` | Bans `unreachable!()` with no test exemption (use `panic!` or `assert!` in tests) |
| `clippy::dbg_macro` | `deny` | Bans leftover `dbg!()` calls |
| `clippy::get_unwrap` | `deny` | Bans `.get(...).unwrap()` |
| `clippy::unused_result_ok` | `deny` | Bans `.ok()` silently discarding a `Result` |
| `clippy::string_slice` | `deny` | Bans `&s[a..b]` UTF-8 byte-slicing panics |
| `clippy::mem_forget` | `deny` | Bans `std::mem::forget` resource leaks |
| `clippy::unwrap_in_result` | `warn` | Flags `Result::unwrap`/`expect` inside `Result`-returning functions |
| `clippy::map_err_ignore` | `warn` | Flags `.map_err(\|_\| ...)` dropping underlying error context |

### Discarded values

An unhandled `Result` is a `rustc` `unused_must_use` warning, which fails `cargo rsg check`. `clippy::unused_result_ok` rejects a bare `expr.ok();`. A discarded lock guard is denied by `rustc`'s `let_underscore_lock`, and `clippy::let_underscore_future` flags a discarded future.

No lint objects to discarding any other value with `let _ = expr;`. In production code, `cargo-rsg` [requires a comment](#discards-and-test-branches) saying why, and rejects `.ok()` in a discarded value. Neither catches `let _ignored = expr;` when `expr` is a function call, so catch that in review.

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
| Matching and ownership | `clippy::wildcard_enum_match_arm` | `deny` | Bans `_` and catch-all binding arms on enums, so a new variant cannot be silently ignored |
| Matching and ownership | `clippy::clone_on_ref_ptr` | `deny` | Requires `Arc::clone(&handle)` instead of `handle.clone()` for reference-counted pointers |
| Concurrency | `clippy::await_holding_lock` | `deny` | Bans holding `std::sync` lock guards across `.await` |
| Concurrency | `clippy::await_holding_refcell_ref` | `deny` | Bans holding `RefCell` borrows across `.await` |
| Concurrency | `clippy::mutex_atomic` | `warn` | Prefers atomics over `Mutex<bool>` / `Mutex<usize>` |
| Concurrency | `clippy::rc_mutex` | `warn` | Flags `Rc<Mutex<T>>` where `RefCell` suffices |
| `unsafe` hygiene | `clippy::undocumented_unsafe_blocks` | `deny` | Requires `// SAFETY:` on every `unsafe` block |
| `unsafe` hygiene | `clippy::multiple_unsafe_ops_per_block` | `deny` | Limits each `unsafe` block to a single unsafe operation |
| Suppression and tests | `clippy::allow_attributes` | `deny` | Requires `#[expect(...)]` instead of `#[allow(...)]` |
| Suppression and tests | `clippy::allow_attributes_without_reason` | `deny` | Requires `reason = "..."` on every lint suppression |
| Suppression and tests | `clippy::ignore_without_reason` | `deny` | Requires an explicit reason on any `#[ignore]` attribute |

### Reasoned exceptions

- `clippy::expect_used`. Where an `.expect("...")` guards an internal invariant that types cannot cheaply express, put `#[expect(clippy::expect_used, reason = "...")]` on the narrowest statement or item. Inside a function that returns `Result` or `Option`, `clippy::unwrap_in_result` reports the same call, so return an error there or name both lints.
- `clippy::map_err_ignore`. At a user-facing error boundary that hides parser internals on purpose, keep `.map_err(|_| ...)` and put `#[expect(clippy::map_err_ignore, reason = "...")]` on the narrowest item.
- `clippy::string_slice`. Use `.get(..)`, `.split_at_checked(..)`, `.split_once(..)`, or `.strip_prefix(..)`. None of them panics on an index inside a character. Where a slice is proven safe and reads better, use a reasoned `#[expect]`.
- `clippy::wildcard_enum_match_arm`. A `match` on another crate's `#[non_exhaustive]` enum needs a wildcard arm to compile. Compare with `==` or `matches!` when you test for a few variants, or add a reasoned `#[expect]`. `Option` and `Result` are not affected.

### Managed root `clippy.toml` settings

`cargo-rsg` generates and verifies the root `clippy.toml` with these settings.

- `too-many-lines-threshold = 80`
- `max-fn-params-bools = 2`
- `disallowed-names = ["..", "misc", "temp", "tmp"]`
- `allow-unwrap-in-tests = true`, `allow-expect-in-tests = true`, `allow-panic-in-tests = true`, `allow-print-in-tests = true`

The `allow-*-in-tests` settings cover `unwrap`, `expect`, `panic!`, and printing in `#[cfg(test)]` code and `#[test]` functions. Clippy recognizes only the plain `cfg(test)`. A module behind `#[cfg(all(test, unix))]` counts as production code, so write `#[cfg(test)]` and `#[cfg(unix)]` as two attributes. Clippy also does not always count a helper function in an integration test target as test code, so [start the target's root with `#![cfg(test)]`](rules/testing.md#integration-tests-and-compile-speed). Lints such as `unreachable`, `dbg_macro`, `string_slice`, and `disallowed_methods` still apply to tests.

Placing `allow-print-in-tests = true` in the Universal Core root `clippy.toml` keeps `library`-only crates from needing a crate-local `clippy.toml`. Project-local additive `disallowed-methods` and `disallowed-names` declared in `Cargo.toml` metadata are merged into every generated `clippy.toml`.

## 3. Formatting (`rustfmt.toml`)

`cargo rsg check` runs `cargo fmt --all --check` against a managed `rustfmt.toml`. While `exempt-crates` is non-empty, it formats only the non-exempt packages.

- `style_edition` is auto-derived from the repository's Cargo edition (`"2024"` or `"2021"`).
- `newline_style = "Unix"`
- `use_field_init_shorthand = true`

All other options stay at `rustfmt` Edition defaults (100-column width, 4-space indentation, sorted imports and modules).

## 4. Custom `cargo-rsg` AST, manifest, and config guardrails

`cargo-rsg` implements all non-Clippy Deterministic Guardrails in Rust using `syn`, `toml`/`toml_edit`, and `cargo metadata`. Each diagnostic carries the rule name shown below. Rules that inspect a crate skip exempt crates.

### Source layout

| Rule | Rejects |
| --- | --- |
| `source.grab-bag-name` | Files and directories named `utils`, `common`, `misc`, `helpers`, `shared`, `data`, `info`, `obj`, `item`, `val`, `temp`, or `foo`. |
| `source.ticket-numbered-name` | Ticket-numbered names such as `fix_1423.rs`, `issue-12`, or `1423.rs`. |
| `source.mod-rs` | `mod.rs` files, including under `tests/`. Use `foo.rs` with a `foo/` directory. |
| `ast.logic-free-parent` | Business logic in a parent module or library root. |
| `ast.ungated-test-root` | An integration test root without a `#![cfg(test)]` of its own. |
| `ast.parse-error` | A source file that `syn` cannot parse. |

`ast.logic-free-parent` applies to production code in two places. One is any file that declares a child module in another file, unless that declaration is `#[cfg(test)]`. The other is a library root in a crate whose production targets compile more than one file. Such a file may hold only attributes, `mod name;` declarations, `use` and `pub use`, `extern crate`, doc comments, and `include!` of `OUT_DIR` output. Inline modules, type aliases, and macro definitions are rejected too, so give the file's tests their own file with `#[cfg(test)] mod tests;`. Binary roots and proc-macro roots are exempt. A child file that marks itself test-only with `#![cfg(test)]` still makes its parent a parent, so put the attribute on the `mod` declaration.

### Manifests

| Rule | Rejects |
| --- | --- |
| `manifest.explicit-publish` | A crate with a library target (including proc-macro) that does not set `publish`. Set `publish = false` or `publish = true`. A registry list and `publish.workspace = true` also count. |
| `manifest.default-features-enabled` | A runtime dependency that keeps default features on when its `default` feature is not empty. Dev-dependencies, build-dependencies, and names listed in `allow-default-features` are exempt. |
| `manifest.multiple-integration-tests` | Two or more integration test targets in one crate. Use `tests/integration/main.rs`. |
| `manifest.workspace-dependency-depth` | A chain of runtime dependencies between workspace members longer than 3 hops (3 edges, 4 crates). |

A dependency inherited from `[workspace.dependencies]` is reported once, at the root `Cargo.toml`, with the affected crates. Set `default-features = false` there, because Cargo does not let a member turn defaults off when the workspace entry leaves them on.

### Suppressions and ignored tests

| Rule | Rejects |
| --- | --- |
| `ast.crate-root-suppression` | Any `#![allow(...)]` or `#![expect(...)]` at a crate root, apart from the [test-root exception for `disallowed_methods`](profiles.md#blocking-calls-in-tests). |
| `ast.lint-group-suppression` | Suppressing `warnings`, `clippy::all`, `clippy::pedantic`, or `clippy::restriction` anywhere, tests included. |
| `ast.unapproved-ignore` | A test with `#[ignore]` that is neither feature-gated nor listed in `allow-ignored-tests`. |

Suppressions and `ignore` are found inside `cfg_attr` too, including nested `cfg_attr` and raw identifiers such as `r#allow`.

An ignored test passes when a `#[cfg(...)]` naming a Cargo feature covers the test or an enclosing module in the same file. It also passes when `allow-ignored-tests` lists it by function name (`name`). The entry may add the inline modules that contain the test (`tests::name`), the package name (`my-crate::name`), or both. A conditional ignore such as `#[cfg_attr(not(feature = "slow"), ignore = "slow")]` needs no entry, provided Cargo features alone decide it and some choice of features runs the test. All conditional ignores on one test are judged together. Platform conditions need an entry. So does a condition too large to decide, such as one that names more than 64 features.

### Restricted types and parameters

These four rules apply to production code.

| Rule | Rejects | Use instead |
| --- | --- | --- |
| `ast.no-dyn-trait` | `dyn Trait` in a crate with `publish = false` or no library target | A closed enum |
| `ast.no-string-error` | `Result<_, String>` anywhere in a return type | A typed error enum |
| `ast.no-bool-param` | A `bool` or `&bool` parameter on a function with two or more parameters, not counting `self` | A two-variant enum or an options struct |
| `ast.no-impl-into-path` | `impl Into<PathBuf>` parameters, and generic parameters bounded by `Into<PathBuf>` | `&Path` or `PathBuf` |

The last three rules skip `impl Trait for Type` blocks, because the trait fixes those signatures. They still apply to the trait's own declaration. `impl Into<String>` and `impl AsRef<Path>` are allowed.

`ast.no-dyn-trait` allows three things without configuration.

- `dyn Error`, with or without `Send`, `Sync`, or lifetime bounds.
- `dyn Future`, with the same bounds.
- `dyn Fn`, `dyn FnMut`, and `dyn FnOnce` inside a named `type` alias, or an associated type.

A publishable library (`publish = true` or a registry list) may use `dyn`, because its users can add implementations. For anything else, such as a trait object that an external API demands, list the file or directory, relative to the workspace root, in `allow-dyn-trait` with a reason. Every `cargo rsg check` run prints these entries.

```toml
[workspace.metadata.rust-style-guide]
allow-dyn-trait = [
  { path = "crates/app/src/logging.rs", reason = "log::set_boxed_logger takes Box<dyn Log>" },
]
```

### Discards and test branches

These three rules apply to production code.

| Rule | Rejects |
| --- | --- |
| `ast.undocumented-discard` | A discard with no comment saying why. |
| `ast.no-ok-discard` | A discarded value with `.ok()`, or a path ending in `::ok` such as `Result::ok`, anywhere in it, closures included. A comment does not excuse it, because `.ok()` hides that an error was dropped. |
| `ast.no-test-branch` | Production code that behaves differently under test. |

A discard is any of these.

- `let _ = ..`, `let _: T = ..`, or `_ = ..`.
- A pattern with `_` that binds no name, such as `(_, _) = ..` or `let (_, _) = ..`. In a `let`, `..` discards like `_`, as in `let (..) = ..`, but an assignment written with only `..` is not reported. A `let .. else` tests its value and is not a discard.
- `drop(..)`, unless its argument is a variable, a field, or a tuple of those. `drop(guard)`, `drop(self.field)`, and `drop((left, right))` only end a value early.

The comment is a `//` comment containing a letter or a digit, on the lines directly above the statement or `match` arm, or after it on the same line. One comment covers one discard. Block comments, doc comments, a `//` line that contains `*/`, a comment after the previous statement, and a comment separated by a blank line do not count.

`ast.no-test-branch` rejects each of these.

- `cfg!(..)` naming `test`.
- `#[cfg(..)]` naming `test` on a statement, expression, struct field, field value, parameter, `extern` block item, or item declared inside a block.
- `#[cfg(..)]` with `test` inside a `not(..)`, on any item, method, enum variant, or `match` arm, because it swaps in different code for tests.
- A test-gated `match` arm whose pattern uses `|` or does not name a test-only variant. Write a unit variant with its enum, such as `Sink::Fake`, because a bare name reads as a binding.
- A `path` or `cfg` inside a `cfg_attr` whose condition names `test`, including `cfg_attr(not(test), path = "..")`, which swaps a whole module. Under any other condition, an added `cfg` is judged as if written directly.

These are allowed.

- `#[cfg(test)]` on modules, items, methods, enum variants, and the arms for those variants.
- `cfg(any(test, feature = ".."))` on an item.
- Other `cfg_attr` attributes under `test` or `not(test)`, such as `derive` and `expect`.

The rules do not catch the following.

- A value thrown away in another way, such as `let _name = f();`, a `match` whose arms are empty, a function of your own that ignores its argument, or `drop` passed as a function (`.map_err(drop)`). A `drop` renamed in another file is missed, and a function of your own named `drop` is mistaken for the standard one.
- `.ok()` outside a discard, such as `record(result.ok());`.
- A comment that gives a bad reason.
- Code that detects tests by other means, such as a Cargo feature that only tests enable, `cfg(debug_assertions)`, an environment variable, or a renamed `cfg!`.
- An allowed `#[cfg(test)]` item that changes what production code resolves to, such as a `use` that shadows a glob import, or an inherent method that takes priority over a trait method.
- A test-gated arm for a production variant that has the same name as a test-only variant of another enum, because variants are recognised by name.

### Domain Profiles

| Rule | Rejects |
| --- | --- |
| `profile.async-required` | Production code with an `async fn` or `async` block in a crate without the `async` profile. See [Domain profiles](profiles.md#crates-that-need-async). |
| `profile.block-missing`, `profile.block-drift`, `profile.block-stale` | A crate-root `rsg:profile` block that is absent, edited, or left over. |
| `profile.clippy-missing`, `profile.clippy-drift`, `profile.clippy-stale` | A crate-local `clippy.toml` for `async` that is absent, edited, or left over. |

### Config integrity

| Rule | Rejects |
| --- | --- |
| `config.version-missing`, `config.version-mismatch` | A missing version pin, or one that differs from the installed `cargo-rsg`. |
| `config.workflow-tag-mismatch` | A reusable workflow tag that differs from the installed version. |
| `config.toolchain-missing`, `-invalid`, `-floating-channel`, `-below-baseline`, `-missing-component` | A `rust-toolchain.toml` that is absent, unreadable, floating (`stable`, `nightly`), older than the baseline, or missing `rustfmt` or `clippy`. |
| `config.workspace-lints-drift` | A managed lint that is missing or changed. Extra lints are allowed. |
| `config.member-lints-not-inherited` | A non-exempt member without `[lints] workspace = true`. |
| `config.rustfmt-missing`, `config.rustfmt-drift`, `config.clippy-missing`, `config.clippy-drift` | A managed `rustfmt.toml` or root `clippy.toml` that is absent, or that lost or changed a managed setting. |
| `config.clippy-check-unknown-package`, `config.clippy-check-contradictory-features` | An invalid [`clippy-checks`](adoption.md#extra-clippy-passes) entry. |
| `config.allow-dyn-trait-invalid` | An `allow-dyn-trait` entry with an empty reason, or a path that is absolute, contains `..`, or is the workspace root. |

Failures from Cargo and the optional tools are reported as `pipeline.fmt`, `pipeline.clippy`, `pipeline.clippy-checks`, `pipeline.feature-matrix`, `pipeline.doc`, `pipeline.test`, `pipeline.cargo-deny`, and `pipeline.cargo-semver-checks`. The message leaves out progress lines and passed tests, and stops after 100 lines.

### Dependency policy (`--ci` only)

`cargo rsg check --ci` runs `cargo-deny` for a `deny.toml` at the workspace root, and for one in any other non-exempt member directory. A member's file is run against that member alone, for the `[advisories]`, `[bans]`, `[licenses]`, and `[sources]` tables it declares. `pipeline.cargo-deny` is reported when a check fails, when `cargo-deny` is not installed, or when a member's file is invalid TOML or declares none of those tables. See [Adoption](adoption.md#dependency-policy-with-denytoml).

### Limits of the syntax checks

The `ast` rules read one file's syntax at a time and have no type information.

- Code inside macro invocations and `macro_rules!` bodies is not seen, and a `mod` declared by a macro is not followed.
- `use` and `type` aliases are followed only within the file that declares them. A type renamed in another file, or brought in by a glob import, is not recognised.
- Folder names in custom source paths outside the four standard directories are not checked.

## 5. Four-part anti-evasion policy

Four controls stop a hurried edit from weakening the guardrails unnoticed.

1. Require reasoned `#[expect]` attributes everywhere, with stale-expect denial. `clippy::allow_attributes`, `clippy::allow_attributes_without_reason`, and `rust::unfulfilled_lint_expectations` are all `deny`. Every suppression must use `#[expect(lint_name, reason = "...")]` and fails once it is no longer needed.
2. Ban blanket and crate-root escapes. `cargo-rsg` rejects every crate-root `#![allow(...)]` and `#![expect(...)]` outside generated code, apart from the [test-root exception for `disallowed_methods`](profiles.md#blocking-calls-in-tests), and rejects lint-group suppressions (`warnings`, `clippy::all`, `clippy::pedantic`, `clippy::restriction`).
3. Keep exceptions local. Lints use `deny`, which a local `#[expect]` can override. An exception (an isolated `unsafe` FFI wrapper, a clamped cast, or a blocking-pool call) covers the smallest possible item or expression and gives a reason.
4. Print a deterministic Production-vs.-Test suppression audit. Every `cargo rsg check` run lists all `#[expect]` and `#[allow]` attributes with their `reason` strings, grouped into Production and Test, along with the `exempt-crates` and `allow-dyn-trait` entries. Suppressions in exempt crates are listed and counted separately.

## 6. Generated-code exemptions

Generated source files are exempt from style and suppression checks only when included from `OUT_DIR` (standard `build.rs` codegen) or listed in `[workspace.metadata.rust-style-guide] generated-paths` (or `[package.metadata.rust-style-guide] generated-paths` in single-crate repos). A file counts as `OUT_DIR` output when every item in it is an `include!` of an `OUT_DIR` path. Modules declared by a generated file are still checked. A comment such as `// @generated` does not exempt a file, because anyone can add one.

## 7. Informational signals and explicit exclusions

### Non-failing informational signals

- `--diff-base <ref>` reports which workspace crates changed relative to a git ref.
- A large-file hint flags a production file with more than 500 lines, not counting `#[cfg(test)]` items. Test files and exempt crates get no hint, and there is no hard line ceiling.

### Universal Core exclusions

- `clippy::panic_in_result_fn` is excluded because it flags `assert!` inside `Result`-returning functions, conflicting with our [Philosophy](philosophy.md) permitting targeted internal-invariant assertions (`assert!` and `debug_assert!`). `clippy::unwrap_in_result` already flags `Result::unwrap`/`expect` inside `Result`-returning functions.
- `clippy::indexing_slicing` is excluded from the Universal Core to avoid noisy false positives on idiomatic slice indexing. It is left to the reserved [`high-assurance`](profiles.md#reserved-profiles) profile.
- A Core-level `std::sync::mpsc::channel` ban is excluded because `disallowed-methods` fires inside `#[cfg(test)]` and mechanical `sync_channel(N)` replacement risks deadlocks in synchronous graphs. It is enforced in the `async` Domain Profile where it is both unbounded and executor-blocking.
- Hard file-LOC caps, diff blast-radius hard fails, and per-crate suppression budgets are excluded because a numeric ceiling can be met without fixing the design.
- `clippy::let_underscore_must_use` is excluded because Clippy's own help for `unused_result_ok` recommends `let _ =`, which that lint would reject. `cargo-rsg` [requires a comment on the discard](#discards-and-test-branches) instead.
- `..Default::default()`, raw `*_id` fields, `Deref` on newtypes, and `"x".into()` stay [Judgment Rules](rules/naming-and-types.md), because a syntax check without type information would report too many false positives.
- The baseline sets nothing under `[workspace.lints.cargo]`. `cargo-rsg` checks workspace lint inheritance itself, and unused dependencies do not fail the check. `cargo-machete` is available as an optional CI advisory.
