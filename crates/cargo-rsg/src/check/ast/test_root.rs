//! Check that an integration test root is marked as test code.

use syn::{Attribute, File, Ident, Meta};

use crate::check::ast::cfg::{ident_is, path_is_ident};
use crate::check::source::{SourceFileEntry, TargetRootKind};
use crate::check::types::{Diagnostic, Severity};

pub(super) fn check_test_root(
    entry: &SourceFileEntry,
    syntax: &File,
    diagnostics: &mut Vec<Diagnostic>,
) {
    // A root that production code loads too would lose its code there.
    if entry.target_root != TargetRootKind::Test
        || !entry.is_test_tree
        || syntax.attrs.iter().any(is_plain_cfg_test)
    {
        return;
    }
    diagnostics.push(Diagnostic {
        rule: "ast.ungated-test-root".to_owned(),
        severity: Severity::Error,
        path: Some(entry.rel_path.clone()),
        line: None,
        crate_name: Some(entry.crate_name.clone()),
        message: "integration test root does not start with `#![cfg(test)]`".to_owned(),
        help: Some(
            "Add `#![cfg(test)]` at the top. Without it Clippy can reject `.unwrap()` and `.expect()` in test helpers. Put any other condition in a `#![cfg(...)]` of its own."
                .to_owned(),
        ),
    });
}

/// Clippy takes only this spelling for test code, not a predicate that contains `test`.
fn is_plain_cfg_test(attr: &Attribute) -> bool {
    path_is_ident(attr.path(), "cfg")
        && matches!(
            &attr.meta,
            Meta::List(list) if list.parse_args::<Ident>().is_ok_and(|name| ident_is(&name, "test"))
        )
}
