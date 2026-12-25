//! Pure-Rust `syn` AST guardrails and deterministic suppression audit for `cargo rsg check`.

mod aliases;
mod cfg;
mod comments;
mod discards;
mod driver;
mod dyn_trait;
mod macro_discards;
mod signatures;
mod structure;
mod suppressions;
mod test_branch;
mod visitor;

pub(crate) use cfg::{TestGating, attrs_have_cfg_test, path_is_ident, visit_cfg_attr_items};
pub(crate) use driver::{audit_exempt_suppressions, check_ast_and_audit};
