# Modules and layout

Back to [README](README.md).

## Binary and library split

For any non-trivial binary crate, you **SHOULD** put application logic in `src/lib.rs` and keep `src/main.rs` limited to argument parsing, config loading, wiring, and exit status handling.

```rust
// src/main.rs
use std::process::ExitCode;

fn main() -> ExitCode {
    match my_app::run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::FAILURE
        }
    }
}
```

This layout lets integration tests in `tests/` import your crate directly and keeps startup glue separate from testable code.

## Domain-based layout

You **SHOULD** group modules by product domain (`orders`, `billing`, `auth`). Avoid grouping by technical layers like `models`, `controllers`, and `handlers`. Domain grouping keeps related types, validation, and workflows close together, so a reader looking for order logic opens one folder.

Before creating a new file, check whether an existing domain module already owns the concept. Extend that module when it fits, avoiding parallel duplicate modules (for example creating `pricing.rs` alongside an existing `discounts.rs`).

Keep directory nesting to 2 or 3 levels from `src/`. Avoid folders that hold only a single file.

```text
src/
├── lib.rs
├── main.rs
├── config.rs
├── billing.rs
├── billing/
│   ├── invoice.rs
│   └── ledger.rs
└── orders.rs
```

## Module file layout

You **SHOULD** use the `foo.rs` plus `foo/bar.rs` layout introduced in Rust 2018. Having many `mod.rs` files fills editor tabs and file pickers with identical names. Pick one convention per repository and stay consistent.

## File cohesion

You **SHOULD** organize each file around one cohesive domain concept and name the file after that concept.

A concept often includes a main type plus its tightly related helper types and error enum. Keep them together until the file becomes hard to navigate (around 400 to 600 lines is a good signal to split).

```rust
// src/orders.rs
pub struct Order {
    id: OrderId,
    lines: Vec<OrderLine>,
}

pub struct OrderId(u64);

pub struct OrderLine {
    sku: String,
    quantity: u32,
}

pub enum OrderError {
    NotFound(OrderId),
    EmptyOrder,
}
```

Avoid splitting tiny helper types into 15-line sibling files like `order_id.rs` and `order_error.rs`. Over-splitting forces readers to open five files to understand one feature and widens field visibility across module boundaries.

Role-named files (`dispatch.rs`, `config.rs`, `metrics.rs`) are fine when a module groups functions or glue around a clear responsibility with no single dominant type.

Run [scripts/check-structure.py](scripts/check-structure.py) in CI to reject grab-bag and ticket-numbered filenames in `src/`.

## Parent module files

You **MUST** keep `lib.rs` and non-leaf parent modules (`billing.rs`) free of business logic. Limit them to module declarations, imports, re-exports, and module-level attributes (`#![...]`, `#[cfg(...)]`).

```rust
// src/billing.rs
mod invoice;
mod ledger;

pub use invoice::{Invoice, InvoiceError};
pub use ledger::Ledger;
```

## Privacy and public facades

You **SHOULD** keep items private by default and widen visibility step by step.

- Private (default) for helpers used inside one module.
- `pub(crate)` for internal types shared across modules in the same crate, and for shared helpers inside `#[cfg(test)]` modules or `tests/integration/support.rs` (since `unreachable_pub` flags unused `pub` items inside private or test modules).
- `pub` for items intentionally exposed outside the crate.

How you expose `pub` items depends on whether the crate is a library or an application.

- For **libraries**, re-export the stable public API from `lib.rs` or top-level feature facades and keep internal submodules private. Callers then import `my_crate::Invoice` or `my_crate::billing::Invoice`, leaving you free to move files inside the crate without breaking semver.
- For **applications**, expose cohesive feature modules (`pub mod billing;` or `pub(crate) mod billing;`). Dumping dozens of types into one flat re-export block at `lib.rs` creates merge conflicts and hides which domain owns a type.

## Generated code

You **MUST** place generated code (protobuf stubs, parser tables, build-script output) in its own clearly named module (for example `src/proto.rs`) or dedicated crate. Keep hand-written logic in sibling modules so regenerating files never overwrites manual edits.

## Conditional compilation (`#[cfg]`)

You **SHOULD** place platform or feature `#[cfg]` gates on module declarations or top-level items. Avoid scattering `#[cfg]` blocks inside function bodies.

```rust
// src/platform.rs
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub(crate) use unix::lock_file;
#[cfg(windows)]
pub(crate) use windows::lock_file;
```

Keeping `#[cfg]` at the boundary makes both implementations readable on their own and makes it clear which symbols every target must provide.
