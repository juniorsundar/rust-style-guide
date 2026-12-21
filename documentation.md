# Documentation

Back to [README](README.md).

## Code as source of truth

Treat every comment and doc block as code you have to maintain. Each change or bug fix can make nearby prose wrong, and stale prose misleads readers faster than missing prose.

Write clear types, module names, and function names first. Add a comment only when the code cannot express the information on its own.

## Useful comments

A comment is worth keeping when it removes confusion the code does not show.

- Intent or a hidden constraint a reader would not guess.
- An unidiomatic choice, stated right beside the code so a future editor does not "fix" it back.
- The reason a bug fix or workaround holds.
- Safety invariants on `unsafe` code.

```rust
// Retry once on conflict because the upstream gateway drops the first
// request after an idle connection resets.
if response.status() == StatusCode::CONFLICT {
    return send_request(client, payload).await;
}
```

```rust
// Intentionally keep a linear scan here. Lists stay under 20 items and
// hashing strings was slower in benchmarks.
let found = items.iter().find(|item| item.name == target);
```

Keep comments to two or three sentences. If you need a longer explanation or struggle to phrase a comment clearly, simplify the code or rename the symbols first.

## Unnecessary comments

Avoid comments that add maintenance weight without new information.

- Restating type names, field names, or signatures (`/// Maximum retry attempts.` above `pub max_attempts: u32`).
- Narrating code step by step. Trust the reader to read Rust.
- Decorative section-divider comments (`// --- Helpers ---`). Split into modules or helper functions when a file needs structure.
- Prose module lists inside `src/lib.rs`. The `mod` declarations already list the modules and cannot go out of sync.

## Provisional code and external links

Mark temporary or unfinished code directly in the comment along with the condition for replacing it.

```rust
// TODO(after v2 migration) drop the legacy string fallback once all rows store UUIDs.
```

```rust
// shortcut: load the full table into memory until record count exceeds 10k.
```

Link external sources when they save a real search.

- Link the original source when code is adapted or copied.
- Link an RFC, protocol spec, or hardware reference when the code implements a non-obvious rule.
- Link the issue number that holds a design decision. Avoid linking internal ADRs or wiki pages that move independently of the code and rot.

## Doc comments (`//!` and `///`)

Apply the same anti-debt rule to rustdoc comments.

- **Crate and module headers (`//!`).** Add a one-line `//!` summary only when the crate or module name alone does not explain its role. Skip boilerplate headers on self-explanatory files.
- **Internal crates and applications.** Do not turn on blanket `missing_docs` or `missing_errors_doc`. Document only items whose contract, invariants, or edge cases are not obvious from the signature and typed error enum.
- **Published libraries.** Crates shipped to external consumers **SHOULD** opt into `#![warn(missing_docs)]` (and optionally `clippy::missing_errors_doc` and `clippy::missing_panics_doc`) in `src/lib.rs`, keep each summary brief, and put API examples in runnable doctests verified by `cargo test --doc`.
- **Unsafe functions (`# Safety`).** Every `unsafe fn` **MUST** carry a `# Safety` section listing the invariants callers must uphold. `clippy::missing_safety_doc`, `clippy::undocumented_unsafe_blocks`, and `rustdoc::broken_intra_doc_links` in [workspace-lints.toml](workspace-lints.toml) check safety docs and doc links automatically.

```rust
/// Applies a percentage discount, rounding down to whole cents.
///
/// ```
/// use shop::orders::apply_discount;
///
/// assert_eq!(apply_discount(199, 10)?, 180);
/// # Ok::<(), shop::orders::OrderError>(())
/// ```
pub fn apply_discount(subtotal_cents: u64, percent: u8) -> Result<u64, OrderError> {
    if percent > 100 {
        return Err(OrderError::InvalidDiscount(percent));
    }
    Ok(subtotal_cents - (subtotal_cents * u64::from(percent)) / 100)
}
```

Whenever you edit a function or module, update or delete any nearby comment that no longer matches.
