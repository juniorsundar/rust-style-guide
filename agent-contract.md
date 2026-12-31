# Agent contract

<!-- rsg:repo-only:begin -->
Back to [README](README.md) · [Philosophy](docs/philosophy.md) · [Deterministic guardrails](docs/guardrails.md) · [Domain profiles](docs/profiles.md) · [Adoption](docs/adoption.md)

`cargo rsg contract` prints this summary. Follow the links for reasons and examples.
<!-- rsg:repo-only:end -->

## The Four Cs

Resolve trade-offs in strict priority order.

1. Correctness. Make invalid states unrepresentable and fail explicitly.
2. Clarity. Optimize for local reasoning.
3. Confidence. Test what types cannot prove and verify every compiler-blind boundary.
4. Cost. Keep runtime behavior and compile times predictable.

## Universal Core rules

1. Default to one crate. Add a crate only for proc macros, two or more existing in-tree consumers, an independent publish cycle, a measured `cargo build --timings` bottleneck, or async I/O that would otherwise force the `async` profile onto a synchronous crate. Keep workspace dependency depth at 2 hops by default and 3 at most. See [Crates and workspaces](docs/rules/crates-and-workspaces.md).
2. Inherit workspace lints with `[lints] workspace = true`, set `publish = false` or `publish = true` on every crate with a library target, set `default-features = false` on runtime dependencies whose `default` feature is not empty, and keep Cargo features additive and positively named. See [Crates and workspaces](docs/rules/crates-and-workspaces.md).
3. Group modules by product domain, use `foo.rs` plus `foo/bar.rs` with no `mod.rs`, and keep `lib.rs` and parent modules free of business logic. Extend existing domain modules before adding new files. See [Modules and layout](docs/rules/modules-and-layout.md).
4. Do not create grab-bag or ticket-numbered files, modules, or types (`utils`, `common`, `misc`, `helpers`, `shared`, `data`, `info`, `obj`, `item`, `val`, `temp`, `foo`, `fix_1423.rs`). Place generated code in its own module and `#[cfg]` gates at module boundaries. See [Modules and layout](docs/rules/modules-and-layout.md) and [Naming and types](docs/rules/naming-and-types.md).
5. Model invariants with domain newtypes and closed enums. See [Naming and types](docs/rules/naming-and-types.md).
   - Use fixed-width integers for wire and domain data (`usize` for indexing).
   - Spell identifiers with full domain words (allowing only standard tokens like `id`, `io`, `fmt`, `cfg`, `len`, `buf`, `tx`/`rx`, `fn`).
   - Prefer concrete types over single-implementation traits.
   - In binaries and `publish = false` crates, dispatch over a closed enum whose arms only delegate, and use `dyn` only for `Error`, `Future`, or `Fn*` behind a `type` alias.
   - Name every enum variant in a `match`. Do not use `_`.
   - Use a two-variant enum where a function with other parameters would take a `bool`.
   - Take paths as `&Path` or `PathBuf`. Do not use `impl Into<PathBuf>`.
   - List every field of project structs (`..Default::default()` is for external option structs and test fixtures).
   - Give identifiers newtypes outside wire and storage structs.
   - Do not implement `Deref` on a newtype.
   - Hide `Arc<Mutex<T>>` behind domain handles.
6. Return `Result` with a typed error for recoverable failures. Do not use `String` as the error type. Handle every `Result`. A production `let _ = ...`, `_ = ...`, or `drop` of anything but a variable, field, or tuple of those needs a `//` comment saying why, above or beside it. Do not discard through `.ok()`, even with a comment, and do not hide a discard in `let _ignored = x`. Do not use `.unwrap()`, `.expect()`, `panic!()`, `todo!()`, `unimplemented!()`, `unreachable!()`, or `dbg!()` in production. Reserve `assert!` and `debug_assert!` for internal programming bugs, and mark an `.expect("invariant")` that guards one with `#[expect(clippy::expect_used, reason = "...")]`. See [Errors and panics](docs/rules/errors-and-panics.md).
7. Borrow before cloning, clone reference-counted handles with `Arc::clone(&handle)`, prefer `.to_owned()` over `.into()` for `&str` to `String`, preallocate on hot paths, keep imports explicit (no wildcard imports), and bound all external work with explicit domain-derived capacity, timeout, and recursion limits. See [Code and concurrency](docs/rules/code-and-concurrency.md).
8. Do not hold `std::sync` lock guards or `RefCell` borrows across `.await`. Isolate any `unsafe` or FFI behind a small safe wrapper with `#[expect(unsafe_code, reason = "...")]`, one unsafe operation per block, and a `// SAFETY:` comment. A crate with `async fn` or `async` blocks in production code declares the `async` profile. See [Code and concurrency](docs/rules/code-and-concurrency.md).
9. Separate pure decision logic from I/O for direct testing, test error paths and compiler-blind boundaries alongside happy paths, group integration tests under `tests/integration/main.rs`, which starts with `#![cfg(test)]`, with `pub(crate)` helpers in `support.rs`, and do not leave unapproved `#[ignore]` tests. In binaries and `publish = false` crates, fake an I/O boundary only with a `#[cfg(test)]` variant on a closed dispatch enum. Production code must behave the same under test. See [Testing](docs/rules/testing.md).
10. Keep comments to two or three sentences that explain why the code is the way it is. Write them only for hidden constraints, unidiomatic choices, bug-fix context, and `unsafe` invariants. Do not narrate code. Update or delete stale comments near any code you change. Document every `unsafe fn` with `# Safety`. See [Documentation](docs/rules/documentation.md).
11. Do not weaken managed configs, profile blocks, or crate-root lints. Use narrow `#[expect(lint, reason = "...")]` for legitimate local exceptions. Run `cargo rsg check --quick` during iteration and `cargo rsg check` before finishing. See [Deterministic guardrails](docs/guardrails.md) and [Adoption](docs/adoption.md).

<!-- rsg:profile:library:begin -->
## Profile `library`

1. Return typed `#[non_exhaustive]` error enums from public APIs by default, or opaque error structs with `kind()` or predicates when semver insulation or `Result` size warrants them. Do not expose `Box<dyn Error>`, `anyhow`, or `eyre` in public signatures.
2. Do not write directly to stdout or stderr or call `std::process::exit`. Return structured values or errors to the caller.
3. Keep every Cargo feature additive and positively named so `--no-default-features` and `--all-features` both pass Clippy.
4. Keep public re-exports deliberate, document all public items concisely, and implement `Debug` on all public types. See [Domain profiles](docs/profiles.md).
<!-- rsg:profile:library:end -->

<!-- rsg:profile:async:begin -->
## Profile `async`

1. Keep blocking calls (`std::thread::sleep`, blocking `std::net`, blocking `std::fs`) and heavy CPU work off async worker threads by offloading to a dedicated blocking pool.
2. Use bounded channels with explicit backpressure. Unbounded channels are banned (`std::sync::mpsc::channel` and unbounded runtime channels).
3. Attach explicit, domain-derived timeouts to all network and external I/O boundaries.
4. Bound spawned task lifetimes, propagate cancellation, and guard any non-cancellation-safe operation across `.await` points. Keep futures small (`clippy::large_futures = "deny"`).
5. Keep synchronous logic in crates without this profile. The blocking-call bans apply to tests too, so where a test needs one, use a reasoned `#[expect(clippy::disallowed_methods)]` on the test module or test target root. See [Domain profiles](docs/profiles.md).
<!-- rsg:profile:async:end -->
