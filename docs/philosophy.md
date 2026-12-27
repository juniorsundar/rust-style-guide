# Philosophy

Back to [README](../README.md) · [Agent contract](../agent-contract.md) · [Deterministic guardrails](guardrails.md) · [Domain profiles](profiles.md) · [Adoption](adoption.md)

The Philosophy of `rust-style-guide` is a set of design values to apply before writing code. The Judgment Rules give concrete guidance, and [Deterministic guardrails](guardrails.md) lists the checks a tool enforces.

## The Four Cs

When design goals conflict, resolve trade-offs in strict priority order.

1. Correctness. Make invalid states unrepresentable and fail explicitly.
2. Clarity. Optimize for local reasoning.
3. Confidence. Test what types and enums cannot prove, and verify every compiler-blind boundary.
4. Cost. Keep runtime behavior and compile times predictable.

## Rust-native admission filter

Do not restate guarantees that `rustc` already enforces by default. Memory safety, ownership and borrowing, data-race freedom, null-free `Option`, and exhaustive `match` come from the compiler. Every principle below covers what `rustc` cannot verify on its own, or places where code routinely works around it.

## Twelve principles

### 1. Correctness

1. Encode invariants in types. Use domain newtypes, closed enums, and lightweight typestates so invalid states cannot compile. Avoid primitive obsession and ambiguous boolean flags.
2. Separate recoverable failure from programming bugs. Return typed `Result` values for external and caller-recoverable failures, and handle every error explicitly. Ban `.unwrap()`, `.expect()`, `panic!()`, `todo!()`, `unimplemented!()`, and `unreachable!()` in production. Reserve `assert!` and `debug_assert!` for internal bugs that types cannot cheaply express, and give an `.expect("invariant")` that guards one a reasoned exception.
3. Isolate compiler-blind boundaries. Confine `unsafe`, FFI, async cancellation, and lock boundaries behind small, safe wrappers with explicit `// SAFETY:` invariants and deterministic cleanup. Do not hold blocking locks across `.await` or starve async executors.

### 2. Clarity

4. Favor local reasoning. A reader should understand and edit a module without chasing trait hierarchies, proc macros, or grab-bag files (`utils`, `helpers`, `common`). Prefer concrete types, direct control flow, and domain-named modules over speculative abstractions.
5. Use complete, accurate names. Spell identifiers out with domain terms and explicit units (or typed wrappers like `Duration`). Reject ad-hoc abbreviations and placeholder names, allowing only standard Rust and systems tokens (`id`, `io`, `fmt`, `cfg`, `len`, `buf`, `tx`/`rx`, `fn`).
6. Reserve comments for intent. Keep comments brief and rare, using them for hidden constraints, non-obvious trade-offs, bug-fix context, and `unsafe` invariants. Do not narrate code, keep stale comments, or write design-journal prose in source files.

### 3. Confidence

7. Constrain pathways with types before writing tests. Model states, modes, and outcomes as closed enums and domain types so invalid transitions cannot compile. Write tests for the residual observable behavior, state transitions, and external boundaries the compiler cannot prove, and avoid tests that repeat the implementation.
8. Structure code so that it can be tested. Separate pure decision logic from I/O and side effects so core behavior is directly testable, without speculative single-implementation mock traits. Where an I/O boundary cannot be tested with plain values, unit tests in the same crate may fake it with a `#[cfg(test)]` variant on a closed internal dispatch enum, which production builds compile out. `#[cfg(test)]` branches inside business logic stay banned.
9. Verify compiler-blind boundaries and negative cases. Test `unsafe` invariants (with Miri where applicable), error paths, rejection paths, and edge cases. A test suite that only exercises happy paths or silences failures gives false confidence.

### 4. Cost

10. Ban unbounded work at the boundary. Reject unbounded queues, untimed I/O or retries, and recursion over untrusted input. Require explicit, domain-derived limits and cancellation rules.
11. Borrow before cloning and choose integer sizes deliberately. Prefer borrowing, preallocation, and reuse over gratuitous `.clone()` calls and hot-path allocation churn. Use fixed-width integers (or domain newtypes) for wire, persisted, and domain data, and keep `usize` for memory indexing.
12. Add a dependency or a crate only when it is worth its compile time. Every dependency has a cost, and proc macros cost the most, so prefer twenty lines of `std` to a micro-crate. Keep routine changes inside a single crate with shallow workspace dependency depth so incremental builds stay fast.

## Design stances

### Panics and assertions

Model invariants in types first, return `Result` for all fallible or external paths, and keep `.unwrap()`, `.expect()`, `panic!()`, `todo!()`, `unimplemented!()`, and `unreachable!()` banned in production. Targeted `assert!` and `debug_assert!` remain permitted for internal programming bugs only. An `.expect("invariant")` that guards such a bug carries `#[expect(clippy::expect_used, reason = "...")]`, so the suppression audit lists every one. Per-function assertion quotas are left to specialized Domain Profiles.

### Structural bans and numeric limits

Prefer hard structural bans (no unbounded channels, no untimed I/O or retries, no recursion over untrusted input) over "do only up to N" ceilings that invite arbitrary constants or contorted code written just to pass a threshold. Numeric runtime limits must be domain-derived, and unavoidable size heuristics act as refactoring signals.

### Maintenance cost

Coding agents have made code cheap to write and rewrite. Reading and maintaining it still takes time, and so does enforcing rules on it. Prefer a strict rule that a tool can check over a looser one that needs judgment, even when following it takes more code. Where a rule would need a special case to avoid a rare false alarm, make the rule stricter. The checks are code too, so remove one that costs more to maintain than it protects.

### Allocation, recursion, and integer widths

Idiomatic heap allocation (with a borrow-and-preallocate bias) and bounded recursion over trusted fixed-shape data remain allowed in the Universal Core. Zero-post-init allocation, total recursion bans, and `usize` bans are left to opt-in Domain Profiles.

### Library errors

Default to typed `#[non_exhaustive]` error enums in libraries. Opaque error structs (exposing a `kind()` method or predicates, plus optional backtrace capture) are permitted when semver insulation or `Result` size warrants them. Use type-erased error crates only at application and binary boundaries.

### Compile-time simplicity

Favor simple domain types over complicated type-level code. Keep workspace architecture shallow and dependencies minimal so local iteration and CI stay fast.
