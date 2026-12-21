# Agent contract

Back to [README](README.md).

A one-page summary of non-negotiable rules for coding agents and reviewers. Follow the links for rationale, exceptions, and code examples.

## Workspace and crate boundaries

1. Keep routine fixes and features inside one crate. Only add a crate when an observable trigger holds today (proc macros, two or more in-tree consumers, independent publish cycle, or measured `cargo build --timings` bottleneck). See [Crates and workspaces](crates-and-workspaces.md).
2. Keep workspace-member dependency depth at 2 hops by default and 3 at most, with stable code at the leaves and volatile product logic at the top. See [Crates and workspaces](crates-and-workspaces.md).
3. Keep `default-features = false` in member crates and keep Cargo features additive and positively named. See [Crates and workspaces](crates-and-workspaces.md).

## Modules, files, and naming

4. Check existing domain modules before adding a file. Extend an existing module when it already owns the concept, avoiding parallel duplicate modules. See [Modules and layout](modules-and-layout.md).
5. Never create grab-bag or ticket-numbered files or modules (`utils`, `common`, `misc`, `helpers`, `shared`, `data`, `info`, `obj`, `item`, `val`, `temp`, `foo`, `fix_1423.rs`). Enforced by [scripts/check-structure.py](scripts/check-structure.py). See [Naming and types](naming-and-types.md).
6. Keep `lib.rs` and parent module files free of business logic. Keep generated code in its own module and place `#[cfg]` gates at module boundaries. See [Modules and layout](modules-and-layout.md).
7. Prefer concrete types over speculative single-implementation traits, and keep `Arc<Mutex<T>>` out of public signatures. See [Naming and types](naming-and-types.md).

## Errors, concurrency, and safety

8. Never add `.unwrap()`, `panic!()`, `todo!()`, `unimplemented!()`, `unreachable!()`, or `dbg!()` in production code. Use `?`, pattern matching, or a justified `.expect("invariant")`. See [Errors and panics](errors-and-panics.md).
9. Return typed `Error` enums from public library APIs and keep `Box<dyn Error>` out of library signatures. See [Errors and panics](errors-and-panics.md).
10. Borrow before cloning, drop `std::sync` lock guards before `.await`, keep blocking work off async worker threads, and isolate any `unsafe` block behind a safe wrapper with `#[expect(unsafe_code, reason = "...")]` and a `// SAFETY:` comment. See [Code and concurrency](code-and-concurrency.md).

## Documentation, tests, and verification

11. Keep comments brief (two to three sentences) and add them only for hidden constraints, unidiomatic choices, bug-fix reasons, or `unsafe` invariants. Never restate names or narrate code. Update or delete stale comments when editing nearby code. See [Documentation](documentation.md).
12. Place new integration tests as submodules under `tests/integration/main.rs` with `pub(crate)` helpers in `support.rs`, avoiding extra top-level `tests/*.rs` binaries. See [Tests and tooling](tests-and-tooling.md).
13. Before finishing, run `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --document-private-items`, `cargo test --workspace`, `cargo test --doc`, and `python3 scripts/check-structure.py`. See [Tests and tooling](tests-and-tooling.md).
