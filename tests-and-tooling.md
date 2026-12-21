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

Returning `Result` from fallible tests lets you use `?` and prints the failing error directly. Keep helper types inside `#[cfg(test)] mod tests` private or `pub(crate)` because `unreachable_pub` flags `pub` items inside private test modules.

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
mod billing;
mod orders;
mod support;
```

Mark shared helpers in `tests/integration/support.rs` as `pub(crate)` so `unreachable_pub` does not flag them. Cargo compiles this whole tree into one test binary while still letting you filter individual tests with `cargo test orders::`.

## Machine-checked configuration files

Keep tool-enforceable style checks in config files so CI catches them automatically without human review.

1. Copy [rust-toolchain.toml](rust-toolchain.toml) to pin `rustc`, `rustfmt`, and `clippy` to one release.
2. Copy [rustfmt.toml](rustfmt.toml) for Edition 2024 formatting overrides (for Edition 2021 projects, change `style_edition` to `"2021"`).
3. Copy [clippy.toml](clippy.toml) for tightened line and boolean-parameter bounds, disallowed placeholder local bindings, and automatic test exemptions for `unwrap_used`, `expect_used`, and `panic`.
4. Paste [workspace-lints.toml](workspace-lints.toml) into your root `Cargo.toml` and opt each ready crate in with `[lints] workspace = true`.
5. Copy [scripts/check-structure.py](scripts/check-structure.py) into CI to reject banned grab-bag and ticket-numbered filenames in `src/`.

```toml
# Member Cargo.toml
[lints]
workspace = true
```

Keep three details in mind when applying [workspace-lints.toml](workspace-lints.toml).

- Setting `priority = -1` on `all` and `pedantic` lets individual overrides (`module_name_repetitions = "allow"`) win cleanly.
- Under `cargo clippy -- -D warnings`, both `warn` and `deny` fail CI. The split stays useful during local development, where `deny` marks hard invariants and `warn` surfaces cleanup items without stopping `cargo clippy`.
- Published or shared library crates can opt into stricter crate-level lints in `src/lib.rs` (`#![warn(missing_docs, missing_debug_implementations)]` and `#![warn(clippy::print_stdout, clippy::print_stderr)]`) without forcing those checks on binary crates or integration test targets.

When a specific line has a valid reason to bypass a lint, use `#[expect(..., reason = "...")]`. The `allow_attributes` and `allow_attributes_without_reason` lints in [workspace-lints.toml](workspace-lints.toml) enforce this automatically.

```rust
#[expect(
    clippy::cast_possible_truncation,
    reason = "length is bounded by MAX_PACKET_SIZE"
)]
let len = payload.len() as u16;
```

## CI checks

Run formatting, linting, rustdoc lints, tests, and structural checks in CI. `cargo doc` is required to enforce `[workspace.lints.rustdoc]` (`broken_intra_doc_links`), because `cargo clippy` and `cargo test --doc` do not run rustdoc lints.

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --document-private-items
cargo test --workspace
cargo test --doc
python3 scripts/check-structure.py
```

When a workspace has optional features, add `--no-default-features` and per-package clippy passes so workspace feature unification cannot hide missing dependencies or imports.

```bash
cargo clippy --workspace --no-default-features -- -D warnings
cargo clippy -p my-crate --all-targets -- -D warnings
```

For larger projects, add `cargo deny check` to catch advisories, disallowed licenses, and duplicate crate versions.
