# Domain profiles

Back to [README](../README.md) · [Agent contract](../agent-contract.md) · [Philosophy](philosophy.md) · [Deterministic guardrails](guardrails.md) · [Adoption](adoption.md)

A Domain Profile is a small, opt-in, per-crate overlay on the Universal Core that adds or tightens Judgment Rules and Deterministic Guardrails where a crate's domain constraints genuinely diverge.

## Monotonic stacking model

Domain Profiles are strictly monotonic and stackable.

- A profile only adds or tightens rules. It cannot relax a Universal Core guardrail.
- Stacking multiple profiles on one crate (for example `profiles = ["library", "async"]`) is the conflict-free set union of their rules, where `deny` wins over `warn`.
- Unknown or reserved profile names are rejected by `cargo-rsg`.

### Workspace composition

In multi-crate workspaces, every non-exempt member retains `[lints] workspace = true` for the Universal Core and declares its profiles in its own `Cargo.toml`.

```toml
[package.metadata.rust-style-guide]
profiles = ["library", "async"]
```

`cargo rsg sync` reconciles standard crate-local files so plain `cargo clippy` and IDE (`rust-analyzer`) diagnostics match CI automatically.

- Crate-root `#![deny(...)]` blocks are managed between `// rsg:profile-begin` and `// rsg:profile-end` delimiters.
- Merged crate-local `clippy.toml` files are generated only when an active profile adds `clippy.toml` bans (currently `async`). Because Clippy replaces the workspace root `clippy.toml` whenever a crate-local `clippy.toml` exists, `cargo-rsg` always generates a merged superset containing the Universal Core, project-local metadata bans, and active profile bans.

## Active profiles

### `library`

Use `library` for shared internal libraries and published crates.

#### Library guardrails

- Crate-root `deny` lints apply to the `lib` target root (`src/lib.rs`) only in mixed `lib`+`bin` packages (`missing_docs`, `missing_debug_implementations`, `unreachable_pub`, `clippy::print_stdout`, `clippy::print_stderr`, and `clippy::exit`).
- No crate-local `clippy.toml` is required because `allow-print-in-tests = true` is already set in the Universal Core root `clippy.toml`.
- When a `library` crate defines Cargo features, `cargo rsg check` verifies compilation under both `--no-default-features` and `--all-features`.
- Publishable `library` crates can opt into `cargo-semver-checks` via `cargo rsg check --ci` and the reusable workflow.

#### Library judgment rules

- **MUST** return typed `#[non_exhaustive]` error enums from public APIs by default. Opaque error structs (exposing a `kind()` method or predicates, plus optional `Backtrace` capture) are permitted when semver insulation or `Result` size warrants them. Never expose `Box<dyn Error>`, `anyhow`, or `eyre` in public library signatures.
- **MUST NOT** write directly to stdout/stderr or call `std::process::exit`. Return structured values or errors and let the binary caller decide presentation and exit codes.
- **MUST** keep every Cargo feature additive and positively named so `--all-features` and `--no-default-features` both compile cleanly.
- **SHOULD** keep public re-exports deliberate, document all public items concisely, and implement `Debug` on all public types.

### `async`

Use `async` for crates that define or drive `async` tasks, networked services, or async I/O.

#### Async guardrails

- Crate-root `deny` lint `clippy::large_futures` applies to both `lib` and `bin` roots in mixed `lib`+`bin` packages (escalated from Universal Core `warn` to `deny`).
- A merged crate-local `clippy.toml` adds `disallowed-methods` entries banning blocking standard-library calls on async executors (`std::thread::sleep`, blocking `std::net`, and blocking `std::fs` operations) and unbounded channels across `std::sync::mpsc::channel` and common async runtimes (`tokio`, `futures`, `async_channel`). Runtime-specific paths use `allow-invalid = true` so crates on another executor still parse cleanly.

#### Async judgment rules

- **SHOULD** keep domain logic executor-agnostic. `std::sync::Mutex` remains allowed for short, non-awaited critical sections (protected by Core's `clippy::await_holding_lock = "deny"`). Multi-threaded executors that require `Send` futures may optionally enable `clippy::future_not_send` locally.
- **MUST** bound spawned task lifetimes, propagate cancellation cleanly, and document or guard any non-cancellation-safe operation across `.await` points.
- **MUST** use bounded channels with explicit backpressure and attach explicit, domain-derived timeouts to all network and external I/O boundaries.
- **MUST** offload synchronous I/O, compression, and heavy CPU work onto a dedicated blocking pool to keep async worker threads responsive. Where a blocking-pool helper legitimately calls `std::fs` or `std::net`, scope a narrow `#[expect(clippy::disallowed_methods, reason = "...")]` to that call site.

## Reserved future profiles

Two profile slots are reserved in the design and cannot be selected in `Cargo.toml` today.

- `no-std` is planned for embedded, kernel, and allocation-restricted targets where `std` is unavailable.
- `high-assurance` is planned for safety- or finance-critical systems requiring zero-post-init heap allocation, total recursion bans, `usize` bans, per-function assertion-density quotas, or `clippy::indexing_slicing`.

### Profile admission bar

Promoting a reserved slot, or adding a new Domain Profile, requires meeting four criteria.

1. The constraints apply to a distinct class of Rust crates and would cause unacceptable false positives in the Universal Core.
2. Every rule adds to or tightens the Universal Core without relaxing any baseline guardrail.
3. The profile includes at least one concrete Deterministic Guardrail backed by positive and negative verification tests.
4. The rules are validated against real projects before promotion.
