# Documentation

Back to [README](../../README.md) · [Agent contract](../../agent-contract.md) · [Philosophy](../philosophy.md) · [Deterministic guardrails](../guardrails.md) · [Domain profiles](../profiles.md) · [Adoption](../adoption.md)

## Comment policy

Treat every comment and doc block as code you have to maintain. Each change or bug fix can make nearby prose wrong, and a wrong comment misleads readers more than a missing one.

Write clear types, module names, and function names first. Add a comment only when the code cannot express the information on its own. Use it to explain why the code is the way it is, because the code already shows what it does.

Every merge that changes behaviour updates or deletes the comments that described the old behaviour.

## Useful comments

Keep a comment when it tells the reader something the code does not show.

- Intent or a hidden constraint a reader would not guess.
- An unidiomatic choice, stated right beside the code so a future editor does not revert it.
- The reason a bug fix or workaround is correct.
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

You **SHOULD** keep comments to two or three sentences. If you need a longer explanation or struggle to phrase a comment clearly, simplify the code or rename the symbols first.

## Unnecessary comments

Avoid comments that tell the reader nothing new, because they still have to be maintained.

- Restating type names, field names, or signatures (`/// Maximum retry attempts.` above `pub max_attempts: u32`).
- Narrating code step by step. The reader can read Rust.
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

Link an external source when it saves the reader a search.

- Link the original source when code is adapted or copied.
- Link an RFC, protocol spec, or hardware reference when the code implements a non-obvious rule.
- Link the issue where a design decision was made. Avoid linking internal ADRs or wiki pages that change separately from the code and go out of date.

## Doc comments (`//!` and `///`)

The comment policy also applies to rustdoc comments.

- Add a one-line `//!` crate or module summary only when the crate or module name alone does not explain its role. Skip boilerplate headers on self-explanatory files.
- In internal crates and applications, document only items whose contract, invariants, or edge cases are not obvious from the signature and typed error enum.
- For shared or published libraries, opt into the `library` profile (see [Domain profiles](../profiles.md)), keep each summary brief, and put API examples in runnable doctests, which `cargo test` runs.
- Every `unsafe fn` **MUST** carry a `# Safety` section listing the invariants callers must uphold. Clippy's `missing_safety_doc` reports this for public functions only, so check private ones in review.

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

Whenever you edit a function or module, you **SHOULD** update or delete any nearby comment that no longer matches.
