//! Pure-Rust `syn` AST guardrails and deterministic suppression audit for `cargo rsg check`.

mod cfg;
mod structure;
mod suppressions;
mod visitor;

pub(crate) use cfg::{attrs_have_cfg_test, path_is_ident, visit_cfg_attr_items};
pub(crate) use visitor::{audit_exempt_suppressions, check_ast_and_audit};
