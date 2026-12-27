# Code and concurrency

Back to [README](../../README.md) · [Agent contract](../../agent-contract.md) · [Philosophy](../philosophy.md) · [Deterministic guardrails](../guardrails.md) · [Domain profiles](../profiles.md) · [Adoption](../adoption.md)

## Function and file size

You **SHOULD** prefer early returns (`let ... else`, `?`, `if ... { return; }`) to keep nesting shallow and control flow linear.

```rust
pub fn apply_coupon(order: &mut Order, code: Option<&str>) -> Result<(), CouponError> {
    let Some(code) = code else {
        return Ok(());
    };
    let coupon = lookup_coupon(code)?;
    if coupon.is_expired() {
        return Err(CouponError::Expired);
    }
    order.discount_percent = coupon.percent;
    Ok(())
}
```

Function length, cognitive complexity, and argument counts are checked automatically, and a `bool` parameter next to any other parameter is rejected (enforced in [Deterministic guardrails](../guardrails.md)).

File size requires human judgment. When a file grows past roughly 400 to 600 lines or starts holding unrelated domain concepts, split it along domain boundaries.

## Imports

You **MUST NOT** use glob re-exports (`pub use foo::*;`) at module facades, because they hide the public API and invite name collisions.

In non-test code, you **MUST NOT** use `use crate::*;` or `use super::*;` (enforced via `wildcard_imports` in [Deterministic guardrails](../guardrails.md)). Keep imports explicit so a reader can see where every symbol comes from.

Rely on the managed `rustfmt.toml` for import ordering and formatting (see [Deterministic guardrails](../guardrails.md)). Do not add unstable `rustfmt` options like `imports_granularity = "Module"` on a stable toolchain, because stable `rustfmt` ignores them with exit code 0.

## Borrowing and cloning

You **SHOULD** borrow function inputs (`&T`, `&str`, `&[T]`) unless the function needs ownership. Treating `.clone()` as a reflex to silence the borrow checker hides ownership flow and hurts performance.

```rust
pub fn format_label(name: &str, tags: &[String]) -> String {
    format!("{name} ({})", tags.join(", "))
}
```

You **MUST** clone a reference-counted handle as `Arc::clone(&handle)` or `Rc::clone(&handle)`, so a reader can see that only the handle is copied (enforced in [Deterministic guardrails](../guardrails.md)).

You **SHOULD** write `.to_owned()` to turn a `&str` into a `String`, because it names the operation. Use `.into()` for other target types, such as `PathBuf` or a framework's string type.

Prefer preallocation (`Vec::with_capacity`) and buffer reuse on hot paths. Keep mutable state owned by one struct or task. When you reach for `Arc<Mutex<T>>` across several modules, check whether passing messages or restructuring ownership removes the shared lock.

## Bounded work

You **MUST** bound work at every external and concurrent boundary with limits derived from the domain.

- **MUST NOT** use unbounded queues or channels for untrusted or bursty workloads. Set a capacity limit and apply backpressure.
- **MUST NOT** perform untimed network I/O or untimed retry loops. Set timeouts and a maximum number of retries from the domain budget.
- **MUST NOT** recurse over untrusted input (such as deeply nested JSON, user-supplied trees, or network packets). Use an explicit stack or a depth limit. Bounded recursion over trusted, fixed-shape data remains allowed.

## Macros

Keep project-local `macro_rules!` small and localized to remove mechanical repetition (such as implementing a trait for numeric primitives). Write regular functions, traits, and generics for control flow and business logic so tools and readers can trace calls directly.

## Concurrency and lock boundaries

You **MUST NOT** hold a `std::sync::MutexGuard`, `std::sync::RwLock` guard, or `RefCell` borrow across an `.await` point (enforced in [Deterministic guardrails](../guardrails.md)). Drop the guard in a short scope before awaiting, or use an async-aware primitive when contention crosses `.await`.

```rust
let snapshot = {
    #[expect(
        clippy::expect_used,
        reason = "a poisoned lock means another thread panicked mid-update"
    )]
    let state = shared.lock().expect("state lock poisoned");
    state.pending_count()
};
send_metric(snapshot).await;
```

You **SHOULD** prefer channels (message passing) over shared locks for coordinating independent threads or tasks.

A crate with an `async fn` or `async` block in production code **MUST** declare the `async` profile in [Domain profiles](../profiles.md#crates-that-need-async), which covers blocking-call bans, cancellation safety, bounded async channels, and task lifetime management.

## Unsafe code and FFI

`unsafe_code` is set to `deny` across the Universal Core (see [Deterministic guardrails](../guardrails.md)). A crate that needs FFI, custom allocators, or SIMD can opt in locally on one function or module with `#[expect(unsafe_code, reason = "...")]` while keeping the rest of the crate safe. Crates with zero `unsafe` needs can strengthen to `#![forbid(unsafe_code)]` in `src/lib.rs`.

Follow four rules whenever `unsafe` is required.

- **MUST** isolate raw pointers and FFI calls inside a small internal module and expose a safe Rust wrapper that enforces lifetimes and bounds through the type system.
- **MUST** mark C-ABI structs and enums with `#[repr(C)]` and validate lengths, null pointers, and UTF-8 at the boundary before turning raw data into Rust references.
- **MUST** write a `// SAFETY:` comment above every `unsafe` block and keep one unsafe operation per block (enforced in [Deterministic guardrails](../guardrails.md)).
- **MUST** document every `unsafe impl Send` or `unsafe impl Sync` with a `// SAFETY:` comment explaining why cross-thread transfer or shared access cannot cause a data race or dangling pointer.

```rust
use std::marker::PhantomData;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ByteSpan<'a> {
    ptr: *const u8,
    len: usize,
    _lifetime: PhantomData<&'a [u8]>,
}

impl<'a> ByteSpan<'a> {
    #[must_use]
    pub fn from_slice(bytes: &'a [u8]) -> Self {
        Self {
            ptr: bytes.as_ptr(),
            len: bytes.len(),
            _lifetime: PhantomData,
        }
    }

    #[must_use]
    pub fn as_slice(&self) -> &'a [u8] {
        #[expect(unsafe_code, reason = "FFI span wrapper borrows bytes for lifetime 'a")]
        // SAFETY: `self.ptr` and `self.len` came from a valid `&'a [u8]` slice
        // whose lifetime is tied to `self` via `PhantomData<&'a [u8]>`.
        unsafe {
            std::slice::from_raw_parts(self.ptr, self.len)
        }
    }
}
```
