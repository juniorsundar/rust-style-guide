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

Plain data transfer objects and config structs with no cross-field invariants **MAY** use public fields. On externally published library structs that may gain fields later, add `#[non_exhaustive]` (note that `#[non_exhaustive]` prevents downstream callers from constructing the struct with literal syntax, so provide a constructor).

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

Prefer implementing standard traits (`From`, `TryFrom`, `FromStr`, `Default`) for type conversions. Use inherent `from_x` or `try_from_x` methods when a conversion takes extra context or has multiple variants that do not fit one trait implementation.

Skip `get_` prefixes on field accessors. Write `order.total()` and `user.email()`.

Add `#[must_use]` deliberately on public pure functions, constructors, and builder methods whose return values should not be silently discarded.

```rust
#[must_use]
pub fn with_timeout(mut self, timeout: Duration) -> Self {
    self.timeout = timeout;
    self
}
```

## Trait and API design

Start with concrete structs and enums. Introduce a trait only when at least two concrete implementations exist today (such as a real backend and an in-memory test double) or when external callers must extend behavior. Speculative single-implementation traits add boilerplate and hide call graphs.

Choose the simplest dispatch mechanism that fits the boundary.

- Use concrete types inside internal domain modules where polymorphism is unnecessary.
- Use generics (`impl Trait` or `<T: Trait>`) on small hot-path helpers or when callers need zero-cost specialization.
- Use trait objects (`&dyn Trait` or `Box<dyn Trait>`) at plugin boundaries, startup wiring, or heterogeneous collections to keep compile times and binary sizes small.

Keep synchronization wrappers (`Arc<Mutex<T>>`, `Arc<RwLock<T>>`) internal to a struct. Expose clean methods on a domain handle (`QueueHandle::push(&self, job)`) so callers do not manage locks directly.

```rust
// Good public API hides the synchronization primitive.
#[derive(Clone)]
pub struct JobQueue {
    inner: std::sync::Arc<std::sync::Mutex<Vec<Job>>>,
}

impl JobQueue {
    pub fn push(&self, job: Job) {
        self.inner.lock().expect("job queue lock poisoned").push(job);
    }
}
```

## Banned grab-bag names

You **MUST NOT** use these words as the entire name of a module, file, or type.

`utils`, `common`, `misc`, `helpers`, `shared`, `data`, `info`, `obj`, `item`, `val`, `temp`, `foo`, and any name containing a ticket or issue number (such as `fix_1423.rs` or `jira_88`).

Enforcement is split across two tools.

- [scripts/check-structure.py](scripts/check-structure.py) checks `src/` trees for banned filenames, banned module directory names, and ticket-numbered files.
- `disallowed-names` in [clippy.toml](clippy.toml) catches placeholder local variable and field bindings (`foo`, `bar`, `baz`, `misc`, `temp`, `tmp`).

Compound domain names are allowed because they describe a real concept (`OrderItem`, `HostInfo`, `process_spawn`, `handle_event`, `JoinHandle`). The ban applies to standalone generic names that hide what the file or type owns.

For shared integration-test helpers, prefer `tests/integration/support.rs` (see [Tests and tooling](tests-and-tooling.md)). If an existing repository already uses `tests/common/mod.rs`, keep it or rename it during cleanup.
