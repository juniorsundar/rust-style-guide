# Agent contract

<!-- rsg:repo-only:begin -->
Back to [README](README.md) · [Philosophy](docs/philosophy.md) · [Deterministic guardrails](docs/guardrails.md) · [Domain profiles](docs/profiles.md) · [Adoption](docs/adoption.md)

This contract is the single-source summary embedded in `cargo rsg contract`. Follow the links for rationale and examples.
<!-- rsg:repo-only:end -->

## The Four Cs

Resolve trade-offs in strict priority order.

1. Correctness. Make invalid states unrepresentable and fail explicitly.
2. Clarity. Optimize for local reasoning.
3. Confidence. Test what types cannot prove and verify every compiler-blind boundary.
4. Cost. Keep runtime behavior and compile times predictable.

## Universal Core rules

1. Default to one crate. Add a crate only for proc macros, two or more in-tree consumers today, an independent publish cycle, or a measured `cargo build --timings` bottleneck. Keep workspace dependency depth at 2 hops by default and 3 at most. See [Crates and workspaces](docs/rules/crates-and-workspaces.md).
2. Inherit workspace lints with `[lints] workspace = true`, set `default-features = false` on runtime dependencies that define a `default` feature, and keep Cargo features additive and positively named. See [Crates and workspaces](docs/rules/crates-and-workspaces.md).
3. Group modules by product domain, use `foo.rs` plus `foo/bar.rs` with no `mod.rs`, and keep `lib.rs` and parent modules free of business logic. Extend existing domain modules before adding new files. See [Modules and layout](docs/rules/modules-and-layout.md).
4. Never create grab-bag or ticket-numbered files, modules, or types (`utils`, `common`, `misc`, `helpers`, `shared`, `data`, `info`, `obj`, `item`, `val`, `temp`, `foo`, `fix_1423.rs`). Place generated code in its own module and `#[cfg]` gates at module boundaries. See [Modules and layout](docs/rules/modules-and-layout.md) and [Naming and types](docs/rules/naming-and-types.md).
5. Model invariants with domain newtypes and closed enums, use fixed-width integers for wire and domain data (`usize` for indexing), and spell identifiers with full domain words (allowing only standard tokens like `id`, `io`, `fmt`, `cfg`, `len`, `buf`, `tx`/`rx`, `fn`). Prefer concrete types over single-implementation traits and hide `Arc<Mutex<T>>` behind domain handles. See [Naming and types](docs/rules/naming-and-types.md).
6. Return typed `Result` values for recoverable failures and never discard `Result` with `let _ = ...` or `.ok()`. Never use `.unwrap()`, `panic!()`, `todo!()`, `unimplemented!()`, `unreachable!()`, or `dbg!()` in production. Reserve `assert!`, `debug_assert!`, and `.expect("invariant")` strictly for internal programming bugs. See [Errors and panics](docs/rules/errors-and-panics.md).
7. Borrow before cloning, preallocate on hot paths, keep imports explicit (no wildcard imports), and bound all external work with explicit domain-derived capacity, timeout, and recursion limits. See [Code and concurrency](docs/rules/code-and-concurrency.md).
8. Never hold `std::sync` lock guards or `RefCell` borrows across `.await`. Isolate any `unsafe` or FFI behind a small safe wrapper with `#[expect(unsafe_code, reason = "...")]`, one unsafe operation per block, and a `// SAFETY:` comment. See [Code and concurrency](docs/rules/code-and-concurrency.md).
9. Separate pure decision logic from I/O for direct testing, test error paths and compiler-blind boundaries alongside happy paths, group integration tests under `tests/integration/main.rs` with `pub(crate)` helpers in `support.rs`, and never leave unapproved `#[ignore]` tests. See [Testing](docs/rules/testing.md).
10. Keep comments brief (two to three sentences) and reserve them for hidden constraints, unidiomatic choices, bug-fix context, and `unsafe` invariants. Never narrate code or leave stale comments. Document every `unsafe fn` with `# Safety`. See [Documentation](docs/rules/documentation.md).
11. Never weaken managed configs, profile blocks, or crate-root lints. Use narrow `#[expect(lint, reason = "...")]` for legitimate local exceptions. Run `cargo rsg check --quick` during iteration and `cargo rsg check` before finishing. See [Deterministic guardrails](docs/guardrails.md) and [Adoption](docs/adoption.md).

<!-- rsg:profile:library:begin -->
## Profile `library`

1. Return typed `#[non_exhaustive]` error enums from public APIs by default, or opaque error structs with `kind()` or predicates when semver insulation or `Result` size warrants them. Never expose `Box<dyn Error>`, `anyhow`, or `eyre` in public signatures.
2. Never write directly to stdout or stderr or call `std::process::exit`. Return structured values or errors to the caller.
3. Keep every Cargo feature additive and positively named so `--no-default-features` and `--all-features` both compile cleanly.
4. Keep public re-exports deliberate, document all public items concisely, and implement `Debug` on all public types. See [Domain profiles](docs/profiles.md).
<!-- rsg:profile:library:end -->

<!-- rsg:profile:async:begin -->
## Profile `async`

1. Keep blocking calls (`std::thread::sleep`, blocking `std::net`, blocking `std::fs`) and heavy CPU work off async worker threads by offloading to a dedicated blocking pool.
2. Use bounded channels with explicit backpressure and never use unbounded channels (`std::sync::mpsc::channel` or unbounded runtime channels).
3. Attach explicit, domain-derived timeouts to all network and external I/O boundaries.
4. Bound spawned task lifetimes, propagate cancellation cleanly, and guard any non-cancellation-safe operation across `.await` points. Keep futures small (`clippy::large_futures = "deny"`). See [Domain profiles](docs/profiles.md).
<!-- rsg:profile:async:end -->
