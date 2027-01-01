# Domain profiles

Back to [README](../README.md) · [Agent contract](../agent-contract.md) · [Philosophy](philosophy.md) · [Deterministic guardrails](guardrails.md) · [Adoption](adoption.md)

A Domain Profile is a small set of extra rules that a crate opts into. It adds or tightens Judgment Rules and Deterministic Guardrails for crates whose domain needs more than the Universal Core.

## Monotonic stacking model

A crate can use several profiles at once. These rules decide how they combine.

- A profile only adds or tightens rules. It cannot relax a Universal Core guardrail.
- Stacking multiple profiles on one crate (for example `profiles = ["library", "async"]`) is the conflict-free set union of their rules, where `deny` wins over `warn`.
- Unknown or reserved profile names are rejected by `cargo-rsg`.

### Workspace composition

In multi-crate workspaces, every non-exempt member retains `[lints] workspace = true` for the Universal Core and declares its profiles in its own `Cargo.toml`.

```toml
[package.metadata.rust-style-guide]
profiles = ["library", "async"]
```

`cargo rsg sync` reconciles standard crate-local files, so plain `cargo clippy` and IDE (`rust-analyzer`) sessions report the same profile lints as CI. Run it after you change `profiles`.

- Crate-root `#![deny(...)]` blocks are managed between `// rsg:profile-begin` and `// rsg:profile-end` delimiters.
- Merged crate-local `clippy.toml` files are generated only when an active profile adds `clippy.toml` bans (`async`). In a single-crate repository those bans go into the root `clippy.toml`. Because Clippy replaces the workspace root `clippy.toml` whenever a crate-local `clippy.toml` exists, `cargo-rsg` always generates a merged superset containing the Universal Core, project-local metadata bans, and active profile bans.

## Active profiles

### `library`

Use `library` for shared internal libraries and published crates.

#### Library guardrails

- Crate-root `deny` lints apply to the `lib` target root (`src/lib.rs`) of every `library` crate (`missing_docs`, `missing_debug_implementations`, `unreachable_pub`, `clippy::print_stdout`, `clippy::print_stderr`, and `clippy::exit`). In a mixed `lib`+`bin` package they do not apply to the `bin` root.
- No crate-local `clippy.toml` is required because `allow-print-in-tests = true` is already set in the Universal Core root `clippy.toml`.
- When a `library` crate has a non-empty `[features]` table, `cargo rsg check` runs `cargo clippy -p <crate> -- -D warnings` once with `--no-default-features` and once with `--all-features`. These passes cover only the library and binary targets, and `--quick` skips them.
- Under `cargo rsg check --ci`, `cargo-semver-checks` is optional. If it is installed, it runs for each non-exempt, publishable `library` crate, and a reported problem fails the check. If it is not installed, the check still passes and prints the advisory note `cargo-semver-checks is not installed, so SemVer compatibility was not checked for: <crates>`. A crate with `publish = false`, set directly or inherited from the workspace, is not publishable.
- The reusable workflow installs `cargo-semver-checks` only with `cargo-semver-checks: true`. Set it for published libraries.

#### Library judgment rules

- **MUST** return typed `#[non_exhaustive]` error enums from public APIs by default. Opaque error structs (exposing a `kind()` method or predicates, plus optional `Backtrace` capture) are permitted when semver insulation or `Result` size warrants them. Do not expose `Box<dyn Error>`, `anyhow`, or `eyre` in public library signatures.
- **MUST NOT** write directly to stdout/stderr or call `std::process::exit`. Return structured values or errors and let the binary caller decide presentation and exit codes.
- **MUST** keep every Cargo feature additive and positively named so `--all-features` and `--no-default-features` both pass Clippy.
- **SHOULD** keep public re-exports deliberate, document all public items concisely, and implement `Debug` on all public types.

### `async`

Use `async` for crates that define or drive `async` tasks, networked services, or async I/O.

#### Crates that need `async`

A non-exempt crate whose production code contains an `async fn` or an `async` block must declare `async`. `cargo rsg check` reports `profile.async-required` otherwise, and there is no flag to opt out.

The one exception is an internal test-support crate, recognised from the workspace's own manifests. It sets `publish = false`, has no binary target, and at least one other member depends on it, all of them through `[dev-dependencies]` only.

Keep synchronous logic in crates without the profile, and put async I/O in its own crate around that core, which the [crate split criteria](rules/crates-and-workspaces.md#crate-split-criteria) allow. A synchronous crate that only needs a `std::future::poll_fn` adapter returns `impl Future` from a plain function, so it has no `async fn` or `async` block.

```rust
use std::future::poll_fn;
use std::task::Poll;

/// Resolves to the next queued value.
pub fn next_value(queue: &mut Vec<u32>) -> impl Future<Output = Option<u32>> {
    poll_fn(move |_context| Poll::Ready(queue.pop()))
}
```

#### Async guardrails

- Crate-root `deny` lint `clippy::large_futures` applies to both `lib` and `bin` roots in mixed `lib`+`bin` packages (escalated from Universal Core `warn` to `deny`).
- A merged crate-local `clippy.toml` adds `disallowed-methods` entries banning blocking standard-library calls on async executors (`std::thread::sleep`, the `std::net` connect and bind calls, the common `std::fs` functions, and the `Path` methods that wrap them) and unbounded channels across `std::sync::mpsc::channel` and common async runtimes (`tokio`, `futures`, `async_channel`). Runtime-specific paths use `allow-invalid = true` so Clippy accepts them in crates that use another executor.

#### Blocking calls in tests

Clippy has no test exemption for `disallowed_methods`, so these bans also apply to tests. A test, benchmark, or example root may suppress that one lint for the whole target. This is the only crate-root suppression `cargo-rsg` accepts. It must be an `expect` with a reason and name no other lint, and it appears in the test column of the suppression audit.

```rust
// tests/integration/main.rs
#![cfg(test)]
#![expect(
    clippy::disallowed_methods,
    reason = "tests read fixtures with blocking filesystem calls"
)]

#[test]
fn reads_the_manifest() -> std::io::Result<()> {
    let manifest = std::fs::read_to_string("Cargo.toml")?;
    assert!(manifest.contains("[package]"));
    Ok(())
}
```

For unit tests, put the `expect` on the test module. Add either one only where a banned call exists, because an unused `expect` fails the check.

```rust
#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "tests read fixtures with blocking filesystem calls"
)]
mod tests {
    #[test]
    fn reads_the_manifest() -> std::io::Result<()> {
        let manifest = std::fs::read_to_string("Cargo.toml")?;
        assert!(manifest.contains("[package]"));
        Ok(())
    }
}
```

#### Async judgment rules

- **SHOULD** keep domain logic executor-agnostic. `std::sync::Mutex` remains allowed for short, non-awaited critical sections (protected by Core's `clippy::await_holding_lock = "deny"`). Multi-threaded executors that require `Send` futures may optionally enable `clippy::future_not_send` locally.
- **MUST** bound spawned task lifetimes, propagate cancellation, and document or guard any non-cancellation-safe operation across `.await` points.
- **MUST** use bounded channels with explicit backpressure and attach explicit, domain-derived timeouts to all network and external I/O boundaries.
- **MUST** offload synchronous I/O, compression, and heavy CPU work onto a dedicated blocking pool to keep async worker threads responsive. Where a blocking-pool helper calls `std::fs` or `std::net`, scope a narrow `#[expect(clippy::disallowed_methods, reason = "...")]` to that call site.

## Reserved profiles

Two profile names are reserved and cannot be selected in `Cargo.toml`.

- `no-std` is for embedded, kernel, and allocation-restricted targets where `std` is unavailable.
- `high-assurance` is for safety- or finance-critical systems requiring zero-post-init heap allocation, total recursion bans, `usize` bans, per-function assertion-density quotas, or `clippy::indexing_slicing`.

### Profile admission criteria

Promoting a reserved slot, or adding a new Domain Profile, requires meeting four criteria.

1. The constraints apply to a distinct class of Rust crates and would cause unacceptable false positives in the Universal Core.
2. Every rule adds to or tightens the Universal Core, and none relaxes it.
3. The profile includes at least one concrete Deterministic Guardrail backed by positive and negative verification tests.
4. The rules are validated against real projects before promotion.
