# Testing

Back to [README](../../README.md) · [Agent contract](../../agent-contract.md) · [Philosophy](../philosophy.md) · [Deterministic guardrails](../guardrails.md) · [Domain profiles](../profiles.md) · [Adoption](../adoption.md)

## Type-first testing

You **SHOULD** model states, modes, and outcomes as closed enums and domain newtypes before writing tests so invalid transitions cannot compile. Write tests for the residual observable behavior, state transitions, and external boundaries the compiler cannot prove. Avoid brittle tests that merely mirror internal implementation steps.

## Structural testability

You **SHOULD** separate pure decision logic from I/O and side effects so core behavior is directly testable with plain values. Avoid introducing speculative single-implementation mock traits or `#[cfg(test)]` production backdoors solely to make a function testable.

## Boundary and negative cases

You **SHOULD** test error paths, rejection paths, boundary inputs, and compiler-blind invariants alongside happy paths.

- For every `unsafe` wrapper, write targeted tests covering edge lengths, alignment, and drop behavior, and run Miri where applicable.
- Verify that invalid inputs return the expected typed error variants instead of panicking or silently succeeding.
- You **MUST NOT** leave unapproved `#[ignore]` attributes in default test targets (enforced in [Deterministic guardrails](../guardrails.md)). Gate slow or environment-dependent tests behind an opt-in Cargo feature or register them in `allow-ignored-tests` metadata with an explicit reason.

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

You **MUST** group integration tests under a single entry point at `tests/integration/main.rs` with submodules for each area and a shared `support.rs` module for test helpers (enforced in [Deterministic guardrails](../guardrails.md)).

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

For running the full check pipeline, quick inner-loop checks, and CI integration, see [Adoption](../adoption.md).
