# Modules and layout

Back to [README](../../README.md) · [Agent contract](../../agent-contract.md) · [Philosophy](../philosophy.md) · [Deterministic guardrails](../guardrails.md) · [Domain profiles](../profiles.md) · [Adoption](../adoption.md)

## Binary and library split

For any non-trivial binary crate, you **SHOULD** put application logic in the library target, in modules that `src/lib.rs` declares and re-exports, and keep `src/main.rs` limited to argument parsing, config loading, wiring, and exit status handling.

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

Keep directory nesting to 2 or 3 levels from `src/`. Avoid folders that contain only one file.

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

You **MUST** use the `foo.rs` plus `foo/bar.rs` layout and avoid `mod.rs` files, in `tests/` as well as `src/` (enforced in [Deterministic guardrails](../guardrails.md)). Keeping one consistent layout prevents editor tabs and file pickers from filling with identical `mod.rs` names.

## File cohesion

You **SHOULD** organize each file around one cohesive domain concept and name the file after that concept.

A concept often includes a main type plus its tightly related helper types and error enum. Keep them together until the file becomes hard to navigate (around 400 to 600 lines is a good signal to split).

```rust
// src/orders.rs
pub struct Order {
    pub id: OrderId,
    pub lines: Vec<OrderLine>,
}

pub struct OrderId(pub u64);

pub struct OrderLine {
    pub sku: String,
    pub quantity: u32,
}

pub enum OrderError {
    NotFound(OrderId),
    EmptyOrder,
}
```

Avoid splitting tiny helper types into 15-line sibling files like `order_id.rs` and `order_error.rs`. Over-splitting forces readers to open five files to understand one feature and widens field visibility across module boundaries.

Role-named files (`dispatch.rs`, `config.rs`, `metrics.rs`) are fine when a module groups functions or glue around a clear responsibility with no single dominant type.

Grab-bag and ticket-numbered file and directory names are rejected automatically, in test trees too (enforced in [Deterministic guardrails](../guardrails.md)).

## Parent module files

You **MUST** keep `lib.rs` and non-leaf parent modules (`billing.rs`) free of business logic (enforced in [Deterministic guardrails](../guardrails.md)). Limit them to `mod name;` declarations, imports, re-exports, and attributes (`#![...]`, `#[cfg(...)]`). A parent cannot contain an inline module, so its unit tests go in their own file behind `#[cfg(test)] mod tests;`.

Binary roots such as `main.rs`, `proc-macro = true` crate roots, and crates whose production targets compile a single file are exempt. A file whose only child modules are test-only is not a parent.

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
- `pub(crate)` for internal types shared across modules in the same crate, and for shared helpers inside `#[cfg(test)]` modules or `tests/integration/support.rs` (enforced via `unreachable_pub` in [Deterministic guardrails](../guardrails.md)).
- `pub` for items intentionally exposed outside the crate.

In application crates, expose cohesive feature modules (`pub mod billing;` or `pub(crate) mod billing;`). Dumping dozens of types into one flat re-export block at `lib.rs` creates merge conflicts and hides which domain owns a type. For shared or published libraries, see the `library` profile in [Domain profiles](../profiles.md).

## Generated code

You **MUST** place generated code (protobuf stubs, parser tables, build-script output) in its own clearly named module (for example `src/proto.rs`) or dedicated crate. Keep hand-written logic in sibling modules so regenerating files does not overwrite manual edits. Register checked-in generated files through `generated-paths` metadata (see [Deterministic guardrails](../guardrails.md#6-generated-code-exemptions)).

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
