# Tests and tooling

Back to [README](README.md).

## Unit tests

Co-locate unit tests inside the file they test using `#[cfg(test)] mod tests`. Name each test after the behavior it verifies and skip a `test_` prefix.

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_discount_above_hundred_percent() {
        let result = apply_discount(100, 120);
        assert_eq!(result, Err(OrderError::InvalidDiscount(120)));
    }

    #[test]
    fn parses_valid_config() -> Result<(), Box<dyn std::error::Error>> {
        let cfg = Config::from_toml("max_retries = 3")?;
        assert_eq!(cfg.max_retries, 3);
        Ok(())
    }
}
```

Returning `Result` from fallible tests lets you use `?` and prints the failing error directly.

## Integration tests and compile speed

In Cargo, every top-level file directly inside `tests/` compiles and links as a separate binary crate. Creating 25 separate `tests/<module>.rs` files forces Cargo to compile and link 25 executables on every `cargo test` run.

You **SHOULD** group integration tests under a single entry point at `tests/integration/main.rs` with submodules for each area and a shared `support.rs` module for test helpers.

```text
tests/
└── integration/
    ├── main.rs
    ├── billing.rs
    ├── orders.rs
    └── support.rs
```

```rust
// tests/integration/main.rs
//! Integration tests.

mod billing;
mod orders;
mod support;
```

Cargo compiles this whole tree into one test binary while still letting you filter individual tests with `cargo test orders::`.

## Deterministic configuration files

Keep tool-enforceable style checks in config files so CI catches them automatically without human review.

1. Copy [rust-toolchain.toml](rust-toolchain.toml) to pin `rustc`, `rustfmt`, and `clippy` to one release.
2. Copy [rustfmt.toml](rustfmt.toml) for stable formatting rules (100-column width, Unix line endings, sorted imports and modules, field-init and try shorthands).
3. Copy [clippy.toml](clippy.toml) for complexity thresholds, disallowed variable names, and automatic test exemptions for `.unwrap()`, `.expect()`, panics, and indexing.
4. Paste [workspace-lints.toml](workspace-lints.toml) into your root `Cargo.toml` and inherit it in every member crate.

```toml
# Member Cargo.toml
[lints]
workspace = true
```

Note two details when applying [workspace-lints.toml](workspace-lints.toml).

- Setting `priority = -1` on `all` and `pedantic` lets individual overrides (`module_name_repetitions = "allow"`) win cleanly.
- Published libraries consumed externally should add `#![warn(missing_docs)]` at the top of `src/lib.rs` so public docs are checked without tripping on test targets during `--all-targets` runs. Internal crates leave `missing_docs`, `missing_errors_doc`, and `missing_panics_doc` off to avoid low-value comment debt.

When a specific line has a valid reason to bypass a lint, use `#[expect(..., reason = "...")]`. The `allow_attributes` and `allow_attributes_without_reason` lints in [workspace-lints.toml](workspace-lints.toml) enforce this automatically.

```rust
#[expect(
    clippy::cast_possible_truncation,
    reason = "length is bounded by MAX_PACKET_SIZE"
)]
let len = payload.len() as u16;
```

## CI checks

You **MUST** run formatting, linting, and tests in CI.

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test --doc
```

When a workspace has optional features, run a check with `--no-default-features` and per-package clippy passes so workspace feature unification does not mask missing dependencies or imports. For larger projects, add `cargo deny check` to catch advisories, disallowed licenses, and duplicate crate versions.
