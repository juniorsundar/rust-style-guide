//! `ast.no-test-branch`: production code must not behave differently under test.

use std::collections::HashSet;

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use syn::ext::IdentExt as _;
use syn::parse::Parser as _;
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
    pattern: PatternNames,
    finding: Diagnostic,
}

/// Which variant names a pattern spells, and how they combine.
enum PatternNames {
    Name(String),
    /// A tuple, struct, or slice: a value matches only if every part does.
    Every(Vec<Self>),
    /// An `a | b` pattern: a value matches if either side does.
    Either(Vec<Self>),
}

impl PatternNames {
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
            pattern: pattern_names(&arm.pat),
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
        predicate.mentions_test() && !predicate.swaps_out_of_tests()
    })
}

/// The variant names a pattern spells, keeping how they are combined.
fn pattern_names(pattern: &Pat) -> PatternNames {
    struct Parts(Vec<PatternNames>);
    impl<'ast> Visit<'ast> for Parts {
        fn visit_pat(&mut self, part: &'ast Pat) {
            self.0.push(pattern_names(part));
        }
        fn visit_path(&mut self, path: &'ast Path) {
            if let Some(segment) = path.segments.last() {
                self.0
                    .push(PatternNames::Name(segment.ident.unraw().to_string()));
            }
        }
    }
    // This walks the pattern's own path and parts; `visit_pat` above recurses into each part.
    let mut parts = Parts(Vec::new());
    visit::visit_pat(&mut parts, pattern);
    if let Pat::Ident(binding) = pattern {
        parts
            .0
            .push(PatternNames::Name(binding.ident.unraw().to_string()));
    }
    if matches!(pattern, Pat::Or(_)) {
        PatternNames::Either(parts.0)
    } else {
        PatternNames::Every(parts.0)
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

/// Check `cfg!(...)`, and the `cfg` gates among the tokens a macro call can run.
pub(super) fn check_macro(
    entry: &SourceFileEntry,
    node: &Macro,
    executed: TokenStream,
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
    // `macro_rules!` may generate test modules, so only code swapped out of test builds is a
    // certain branch there. Every arm of `cfg_if!` is a branch.
    let gates = if name.is_some_and(|name| ident_is(name, "cfg_if")) {
        Site::Code
    } else {
        Site::Item
    };
    search_tokens(entry, executed, gates, diagnostics);
}

/// Macro arguments are unparsed tokens, so look for `cfg!(...)` and `#[...]` among them.
fn search_tokens(
    entry: &SourceFileEntry,
    tokens: TokenStream,
    gates: Site,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut pending = vec![tokens];
    while let Some(stream) = pending.pop() {
        let tokens: Vec<TokenTree> = stream.into_iter().collect();
        for (index, token) in tokens.iter().enumerate() {
            match token {
                TokenTree::Group(group) => pending.push(group.stream()),
                TokenTree::Ident(name) if ident_is(name, "cfg") => {
                    if let (Some(TokenTree::Punct(bang)), Some(TokenTree::Group(args))) =
                        (tokens.get(index + 1), tokens.get(index + 2))
                        && bang.as_char() == '!'
                        && args.delimiter() != Delimiter::None
                    {
                        let line = name.span().start().line;
                        check_cfg_macro(entry, &args.stream(), line, diagnostics);
                    }
                }
                TokenTree::Punct(hash) if hash.as_char() == '#' => {
                    // `#![...]` is read like `#[...]`: both gate something.
                    let inner = matches!(
                        tokens.get(index + 1),
                        Some(TokenTree::Punct(bang)) if bang.as_char() == '!'
                    );
                    let body = tokens.get(index + 1 + usize::from(inner));
                    let attribute = std::iter::once(token).chain(body).cloned().collect();
                    for attr in Attribute::parse_outer.parse2(attribute).unwrap_or_default() {
                        check_attribute(entry, &attr, gates, diagnostics);
                    }
                }
                TokenTree::Ident(_) | TokenTree::Punct(_) | TokenTree::Literal(_) => {}
            }
        }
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
        Site::Item | Site::Arm if predicate.swaps_out_of_tests() => "is left out of test builds",
        Site::BlockItem if predicate.swaps_out_of_tests() || predicate.requires_test() => {
            "declares something for test builds inside a block"
        }
        Site::Code if predicate.mentions_test() && !predicate.always_holds() => {
            "compiles differently under test"
        }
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
