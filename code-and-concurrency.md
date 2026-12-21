# Code and concurrency

Back to [README](README.md).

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

Function length (80 lines), cognitive complexity (25), argument counts (7), and boolean parameter counts (2) are checked automatically by [clippy.toml](clippy.toml) and [workspace-lints.toml](workspace-lints.toml).

File size requires human judgment. When a file grows past roughly 400 to 600 lines or starts holding unrelated domain concepts, split it along domain boundaries.

## Imports

You **MUST NOT** use glob re-exports (`pub use foo::*;`) at module facades, because they hide the public API and invite name collisions.

In non-test code, you **MUST NOT** use `use crate::*;` or `use super::*;`. Keep imports explicit so a reader can see where every symbol comes from.

`wildcard_imports = "deny"` in [workspace-lints.toml](workspace-lints.toml) blocks arbitrary module globs in library and binary modules while intrinsically permitting `use super::*;` inside `#[cfg(test)]` modules, `Enum::*`, and crate preludes.

Rely on [rustfmt.toml](rustfmt.toml) for import ordering and formatting. Do not add unstable `rustfmt` options like `imports_granularity = "Module"` on a stable toolchain, because stable `rustfmt` ignores them with exit code 0.

## Borrowing and cloning

You **SHOULD** borrow function inputs (`&T`, `&str`, `&[T]`) unless the function needs ownership. Treating `.clone()` as a reflex to silence the borrow checker hides ownership flow and hurts performance.

```rust
pub fn format_label(name: &str, tags: &[String]) -> String {
    format!("{name} ({})", tags.join(", "))
}
```

Keep mutable state owned by one struct or task. When you reach for `Arc<Mutex<T>>` across several modules, pause and check whether passing messages or restructuring ownership removes the shared lock.

## Macros

Keep project-local `macro_rules!` small and localized to remove mechanical repetition (such as implementing a trait for numeric primitives). Write regular functions, traits, and generics for control flow and business logic so tools and readers can trace calls directly.

## Async and concurrency

Async Rust introduces failure modes the compiler does not always catch.

- **MUST NOT** hold a `std::sync::MutexGuard` or `std::sync::RwLock` guard across an `.await` point. Enforced by `await_holding_lock` and `await_holding_refcell_ref` in [workspace-lints.toml](workspace-lints.toml). Drop the guard in a short scope before awaiting, or use an async-aware primitive when contention crosses `.await`.

```rust
let snapshot = {
    let state = shared.lock().expect("state lock poisoned");
    state.pending_count()
};
send_metric(snapshot).await;
```

- **MUST NOT** run blocking file I/O, synchronous network calls, or heavy CPU loops directly on an async worker thread. Offload them with `tokio::task::spawn_blocking` (or the equivalent for your runtime) or a dedicated thread pool.
- **SHOULD** prefer channels (message passing) over shared locks for coordinating independent tasks.
- **SHOULD** check cancellation safety inside `select!` loops. Dropping a future mid-flight must leave state consistent and must not silently lose already-read data.
- Remember that spawned tasks on multi-threaded runtimes require `Send + 'static`. Pass owned handles or cheap `Arc` clones into spawned tasks, and join or cancel tasks cleanly on shutdown.

## Unsafe code and FFI

[workspace-lints.toml](workspace-lints.toml) sets `unsafe_code = "deny"` by default. It uses `deny` (not `forbid`) so a crate that genuinely needs FFI, custom allocators, or SIMD can opt in locally on one function or module with `#[expect(unsafe_code, reason = "...")]` while keeping the rest of the crate safe. Crates with zero `unsafe` needs may strengthen to `#![forbid(unsafe_code)]` in `src/lib.rs`.

Follow four rules whenever `unsafe` is required.

- Isolate raw pointers and FFI calls inside a small internal module and expose a safe Rust wrapper that enforces lifetimes and bounds through the type system.
- Mark C-ABI structs and enums with `#[repr(C)]` and validate lengths, null pointers, and UTF-8 at the boundary before turning raw data into Rust references.
- Write a `// SAFETY:` comment above every `unsafe` block and keep one unsafe operation per block (`undocumented_unsafe_blocks` and `multiple_unsafe_ops_per_block` in [workspace-lints.toml](workspace-lints.toml) enforce both).
- Every `unsafe impl Send` or `unsafe impl Sync` **MUST** carry a `// SAFETY:` comment explaining why cross-thread transfer or shared access cannot cause a data race or dangling pointer.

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
