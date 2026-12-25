# Errors and panics

Back to [README](../../README.md) · [Agent contract](../../agent-contract.md) · [Philosophy](../philosophy.md) · [Deterministic guardrails](../guardrails.md) · [Domain profiles](../profiles.md) · [Adoption](../adoption.md)

## Typed errors in domain modules

You **SHOULD** return typed error enums that implement `std::error::Error`, `Debug`, and `Display` inside domain modules whenever callers need to branch on specific failures. Name error enums after the failure domain and omit the enum prefix from variant names.

```rust
use std::fmt;

#[derive(Debug, PartialEq, Eq)]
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

For public library error contracts (`#[non_exhaustive]` enums, opaque error structs, and banning type-erased errors from public signatures), see the `library` profile in [Domain profiles](../profiles.md).

## Error handling in binaries and applications

At top-level application boundaries (CLI commands, background jobs, HTTP handlers), you **SHOULD** attach context and format readable error chains, using `anyhow::Error` or `eyre::Report` when a crate already depends on one. Keep typed enums inside internal domain modules whenever callers need to match on specific failure variants.

## Propagation and `Result` aliases

Use `?` with `From` implementations (or `#[from]` when using `thiserror`) to lift submodule errors cleanly into a crate-level error enum. A crate can define a crate-local `Result` alias when one error type dominates.

```rust
pub type Result<T> = std::result::Result<T, OrderError>;
```

When defining a custom `Result<T>` alias, keep `std::result::Result<T, E>` explicit whenever a function returns a different error type so readers can see the actual type immediately.

You **MUST NOT** return `Result<_, String>` from production code (enforced in [Deterministic guardrails](../guardrails.md#one-sanctioned-way)). A `String` cannot be matched on, and it hides what can fail.

Where a user-facing boundary hides an underlying parser error on purpose, keep `.map_err(|_| ...)` with a reasoned `#[expect(clippy::map_err_ignore, reason = "...")]`. Naming the binding (`.map_err(|_error| ...)`) avoids the lint but still drops the underlying error, so it is not an alternative.

## Discarding a `Result`

You **MUST** handle every `Result`. When a failure really can be ignored, write `let _ = ...` and say why in a comment directly above it or after it on the same line. The same holds for any discarded value in production code (enforced in [Deterministic guardrails](../guardrails.md#discards-and-test-branches)).

```rust
pub fn acknowledge(shutdown: &std::sync::mpsc::Sender<()>) {
    // The receiver is only gone when shutdown has already finished.
    let _ = shutdown.send(());
}
```

You **MUST NOT** discard through `.ok()`. `clippy::unused_result_ok` rejects `result.ok();`, and `cargo-rsg` rejects `let _ = result.ok();` even with a comment, because `.ok()` hides that an error was dropped. You **MUST NOT** hide a discard in `let _ignored = ...;` either. No check catches it when the value comes from a function call.

## Panic and assertion policy

Production panic bans are enforced automatically (see [Deterministic guardrails](../guardrails.md)), while `#[cfg(test)]` and `tests/` remain exempt for `.unwrap()`, `.expect()`, and `panic!()`.

- **MUST NOT** call `.unwrap()`, `panic!()`, `todo!()`, `unimplemented!()`, or `unreachable!()` in production code.
- **SHOULD** propagate fallible operations with `?`, `.ok_or(...)`, or pattern matching.
- **SHOULD** reserve `assert!`, `debug_assert!`, and `.expect("invariant")` strictly for internal programming bugs that types cannot cheaply express. State the exact invariant in the message (for example `.expect("regex literal is verified at compile time")`).
- **SHOULD** use `.get(index)` for dynamic indexing when bounds are not guaranteed.

`clippy::unreachable` has no test exemption in Clippy. Inside tests, use `panic!("...")` or `assert!` when a branch should fail the test. Returning `Result<(), Box<dyn std::error::Error>>` from fallible tests often produces cleaner failures with `?`.
