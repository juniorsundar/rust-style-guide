# Naming and types

Back to [README](../../README.md) · [Agent contract](../../agent-contract.md) · [Philosophy](../philosophy.md) · [Deterministic guardrails](../guardrails.md) · [Domain profiles](../profiles.md) · [Adoption](../adoption.md)

## Domain types, units, and integer widths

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

You **SHOULD** use fixed-width integers (`u32`, `u64`, `i64`) or domain newtypes for wire formats, persisted records, and domain quantities, and keep `usize` for memory indexing and collection lengths.

When raw primitives are required at config, JSON, SQL, or FFI boundaries, include the unit in the field name (`timeout_ms`, `max_size_bytes`).

Plain data transfer objects and config structs with no cross-field invariants can use public fields. Avoid implementing `Deref` on a newtype just to inherit methods from its inner type. Implement explicit methods or `AsRef` when needed.

## Full-word naming

You **SHOULD** spell identifiers out with complete domain words and explicit units. Reject ad-hoc abbreviations (`mgr`, `ctx_val`, `proc_cnt`, `usr_cfg`) that force readers to guess what a symbol means. Only standard Rust and systems tokens (`id`, `io`, `fmt`, `cfg`, `len`, `buf`, `tx`/`rx`, `fn`) are acceptable abbreviations.

## Constructors and conversion prefixes

Follow standard Rust method naming conventions so callers can tell cost and ownership behavior at the call site.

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

Start with concrete structs and enums. You **SHOULD** introduce a trait only when at least two concrete implementations exist today or when external callers must extend behavior. Speculative single-implementation traits add boilerplate and hide call graphs.

Choose the simplest dispatch mechanism that fits the boundary.

- Use concrete types inside internal domain modules where polymorphism is unnecessary.
- Use generics (`impl Trait` or `<T: Trait>`) on small hot-path helpers or when callers need zero-cost specialization.
- Use trait objects (`&dyn Trait` or `Box<dyn Trait>`) at plugin boundaries, startup wiring, or heterogeneous collections to keep compile times and binary sizes small.

You **SHOULD** keep synchronization wrappers (`Arc<Mutex<T>>`, `Arc<RwLock<T>>`) internal to a struct. Expose clean methods on a domain handle (`QueueHandle::push(&self, job)`) so callers do not manage locks directly.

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

You **MUST NOT** use these words as the entire name of a module, file, or type (enforced in [Deterministic guardrails](../guardrails.md)).

`utils`, `common`, `misc`, `helpers`, `shared`, `data`, `info`, `obj`, `item`, `val`, `temp`, `foo`, and any name containing a ticket or issue number (such as `fix_1423.rs` or `jira_88`).

Compound domain names are allowed because they describe a real concept (`OrderItem`, `HostInfo`, `process_spawn`, `handle_event`, `JoinHandle`). The ban applies to standalone generic names that hide what the file or type owns.

For shared integration-test helpers, place them in `tests/integration/support.rs` (see [Testing](testing.md)).
