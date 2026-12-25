//! `ast.no-test-branch`: production code must not behave differently under test.

use std::collections::HashSet;

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use syn::ext::IdentExt as _;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{Arm, Attribute, Macro, Meta, Pat, Path, Variant};

use crate::check::ast::cfg::{
    CfgPredicate, TestGating, ident_is, parse_predicate, path_is_ident,
    visit_cfg_attr_items_with_predicates,
};
use crate::check::source::SourceFileEntry;
use crate::check::types::{Diagnostic, Severity};

/// What an attribute is written on, which decides how far `test` may gate it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Site {
    /// An item, method, or enum variant: test builds may add it, but not replace production code.
    Item,
    /// An item declared inside a block, where a test-only one can shadow an outer name.
    BlockItem,
    /// A `match` arm.
    Arm,
    /// A statement, expression, field, or parameter, which may not mention `test` at all.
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
    pattern: Needs,
    finding: Diagnostic,
}

/// Which variant names a pattern spells, and how they combine.
enum Needs {
    Name(String),
    /// A tuple, struct, or slice: a value matches only if every part does.
    Every(Vec<Self>),
    /// An `a | b` pattern: a value matches if either side does.
    Either(Vec<Self>),
}

impl Needs {
    /// True when only a value built from a test-only variant can match.
    fn test_only(&self, is_test_only: &impl Fn(&str) -> bool) -> bool {
        match self {
            Self::Name(name) => is_test_only(name),
            Self::Every(parts) => parts.iter().any(|part| part.test_only(is_test_only)),
            Self::Either(cases) => cases.iter().all(|case| case.test_only(is_test_only)),
        }
    }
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
            pattern: needs(&arm.pat),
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
            let is_test_only = |name: &str| {
                arm.crates
                    .iter()
                    .any(|crate_name| variants.contains(&(crate_name.clone(), name.to_owned())))
            };
            if !arm.pattern.test_only(&is_test_only) {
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
        if !path_is_ident(attr.path(), "cfg") {
            return false;
        }
        let predicate = parse_predicate(&list.tokens);
        predicate.mentions_test() && !predicate.negates_test()
    })
}

/// The variant names a pattern spells, keeping how they are combined.
fn needs(pattern: &Pat) -> Needs {
    struct Parts(Vec<Needs>);
    impl<'ast> Visit<'ast> for Parts {
        fn visit_pat(&mut self, part: &'ast Pat) {
            self.0.push(needs(part));
        }
        fn visit_path(&mut self, path: &'ast Path) {
            if let Some(segment) = path.segments.last() {
                self.0.push(Needs::Name(segment.ident.unraw().to_string()));
            }
        }
    }
    // This walks the pattern's own path and parts; `visit_pat` above recurses into each part.
    let mut parts = Parts(Vec::new());
    visit::visit_pat(&mut parts, pattern);
    if let Pat::Ident(binding) = pattern {
        parts.0.push(Needs::Name(binding.ident.unraw().to_string()));
    }
    if matches!(pattern, Pat::Or(_)) {
        Needs::Either(parts.0)
    } else {
        Needs::Every(parts.0)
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
                let condition = CfgPredicate::All(enclosing.to_vec());
                match &meta {
                    // `cfg_attr(a, cfg(b))` compiles the code when `not(a)` or `b` holds.
                    Meta::List(inner) if path_is_ident(&inner.path, "cfg") => {
                        let effective = CfgPredicate::Any(vec![
                            CfgPredicate::Not(Box::new(condition)),
                            parse_predicate(&inner.tokens),
                        ]);
                        check_predicate(entry, &effective, site, line, diagnostics);
                    }
                    // A module path chosen by `test` swaps the whole module.
                    Meta::NameValue(inner)
                        if path_is_ident(&inner.path, "path")
                            && condition.mentions_test()
                            && !condition.negates_test() =>
                    {
                        report(
                            entry,
                            line,
                            "loads a different module file under test",
                            diagnostics,
                        );
                    }
                    Meta::Path(_) | Meta::List(_) | Meta::NameValue(_) => {}
                }
            },
        );
    }
}

/// Which `#[cfg(...)]` attributes written inside a macro are reported.
#[derive(Clone, Copy)]
enum MacroGates {
    /// `macro_rules!` may generate test modules, so only `not(test)` is a certain branch.
    NotTest,
    /// Every arm of `cfg_if!` is a branch.
    AnyTest,
}

/// Check `cfg!(...)`, and the `cfg` gates written inside a macro's tokens.
pub(super) fn check_macro(
    entry: &SourceFileEntry,
    node: &Macro,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let name = node.path.segments.last().map(|segment| &segment.ident);
    if name.is_some_and(|name| ident_is(name, "cfg")) {
        check_cfg_macro(
            entry,
            &node.tokens,
            node.path.span().start().line,
            diagnostics,
        );
        return;
    }
    let gates = if name.is_some_and(|name| ident_is(name, "cfg_if")) {
        MacroGates::AnyTest
    } else {
        MacroGates::NotTest
    };
    search_tokens(entry, node.tokens.clone(), gates, diagnostics);
}

/// Macro arguments are unparsed tokens, so look for `cfg!(...)` and `#[cfg(...)]` among them.
fn search_tokens(
    entry: &SourceFileEntry,
    tokens: TokenStream,
    gates: MacroGates,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    for (index, token) in tokens.iter().enumerate() {
        match token {
            TokenTree::Group(group) => search_tokens(entry, group.stream(), gates, diagnostics),
            TokenTree::Ident(name) if ident_is(name, "cfg") => {
                if let (Some(TokenTree::Punct(bang)), Some(TokenTree::Group(args))) =
                    (tokens.get(index + 1), tokens.get(index + 2))
                    && bang.as_char() == '!'
                    && args.delimiter() != Delimiter::None
                {
                    check_cfg_macro(entry, &args.stream(), name.span().start().line, diagnostics);
                }
            }
            TokenTree::Punct(hash) if hash.as_char() == '#' => {
                if let Some(TokenTree::Group(attribute)) = tokens.get(index + 1) {
                    check_macro_gate(entry, &attribute.stream(), gates, diagnostics);
                }
            }
            TokenTree::Ident(_) | TokenTree::Punct(_) | TokenTree::Literal(_) => {}
        }
    }
}

/// Check the `cfg(...)` of a `#[...]` found among macro tokens.
fn check_macro_gate(
    entry: &SourceFileEntry,
    attribute: &TokenStream,
    gates: MacroGates,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut parts = attribute.clone().into_iter();
    let (Some(TokenTree::Ident(name)), Some(TokenTree::Group(arguments))) =
        (parts.next(), parts.next())
    else {
        return;
    };
    if !ident_is(&name, "cfg") {
        return;
    }
    let predicate = parse_predicate(&arguments.stream());
    let offends = match gates {
        MacroGates::NotTest => predicate.negates_test(),
        MacroGates::AnyTest => predicate.mentions_test(),
    };
    if offends {
        let line = name.span().start().line;
        report(entry, line, "compiles differently under test", diagnostics);
    }
}

fn check_cfg_macro(
    entry: &SourceFileEntry,
    tokens: &TokenStream,
    line: usize,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if parse_predicate(tokens).mentions_test() {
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
        Site::Item | Site::Arm if predicate.negates_test() => "is left out of test builds",
        Site::BlockItem if predicate.negates_test() || predicate.requires_test() => {
            "declares something for test builds inside a block"
        }
        Site::Code if predicate.mentions_test() => "compiles differently under test",
        Site::Item | Site::BlockItem | Site::Arm | Site::Code => return,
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
