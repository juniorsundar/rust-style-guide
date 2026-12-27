//! Suppression extraction, crate-root suppression checks, and `#[ignore]` checks.

use proc_macro2::{TokenStream, TokenTree};
use syn::spanned::Spanned;
use syn::{Attribute, File, Lit, Meta};

use crate::check::ast::cfg::{
    CfgPredicate, TestGating, ident_is, path_is_ident, path_to_string,
    predicates_allow_conditional_ignore, visit_cfg_attr_items,
    visit_cfg_attr_items_with_predicates,
};
use crate::check::source::{SourceFileEntry, TargetRootKind};
use crate::check::types::{Diagnostic, Severity, SuppressionKind};

/// Lint groups forbidden in `#[allow(...)]` and `#[expect(...)]` attributes.
pub(super) const BANNED_LINT_GROUPS: &[&str] = &[
    "warnings",
    "clippy::all",
    "clippy::pedantic",
    "clippy::restriction",
];

pub(super) struct ParsedSuppression {
    pub(super) kind: SuppressionKind,
    pub(super) lints: Vec<String>,
    pub(super) reason: Option<String>,
    pub(super) line: usize,
    pub(super) cfg_test_gated: bool,
}

pub(super) fn check_crate_root_suppressions(
    entry: &SourceFileEntry,
    syntax: &File,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if !entry.target_root.is_crate_root() {
        return;
    }

    for attr in &syntax.attrs {
        let mut parsed = Vec::new();
        extract_suppressions(attr, TestGating::Production, &mut parsed);
        for sup in parsed {
            if is_allowed_test_root_suppression(entry, &sup) {
                continue;
            }
            let kind = match sup.kind {
                SuppressionKind::Expect => "expect",
                SuppressionKind::Allow => "allow",
            };
            diagnostics.push(Diagnostic {
                rule: "ast.crate-root-suppression".to_owned(),
                severity: Severity::Error,
                path: Some(entry.rel_path.clone()),
                line: Some(sup.line),
                crate_name: Some(entry.crate_name.clone()),
                message: format!(
                    "crate-root `#![{kind}({})]` suppression is forbidden",
                    sup.lints.join(", ")
                ),
                help: Some(
                    "Scope `#[expect(..., reason = \"...\")]` to the narrowest item or statement instead of the crate root."
                        .to_owned(),
                ),
            });
        }
    }
}

fn is_allowed_test_root_suppression(entry: &SourceFileEntry, sup: &ParsedSuppression) -> bool {
    entry.is_test_tree
        && matches!(
            entry.target_root,
            TargetRootKind::Test | TargetRootKind::BenchExample
        )
        && sup.kind == SuppressionKind::Expect
        && sup.lints.len() == 1
        && sup.lints[0] == "clippy::disallowed_methods"
        && sup
            .reason
            .as_deref()
            .is_some_and(|reason| !reason.trim().is_empty())
}

pub(super) fn extract_suppressions(
    attr: &Attribute,
    gating: TestGating,
    out: &mut Vec<ParsedSuppression>,
) {
    let line = attr.span().start().line;
    if path_is_ident(attr.path(), "allow") {
        if let Some(sup) = parse_suppression_meta(attr, SuppressionKind::Allow, line, gating) {
            out.push(sup);
        }
    } else if path_is_ident(attr.path(), "expect") {
        if let Some(sup) = parse_suppression_meta(attr, SuppressionKind::Expect, line, gating) {
            out.push(sup);
        }
    } else if path_is_ident(attr.path(), "cfg_attr") {
        parse_cfg_attr_suppressions(attr, line, gating, out);
    }
}

fn parse_suppression_meta(
    attr: &Attribute,
    kind: SuppressionKind,
    line: usize,
    gating: TestGating,
) -> Option<ParsedSuppression> {
    let Meta::List(list) = &attr.meta else {
        return None;
    };
    parse_suppression_tokens(list.tokens.clone(), kind, line, gating)
}

fn parse_suppression_tokens(
    tokens: TokenStream,
    kind: SuppressionKind,
    line: usize,
    gating: TestGating,
) -> Option<ParsedSuppression> {
    let mut lints = Vec::new();
    let mut reason = None;

    let parser = syn::meta::parser(|meta| {
        if path_is_ident(&meta.path, "reason") {
            if let Ok(value) = meta.value()
                && let Ok(Lit::Str(lit_str)) = value.parse::<Lit>()
            {
                reason = Some(lit_str.value());
            }
        } else {
            lints.push(path_to_string(&meta.path));
        }
        Ok(())
    });

    if syn::parse::Parser::parse2(parser, tokens).is_err() && lints.is_empty() {
        return None;
    }

    if lints.is_empty() {
        return None;
    }

    Some(ParsedSuppression {
        kind,
        lints,
        reason,
        line,
        cfg_test_gated: gating.is_test_only(),
    })
}

fn parse_cfg_attr_suppressions(
    attr: &Attribute,
    line: usize,
    gating: TestGating,
    out: &mut Vec<ParsedSuppression>,
) {
    let Meta::List(list) = &attr.meta else {
        return;
    };
    parse_cfg_attr_tokens(&list.tokens, line, gating, out);
}

fn parse_cfg_attr_tokens(
    tokens: &TokenStream,
    line: usize,
    gating: TestGating,
    out: &mut Vec<ParsedSuppression>,
) {
    visit_cfg_attr_items(tokens, gating, &mut |attr_tokens, test_gating| {
        let mut iter = attr_tokens.into_iter();
        let (Some(TokenTree::Ident(name)), Some(TokenTree::Group(args)), None) =
            (iter.next(), iter.next(), iter.next())
        else {
            return;
        };

        if ident_is(&name, "allow") {
            if let Some(sup) =
                parse_suppression_tokens(args.stream(), SuppressionKind::Allow, line, test_gating)
            {
                out.push(sup);
            }
        } else if ident_is(&name, "expect")
            && let Some(sup) =
                parse_suppression_tokens(args.stream(), SuppressionKind::Expect, line, test_gating)
        {
            out.push(sup);
        }
    });
}

pub(super) fn find_unapproved_ignore_line(attrs: &[Attribute]) -> Option<usize> {
    let mut first_conditional_line = None;
    let mut conditional_clauses = Vec::new();

    for attr in attrs {
        if path_is_ident(attr.path(), "ignore") {
            return Some(attr.span().start().line);
        }
        if !path_is_ident(attr.path(), "cfg_attr") {
            continue;
        }
        let Meta::List(list) = &attr.meta else {
            continue;
        };
        let attr_line = attr.span().start().line;
        let mut found_unapproved = false;
        visit_cfg_attr_items_with_predicates(
            &list.tokens,
            TestGating::Production,
            &mut |attr_tokens, _, enclosing_predicates| {
                if found_unapproved || !attr_tokens_is_ignore(&attr_tokens) {
                    return;
                }
                if predicates_allow_conditional_ignore(enclosing_predicates) {
                    first_conditional_line.get_or_insert(attr_line);
                    conditional_clauses.push(CfgPredicate::All(enclosing_predicates.to_vec()));
                } else {
                    found_unapproved = true;
                }
            },
        );
        if found_unapproved {
            return Some(attr_line);
        }
    }

    if conditional_clauses.len() > 1 {
        let combined = CfgPredicate::Any(conditional_clauses);
        if !predicates_allow_conditional_ignore(&[combined]) {
            return first_conditional_line;
        }
    }

    None
}

fn attr_tokens_is_ignore(tokens: &TokenStream) -> bool {
    syn::parse2::<Meta>(tokens.clone()).is_ok_and(|meta| path_is_ident(meta.path(), "ignore"))
}
