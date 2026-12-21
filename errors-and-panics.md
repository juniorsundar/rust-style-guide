# Errors and panics

Back to [README](README.md).

## Typed errors in libraries

Public library APIs **MUST** return typed error enums that implement `std::error::Error`, `Debug`, and `Display`. Keep `Box<dyn std::error::Error>` out of public library signatures so callers can match on failure variants.

Name error enums after the failure domain and omit the enum prefix from variant names to satisfy `clippy::enum_variant_names`. Add `#[non_exhaustive]` on public library error enums so new variants do not break downstream `match` blocks.

```rust
use std::fmt;

#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum OrderError {
    NotFound(u64),
    InvalidDiscount(u8),
}

impl fmt::Display for OrderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(id) => write!(f, "order {id} was not found"),
            Self::InvalidDiscount(pct) => write!(f, "discount {pct}% is out of range"),
        }
    }
}

impl std::error::Error for OrderError {}
```

If a project already depends on `thiserror`, derive `thiserror::Error` to reduce `Display` and `From` boilerplate.

```rust
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum StorageError {
    #[error("failed to read record {id}")]
    Read { id: u64, #[source] source: std::io::Error },
    #[error("corrupt checksum")]
    CorruptChecksum,
}
```

## Error handling in binaries and applications

At top-level application boundaries (CLI commands, background jobs, HTTP handlers), you **MAY** use `anyhow::Error` or `eyre::Report` to attach context and print readable error chains. Keep typed enums inside internal domain modules whenever callers need to branch on specific failures.

## Propagation and `Result` aliases

Use `?` with `From` implementations (or `#[from]` when using `thiserror`) to lift submodule errors cleanly into a crate-level error enum. A crate **MAY** define a crate-local `Result` alias when one error type dominates.

```rust
pub type Result<T> = std::result::Result<T, OrderError>;
```

When defining a custom `Result<T>` alias, keep `std::result::Result<T, E>` explicit whenever a function returns a different error type so readers can see the actual type immediately.

## Panic policy

Production panic bans are enforced by [workspace-lints.toml](workspace-lints.toml) (`unwrap_used`, `panic`, `todo`, `unimplemented`, `unreachable`, `get_unwrap`, `unwrap_in_result`), while [clippy.toml](clippy.toml) exempts `#[cfg(test)]` and `tests/` from `unwrap_used`, `expect_used`, and `panic`.

- **MUST NOT** call `.unwrap()`, `panic!()`, `todo!()`, `unimplemented!()`, or `unreachable!()` in production code.
- **SHOULD** propagate fallible operations with `?`, `.ok_or(...)`, or pattern matching.
- **MAY** call `.expect("reason")` as the sanctioned escape hatch when an invariant makes failure impossible. State the guarantee in the message (for example `.expect("regex literal is verified at compile time")`). Projects that want to ban `.expect()` in production libraries can opt into `clippy::expect_used = "deny"` locally.
- **SHOULD** use `.get(index)` for dynamic indexing when bounds are not guaranteed. (`indexing_slicing` is left off by default because it fires on static literal indices like `slice[0]`, and high-assurance crates can opt in locally.)

Note that `clippy::unreachable` has no test exemption in Clippy. Inside tests, use `panic!("...")` or `assert!` when a branch should fail the test. Returning `Result<(), Box<dyn std::error::Error>>` from fallible tests often produces cleaner failures with `?`.
