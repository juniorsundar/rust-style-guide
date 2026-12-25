//! `ast.no-test-branch`: production code must not behave differently under test.

use std::collections::HashSet;

use syn::ext::IdentExt as _;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Arm, Attribute, Macro, Meta, Pat, PatOr, Path, Variant};

use crate::check::ast::cfg::{
    CfgPredicate, TestGating, ident_is, parse_predicate, path_is_ident,
    visit_cfg_attr_items_with_predicates,
};
use crate::check::source::SourceFileEntry;
use crate::check::types::{Diagnostic, Severity};

/// What an attribute is written on, which decides how far `test` may gate it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Site {
    /// An item, method, enum variant, or `match` arm: test builds may add it, but not replace
    /// production code.
    Item,
    /// A statement, expression, field, parameter, or item inside a block, which may not
    /// mention `test` at all.
    Code,
}

/// Test-gated `match` arms wait here until every test-only variant is known, because an
/// enum may be declared in another file.
#[derive(Default)]
pub(super) struct TestArms {
    /// `(crate, variant)` for variants whose `cfg` names `test`.
    variants: HashSet<(String, String)>,
    pending: Vec<PendingArm>,
}

struct PendingArm {
    crates: Vec<String>,
    names: Vec<String>,
    finding: Diagnostic,
}

impl TestArms {
    pub(super) fn record_variant(&mut self, entry: &SourceFileEntry, variant: &Variant) {
        if gate_mentions_test(&variant.attrs) {
            let name = variant.ident.unraw().to_string();
            for crate_name in &entry.prod_crates {
                self.variants.insert((crate_name.clone(), name.clone()));
            }
        }
    }

    pub(super) fn record_arm(&mut self, entry: &SourceFileEntry, arm: &Arm) {
        if !gate_mentions_test(&arm.attrs) {
            return;
        }
        self.pending.push(PendingArm {
            crates: entry.prod_crates.clone(),
            names: named_paths(&arm.pat),
            finding: finding(
                entry,
                attrs_line(&arm.attrs),
                "takes a different `match` arm under test",
            ),
        });
    }

    /// Report the arms that do not belong to a test-only variant.
    pub(super) fn report(self, diagnostics: &mut Vec<Diagnostic>) {
        let Self { variants, pending } = self;
        for arm in pending {
            let test_only = arm.names.iter().any(|name| {
                arm.crates
                    .iter()
                    .any(|crate_name| variants.contains(&(crate_name.clone(), name.clone())))
            });
            if !test_only {
                diagnostics.push(arm.finding);
            }
        }
    }
}

fn attrs_line(attrs: &[Attribute]) -> usize {
    attrs.first().map_or(1, |attr| attr.span().start().line)
}

/// True for a `cfg` that names `test` and can only add code to test builds.
fn gate_mentions_test(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        let Meta::List(list) = &attr.meta else {
            return false;
        };
        let predicate = parse_predicate(&list.tokens);
        path_is_ident(attr.path(), "cfg") && predicate.mentions_test() && !predicate.negates_test()
    })
}

/// The names of the paths in a pattern, or none if it has alternatives, since `Live | Fake`
/// also matches a production variant.
fn named_paths(pattern: &Pat) -> Vec<String> {
    #[derive(Default)]
    struct Names {
        found: Vec<String>,
        has_alternatives: bool,
    }
    impl<'ast> Visit<'ast> for Names {
        fn visit_path(&mut self, path: &'ast Path) {
            let last = path.segments.last();
            self.found
                .extend(last.map(|name| name.ident.unraw().to_string()));
        }
        fn visit_pat_or(&mut self, _: &'ast PatOr) {
            self.has_alternatives = true;
        }
    }
    let mut names = Names::default();
    names.visit_pat(pattern);
    if names.has_alternatives {
        Vec::new()
    } else {
        names.found
    }
}

/// Check one `cfg` or `cfg_attr` attribute.
pub(super) fn check_attribute(
    entry: &SourceFileEntry,
    attr: &Attribute,
    site: Site,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let Meta::List(list) = &attr.meta else {
        return;
    };
    let line = attr.span().start().line;
    if path_is_ident(attr.path(), "cfg") {
        check_predicate(
            entry,
            &parse_predicate(&list.tokens),
            site,
            line,
            diagnostics,
        );
    } else if path_is_ident(attr.path(), "cfg_attr") {
        visit_cfg_attr_items_with_predicates(
            &list.tokens,
            TestGating::Production,
            &mut |attr_tokens, _, enclosing| {
                let Ok(meta) = syn::parse2::<Meta>(attr_tokens) else {
                    return;
                };
                let gates = path_is_ident(meta.path(), "cfg");
                if !gates && !path_is_ident(meta.path(), "path") {
                    return;
                }
                if enclosing.iter().any(CfgPredicate::mentions_test) {
                    report(entry, line, "compiles differently under test", diagnostics);
                } else if let (true, Meta::List(inner)) = (gates, &meta) {
                    let predicate = parse_predicate(&inner.tokens);
                    check_predicate(entry, &predicate, site, line, diagnostics);
                }
            },
        );
    }
}

/// Check `cfg!(...)`.
pub(super) fn check_macro(
    entry: &SourceFileEntry,
    node: &Macro,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let is_cfg = node
        .path
        .segments
        .last()
        .is_some_and(|name| ident_is(&name.ident, "cfg"));
    if is_cfg && parse_predicate(&node.tokens).mentions_test() {
        let line = node.path.span().start().line;
        report(
            entry,
            line,
            "asks `cfg!` whether this is a test build",
            diagnostics,
        );
    }
}

fn check_predicate(
    entry: &SourceFileEntry,
    predicate: &CfgPredicate,
    site: Site,
    line: usize,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let offence = match site {
        Site::Item if predicate.negates_test() => "is left out of test builds",
        Site::Code if predicate.mentions_test() => "compiles differently under test",
        Site::Item | Site::Code => return,
    };
    report(entry, line, offence, diagnostics);
}

fn report(entry: &SourceFileEntry, line: usize, offence: &str, diagnostics: &mut Vec<Diagnostic>) {
    diagnostics.push(finding(entry, line, offence));
}

fn finding(entry: &SourceFileEntry, line: usize, offence: &str) -> Diagnostic {
    Diagnostic {
        rule: "ast.no-test-branch".to_owned(),
        severity: Severity::Error,
        path: Some(entry.rel_path.clone()),
        line: Some(line),
        crate_name: Some(entry.crate_name.clone()),
        message: format!("production code {offence}"),
        help: Some(
            "Run the same code in every build. To fake an I/O boundary, add a `#[cfg(test)]` variant to a closed dispatch enum."
                .to_owned(),
        ),
    }
}
