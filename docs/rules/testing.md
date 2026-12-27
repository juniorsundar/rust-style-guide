# Testing

Back to [README](../../README.md) · [Agent contract](../../agent-contract.md) · [Philosophy](../philosophy.md) · [Deterministic guardrails](../guardrails.md) · [Domain profiles](../profiles.md) · [Adoption](../adoption.md)

## Type-first testing

You **SHOULD** model states, modes, and outcomes as closed enums and domain newtypes before writing tests so invalid transitions cannot compile. Write tests for the residual observable behavior, state transitions, and external boundaries the compiler cannot prove. Avoid brittle tests that repeat the implementation's internal steps.

## Structural testability

You **SHOULD** separate pure decision logic from I/O and side effects so core behavior is directly testable with plain values. Do not add a mock trait with a single implementation only to make a function testable.

When an I/O boundary cannot be tested with plain values, fake it with a `#[cfg(test)]` variant on a closed internal dispatch enum. In a binary or a `publish = false` crate, this is the only way to fake one. The fake exists only in unit-test builds of that crate, and each match arm only delegates.

```rust
// src/mailer.rs
#[derive(Debug)]
pub enum Mailer {
    Smtp(SmtpMailer),
    #[cfg(test)]
    Fake(FakeMailer),
}

#[derive(Debug)]
pub struct SmtpMailer {
    relay: std::net::SocketAddr,
}

#[derive(Debug)]
pub struct MailError(pub std::io::Error);

impl From<std::io::Error> for MailError {
    fn from(error: std::io::Error) -> Self {
        Self(error)
    }
}

impl SmtpMailer {
    #[must_use]
    pub fn new(relay: std::net::SocketAddr) -> Self {
        Self { relay }
    }

    fn send(&self, message: &str) -> Result<(), MailError> {
        use std::io::Write as _;

        let timeout = std::time::Duration::from_secs(5);
        let mut stream = std::net::TcpStream::connect_timeout(&self.relay, timeout)?;
        stream.set_write_timeout(Some(timeout))?;
        stream.write_all(message.as_bytes())?;
        Ok(())
    }
}

impl Mailer {
    pub fn send(&self, message: &str) -> Result<(), MailError> {
        match self {
            Self::Smtp(smtp) => smtp.send(message),
            #[cfg(test)]
            Self::Fake(fake) => fake.send(message),
        }
    }
}

pub fn send_receipt(mailer: &Mailer, total_cents: u64) -> Result<(), MailError> {
    mailer.send(&format!("paid {total_cents}"))
}

#[cfg(test)]
#[derive(Debug)]
pub struct FakeMailer {
    outbox: std::sync::mpsc::SyncSender<String>,
}

#[cfg(test)]
impl FakeMailer {
    fn send(&self, message: &str) -> Result<(), MailError> {
        self.outbox
            .try_send(message.to_owned())
            .map_err(|error| MailError(std::io::Error::other(error)))
    }
}

#[cfg(test)]
mod tests {
    use super::{FakeMailer, MailError, Mailer, send_receipt};

    #[test]
    fn receipt_states_the_total() -> Result<(), MailError> {
        let (outbox, sent) = std::sync::mpsc::sync_channel(1);
        send_receipt(&Mailer::Fake(FakeMailer { outbox }), 250)?;

        assert_eq!(sent.try_recv(), Ok("paid 250".to_owned()));
        Ok(())
    }
}
```

Production code **MUST NOT** behave differently under test (enforced in [Deterministic guardrails](../guardrails.md#discards-and-test-branches)). Test-only modules, items, methods, enum variants, and the arms for those variants are allowed, because they only add to test builds. An item declared inside a function body counts as a statement, so it cannot be test-gated.

Tests under `tests/` link against the library built without `cfg(test)`, so they cannot see the fake and should exercise real boundaries. A component test that needs a fake becomes a unit test under `src/`.

## Boundary and negative cases

You **SHOULD** test error paths, rejection paths, boundary inputs, and compiler-blind invariants alongside happy paths.

- For every `unsafe` wrapper, write targeted tests covering edge lengths, alignment, and drop behavior, and run Miri where applicable.
- Verify that invalid inputs return the expected typed error variants instead of panicking or silently succeeding.
- You **MUST NOT** leave unapproved `#[ignore]` attributes in default test targets (enforced in [Deterministic guardrails](../guardrails.md)). Gate slow or environment-dependent tests behind an opt-in Cargo feature, or list them in `allow-ignored-tests` metadata. In both cases give the attribute a reason (`#[ignore = "needs a live database"]`). The same applies to an `ignore` inside `cfg_attr`, unless Cargo features alone decide it (see [Deterministic guardrails](../guardrails.md#suppressions-and-ignored-tests)).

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
#![cfg(test)]

mod billing;
mod orders;
mod support;
```

You **MUST** start `tests/integration/main.rs` with `#![cfg(test)]` (enforced in [Deterministic guardrails](../guardrails.md#source-layout)). The attribute changes nothing in the build, because Cargo always compiles the target as a test. Clippy needs it to treat helper functions as test code. Without it, an `.unwrap()` or `.expect()` in a helper outside a `#[test]` function is rejected when the crate sits in a subdirectory of the workspace. Do not add it to a benchmark or an example, because an example is not compiled as a test and would lose its code.

Mark shared helpers in `tests/integration/support.rs` as `pub(crate)` so `unreachable_pub` does not flag them. Cargo compiles this whole tree into one test binary while still letting you filter individual tests with `cargo test orders::`.

For running the full check pipeline, quick inner-loop checks, and CI integration, see [Adoption](../adoption.md).
