# Naming and types

Back to [README](README.md).

## Domain types and units

Inside Rust code, you **SHOULD** represent domain values, units, and validated invariants with dedicated types so the compiler prevents mix-ups.

```rust
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct UserId(u64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Email(String);

impl Email {
    pub fn parse(raw: impl Into<String>) -> Result<Self, InvalidEmail> {
        let value = raw.into();
        if value.contains('@') && !value.contains(char::is_whitespace) {
            Ok(Self(value))
        } else {
            Err(InvalidEmail(value))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

pub struct RetryPolicy {
    pub max_attempts: u32,
    pub timeout: Duration,
}
```

Keep the inner field of a validated newtype private so callers construct it through the validating constructor.

When raw primitives are required at config, JSON, SQL, or FFI boundaries, include the unit in the field name (`timeout_ms`, `max_size_bytes`).

Plain data transfer objects and config structs with no cross-field invariants **MAY** use public fields. On public library structs that may gain fields later, add `#[non_exhaustive]` so adding fields stays backwards compatible.

Avoid implementing `Deref` on a newtype just to inherit methods from its inner type. Implement explicit methods or `AsRef` when needed.

## Constructors and conversion prefixes

Follow the standard Rust method naming conventions so callers can tell the cost and ownership behavior at the call site.

| Pattern | Meaning | Example |
| --- | --- | --- |
| `new(...)` | Cheap, infallible construction | `Ledger::new()` |
| `with_x(...)` | Alternate constructor or consuming builder step (`self -> Self`) | `Vec::with_capacity(64)`, `Client::new().with_timeout(d)` |
| `as_x(&self)` | Cheap reference-to-reference borrow | `email.as_str()` |
| `to_x(&self)` | Potentially expensive conversion that may allocate or compute | `addr.to_string()`, `num.to_be_bytes()` |
| `into_x(self)` | Consumes `self` and returns the converted value | `email.into_inner()` |

Prefer implementing standard traits (`From`, `TryFrom`, `FromStr`, `Default`) for type conversions. Use inherent `from_x` methods when a conversion takes extra context or has multiple variants that do not fit one trait implementation.

Skip `get_` prefixes on field accessors. Write `order.total()` and `user.email()`.

Add `#[must_use]` to pure functions, constructors, and builder methods whose return values should not be silently discarded.

```rust
#[must_use]
pub fn with_timeout(mut self, timeout: Duration) -> Self {
    self.timeout = timeout;
    self
}
```

## Banned grab-bag names

You **MUST NOT** use these words as the entire name of a module, file, or type.

`utils`, `common`, `misc`, `helpers`, `shared`, `data`, `info`, `obj`, `item`, `val`, `temp`, `foo`, and any name containing a ticket or issue number (such as `fix_1423.rs` or `jira_88`). Clippy enforces placeholder binding names automatically via `disallowed-names` in [clippy.toml](clippy.toml).

Compound domain names are allowed because they describe a real concept (`OrderItem`, `HostInfo`, `process_spawn`, `handle_event`, `JoinHandle`). The ban applies to standalone generic names that hide what the file or type owns.

For shared integration-test helpers, prefer `tests/integration/support.rs` (see [Tests and tooling](tests-and-tooling.md)). If an existing repository already uses `tests/common/mod.rs`, keep it or rename it during cleanup.
