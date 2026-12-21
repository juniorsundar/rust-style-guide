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

Function length (80 lines), cognitive complexity (25), argument counts (7), and boolean parameter counts (2) are enforced deterministically by [clippy.toml](clippy.toml) and [workspace-lints.toml](workspace-lints.toml).

File size requires human judgment. When a file grows past roughly 400 to 600 lines or starts holding unrelated domain concepts, split it along domain boundaries.

## Imports

You **MUST NOT** use glob re-exports (`pub use foo::*;`) at module facades, because they hide the public API and invite name collisions.

In non-test code, you **MUST NOT** use `use crate::*;` or `use super::*;`. Keep imports explicit so a reader can see where every symbol comes from.

Wildcard imports are enforced by `wildcard_imports = "deny"` in [workspace-lints.toml](workspace-lints.toml) paired with `warn-on-all-wildcard-imports = false` in [clippy.toml](clippy.toml). That combination blocks `use crate::*;` and arbitrary module globs while allowing `use super::*;` in tests, `Enum::*`, and crate preludes.

Rely on [rustfmt.toml](rustfmt.toml) for import ordering and formatting. Do not add unstable `rustfmt` options like `imports_granularity = "Module"` on a stable toolchain, because stable `rustfmt` ignores them with exit code 0.

## Borrowing and cloning

You **SHOULD** borrow function inputs (`&T`, `&str`, `&[T]`) unless the function needs ownership. Treating `.clone()` as a reflex to silence the borrow checker hides ownership flow and hurts performance. The `clone_on_ref_ptr`, `str_to_string`, and `rc_buffer` lints in [workspace-lints.toml](workspace-lints.toml) catch common accidental clones automatically.

```rust
// Prefer borrowing when reading.
pub fn format_label(name: &str, tags: &[String]) -> String {
    format!("{name} ({})", tags.join(", "))
}
```

Keep mutable state owned by one struct or task. When you reach for `Arc<Mutex<T>>` across several modules, pause and check whether passing messages or restructuring ownership removes the shared lock.

## Macros

Keep project-local `macro_rules!` small and localized to eliminate mechanical repetition (such as implementing a trait for numeric primitives). Write regular functions, traits, and generics for control flow and business logic so tools and readers can trace calls directly.

## Async and concurrency

Async Rust introduces failure modes the compiler does not always catch.

- **MUST NOT** hold a `std::sync::MutexGuard` or `std::sync::RwLock` guard across an `.await` point. Enforce this with `clippy::await_holding_lock`. Drop the guard in a short scope before awaiting, or use an async-aware primitive when contention crosses `.await`.

```rust
// Good: guard drops before the await.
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

## Unsafe code

Unsafe code is denied by default via `unsafe_code = "deny"` in [workspace-lints.toml](workspace-lints.toml). In crates that locally permit `unsafe_code` for FFI, custom allocators, or SIMD, isolate `unsafe` inside a small module with a safe public wrapper. The `undocumented_unsafe_blocks` and `multiple_unsafe_ops_per_block` lints enforce a `// SAFETY:` comment above every `unsafe` block and keep each block minimal.

```rust
// SAFETY: `ptr` comes from `NonNull::as_ptr` and stays valid for the lifetime of `self`.
let value = unsafe { *ptr };
```
