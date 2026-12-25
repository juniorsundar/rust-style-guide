//! Pure-Rust `syn` AST guardrails and deterministic suppression audit for `cargo rsg check`.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::PathBuf;

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use syn::ext::IdentExt as _;
use syn::meta::ParseNestedMeta;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{
    Attribute, ExprAsync, File, Ident, ImplItem, ImplItemFn, Item, ItemFn, ItemMacro, ItemMod, Lit,
    Meta, Path, TraitItem, TraitItemFn,
};

use crate::baselines::Profile;
use crate::check::source::{SourceFileEntry, TargetRootKind};
use crate::check::types::{
    CheckError, Diagnostic, LargeFileHint, Severity, SuppressionAudit, SuppressionEntry,
    SuppressionKind,
};
use crate::workspace::WorkspaceInfo;

/// Line-count threshold above which a non-blocking large-file hint is emitted.
const LARGE_FILE_LINE_THRESHOLD: usize = 500;

/// Maximum nesting depth for `cfg` / `cfg_attr` recursion on untrusted source files.
const MAX_CFG_DEPTH: usize = 64;

/// Maximum backtracking states explored when checking whether a feature-only `cfg` predicate can be falsified.
const MAX_CFG_SOLVER_STEPS: usize = 65_536;

/// Lint groups forbidden in `#[allow(...)]` and `#[expect(...)]` attributes.
const BANNED_LINT_GROUPS: &[&str] = &[
    "warnings",
    "clippy::all",
    "clippy::pedantic",
    "clippy::restriction",
];

/// Run AST guardrails, collect the suppression audit, and record large-file hints.
pub(crate) fn check_ast_and_audit(
    ws: &WorkspaceInfo,
    files: &[SourceFileEntry],
    test_support_crates: &HashSet<String>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(SuppressionAudit, Vec<LargeFileHint>), CheckError> {
    let allow_ignored: HashSet<&str> = ws
        .metadata
        .allow_ignored_tests
        .iter()
        .map(String::as_str)
        .collect();
    let mut audit = SuppressionAudit::default();
    let mut large_files = Vec::new();
    let mut first_async_sites: BTreeMap<String, (PathBuf, usize)> = BTreeMap::new();

    for entry in files {
        let content = fs::read_to_string(&entry.abs_path).map_err(|source| CheckError::Io {
            path: entry.abs_path.clone(),
            source,
        })?;

        let syntax = match syn::parse_file(&content) {
            Ok(file) => file,
            Err(err) => {
                diagnostics.push(Diagnostic {
                    rule: "ast.parse-error".to_owned(),
                    severity: Severity::Error,
                    path: Some(entry.rel_path.clone()),
                    line: Some(err.span().start().line),
                    crate_name: Some(entry.crate_name.clone()),
                    message: format!("failed to parse Rust syntax: {err}"),
                    help: None,
                });
                continue;
            }
        };

        if is_out_dir_include_file(&syntax) {
            continue;
        }

        if entry.async_only {
            let mut visitor = AstVisitor {
                entry,
                allow_ignored: &allow_ignored,
                in_test_scope: false,
                in_feature_gate: false,
                mod_path: Vec::new(),
                diagnostics,
                audit: &mut audit,
                first_async_sites: &mut first_async_sites,
            };
            visitor.visit_file(&syntax);
            continue;
        }

        if !entry.is_test_tree {
            let line_count = count_production_lines(&content, &syntax);
            if line_count > LARGE_FILE_LINE_THRESHOLD {
                large_files.push(LargeFileHint {
                    path: entry.rel_path.clone(),
                    crate_name: entry.crate_name.clone(),
                    lines: line_count,
                });
            }
        }

        check_logic_free_parent(entry, &syntax, diagnostics);
        check_crate_root_suppressions(entry, &syntax, diagnostics);

        let mut visitor = AstVisitor {
            entry,
            allow_ignored: &allow_ignored,
            in_test_scope: entry.is_test_tree,
            in_feature_gate: false,
            mod_path: Vec::new(),
            diagnostics,
            audit: &mut audit,
            first_async_sites: &mut first_async_sites,
        };
        visitor.visit_file(&syntax);
    }

    emit_async_profile_diagnostics(ws, test_support_crates, first_async_sites, diagnostics);

    audit.production.sort();
    audit.test.sort();
    large_files.sort();
    Ok((audit, large_files))
}

fn emit_async_profile_diagnostics(
    ws: &WorkspaceInfo,
    test_support_crates: &HashSet<String>,
    first_async_sites: BTreeMap<String, (PathBuf, usize)>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let crates_requiring_async_profile: HashSet<&str> = ws
        .members
        .iter()
        .filter(|member| {
            !member.is_exempt
                && !member.profiles.contains(&Profile::Async)
                && !test_support_crates.contains(&member.name)
        })
        .map(|member| member.name.as_str())
        .collect();

    for (crate_name, (path, line)) in first_async_sites {
        if crates_requiring_async_profile.contains(crate_name.as_str()) {
            diagnostics.push(Diagnostic {
                rule: "profile.async-required".to_owned(),
                severity: Severity::Error,
                path: Some(path),
                line: Some(line),
                crate_name: Some(crate_name.clone()),
                message: format!(
                    "crate `{crate_name}` uses `async fn` or `async` blocks in production source without declaring the `async` Domain Profile"
                ),
                help: Some(
                    "Add `\"async\"` to `[package.metadata.rust-style-guide].profiles` and run `cargo rsg sync`, or keep the crate synchronous."
                        .to_owned(),
                ),
            });
        }
    }
}

fn check_logic_free_parent(
    entry: &SourceFileEntry,
    syntax: &File,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if entry.is_test_tree || entry.target_root == TargetRootKind::ProcMacro {
        return;
    }

    let is_multi_file_lib_root =
        entry.target_root == TargetRootKind::Lib && !entry.is_single_file_crate;
    let is_parent_module =
        entry.target_root != TargetRootKind::Bin && has_external_child_mod(syntax);
    if !is_multi_file_lib_root && !is_parent_module {
        return;
    }

    for item in &syntax.items {
        let allowed = match item {
            Item::Mod(item_mod) => item_mod.content.is_none(),
            Item::Use(_) | Item::ExternCrate(_) => true,
            Item::Macro(item_macro) => is_out_dir_include_macro(item_macro),
            _ => false,
        };
        if !allowed {
            diagnostics.push(Diagnostic {
                rule: "ast.logic-free-parent".to_owned(),
                severity: Severity::Error,
                path: Some(entry.rel_path.clone()),
                line: Some(item.span().start().line),
                crate_name: Some(entry.crate_name.clone()),
                message: "parent module or library root contains executable logic or definitions"
                    .to_owned(),
                help: Some(
                    "Keep parent modules limited to attributes, `mod`, `use`/`pub use`, `extern crate`, and doc comments."
                        .to_owned(),
                ),
            });
        }
    }
}

fn has_external_child_mod(syntax: &File) -> bool {
    items_have_non_test_external_child_mod(&syntax.items)
}

fn items_have_non_test_external_child_mod(items: &[Item]) -> bool {
    items.iter().any(|item| {
        let Item::Mod(item_mod) = item else {
            return false;
        };
        if attrs_have_cfg_test(&item_mod.attrs) {
            return false;
        }
        match &item_mod.content {
            None => true,
            Some((_, inner_items)) => items_have_non_test_external_child_mod(inner_items),
        }
    })
}

fn check_crate_root_suppressions(
    entry: &SourceFileEntry,
    syntax: &File,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if !entry.target_root.is_crate_root() {
        return;
    }

    for attr in &syntax.attrs {
        let mut parsed = Vec::new();
        extract_suppressions(attr, false, &mut parsed);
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
        && entry.target_root == TargetRootKind::TestBenchExample
        && sup.kind == SuppressionKind::Expect
        && sup.lints.len() == 1
        && sup.lints[0] == "clippy::disallowed_methods"
        && sup
            .reason
            .as_deref()
            .is_some_and(|reason| !reason.trim().is_empty())
}

fn count_production_lines(content: &str, syntax: &File) -> usize {
    let total_lines = content.lines().count();
    if total_lines == 0 {
        return 0;
    }

    let mut collector = CfgTestSpanCollector { spans: Vec::new() };
    collector.visit_file(syntax);

    if collector.spans.is_empty() {
        return total_lines;
    }

    let mut excluded = vec![false; total_lines];
    for (start_line, end_line) in collector.spans {
        let start = start_line.saturating_sub(1).min(total_lines);
        let end = end_line.min(total_lines);
        for slot in excluded.get_mut(start..end).into_iter().flatten() {
            *slot = true;
        }
    }

    excluded
        .into_iter()
        .filter(|is_excluded| !is_excluded)
        .count()
}

struct CfgTestSpanCollector {
    spans: Vec<(usize, usize)>,
}

impl<'ast> Visit<'ast> for CfgTestSpanCollector {
    fn visit_item(&mut self, item: &'ast Item) {
        if item_attrs(item).is_some_and(attrs_have_cfg_test) {
            let span = item.span();
            self.spans.push((span.start().line, span.end().line));
            return;
        }
        visit::visit_item(self, item);
    }

    fn visit_impl_item(&mut self, item: &'ast ImplItem) {
        let attrs = match item {
            ImplItem::Const(node) => Some(node.attrs.as_slice()),
            ImplItem::Fn(node) => Some(node.attrs.as_slice()),
            ImplItem::Type(node) => Some(node.attrs.as_slice()),
            ImplItem::Macro(node) => Some(node.attrs.as_slice()),
            _ => None,
        };
        if attrs.is_some_and(attrs_have_cfg_test) {
            let span = item.span();
            self.spans.push((span.start().line, span.end().line));
            return;
        }
        visit::visit_impl_item(self, item);
    }

    fn visit_trait_item(&mut self, item: &'ast TraitItem) {
        let attrs = match item {
            TraitItem::Const(node) => Some(node.attrs.as_slice()),
            TraitItem::Fn(node) => Some(node.attrs.as_slice()),
            TraitItem::Type(node) => Some(node.attrs.as_slice()),
            TraitItem::Macro(node) => Some(node.attrs.as_slice()),
            _ => None,
        };
        if attrs.is_some_and(attrs_have_cfg_test) {
            let span = item.span();
            self.spans.push((span.start().line, span.end().line));
            return;
        }
        visit::visit_trait_item(self, item);
    }
}

fn is_out_dir_include_file(syntax: &File) -> bool {
    !syntax.items.is_empty()
        && syntax.items.iter().all(
            |item| matches!(item, Item::Macro(item_macro) if is_out_dir_include_macro(item_macro)),
        )
}

fn is_out_dir_include_macro(item_macro: &ItemMacro) -> bool {
    if !item_macro.mac.path.is_ident("include") {
        return false;
    }
    let tokens = item_macro.mac.tokens.to_string();
    tokens.contains("OUT_DIR")
}

struct ParsedSuppression {
    kind: SuppressionKind,
    lints: Vec<String>,
    reason: Option<String>,
    line: usize,
    cfg_test_gated: bool,
}

struct AstVisitor<'a> {
    entry: &'a SourceFileEntry,
    allow_ignored: &'a HashSet<&'a str>,
    in_test_scope: bool,
    in_feature_gate: bool,
    mod_path: Vec<String>,
    diagnostics: &'a mut Vec<Diagnostic>,
    audit: &'a mut SuppressionAudit,
    first_async_sites: &'a mut BTreeMap<String, (PathBuf, usize)>,
}

impl AstVisitor<'_> {
    fn record_production_async(&mut self, line: usize) {
        if self.in_test_scope {
            return;
        }
        for crate_name in &self.entry.prod_crates {
            self.first_async_sites
                .entry(crate_name.clone())
                .or_insert_with(|| (self.entry.rel_path.clone(), line));
        }
    }

    fn record_attribute(&mut self, attr: &Attribute) {
        if self.entry.async_only {
            return;
        }
        let mut parsed = Vec::new();
        extract_suppressions(attr, false, &mut parsed);
        for sup in parsed {
            for lint in &sup.lints {
                if BANNED_LINT_GROUPS.contains(&lint.as_str()) {
                    self.diagnostics.push(Diagnostic {
                        rule: "ast.lint-group-suppression".to_owned(),
                        severity: Severity::Error,
                        path: Some(self.entry.rel_path.clone()),
                        line: Some(sup.line),
                        crate_name: Some(self.entry.crate_name.clone()),
                        message: format!("lint-group suppression `{lint}` is forbidden"),
                        help: Some(
                            "Suppress only the specific lint with `#[expect(lint_name, reason = \"...\")]`."
                                .to_owned(),
                        ),
                    });
                }
            }

            let target_bucket = if self.in_test_scope || sup.cfg_test_gated {
                &mut self.audit.test
            } else {
                &mut self.audit.production
            };
            target_bucket.push(SuppressionEntry {
                path: self.entry.rel_path.clone(),
                line: sup.line,
                crate_name: self.entry.crate_name.clone(),
                kind: sup.kind,
                lints: sup.lints,
                reason: sup.reason,
            });
        }
    }

    fn check_ignore_attr(&mut self, fn_name: &str, attrs: &[Attribute]) {
        if self.entry.async_only {
            return;
        }
        let Some(ignore_line) = find_unapproved_ignore_line(attrs) else {
            return;
        };

        let feature_gated = self.in_feature_gate || attrs_have_feature_gate(attrs);
        if feature_gated || self.is_ignore_allowlisted(fn_name) {
            return;
        }

        self.diagnostics.push(Diagnostic {
            rule: "ast.unapproved-ignore".to_owned(),
            severity: Severity::Error,
            path: Some(self.entry.rel_path.clone()),
            line: Some(ignore_line),
            crate_name: Some(self.entry.crate_name.clone()),
            message: format!("unapproved `#[ignore]` on test `{fn_name}`"),
            help: Some(
                "Gate expensive tests behind `#[cfg(feature = \"...\")]` or list the test in `allow-ignored-tests`."
                    .to_owned(),
            ),
        });
    }

    fn is_ignore_allowlisted(&self, fn_name: &str) -> bool {
        if self.allow_ignored.contains(fn_name) {
            return true;
        }
        if !self.mod_path.is_empty() {
            let qualified = format!("{}::{fn_name}", self.mod_path.join("::"));
            if self.allow_ignored.contains(qualified.as_str()) {
                return true;
            }
            let crate_qualified = format!("{}::{qualified}", self.entry.crate_name);
            if self.allow_ignored.contains(crate_qualified.as_str()) {
                return true;
            }
        }
        let crate_bare = format!("{}::{fn_name}", self.entry.crate_name);
        self.allow_ignored.contains(crate_bare.as_str())
    }
}

impl<'ast> Visit<'ast> for AstVisitor<'_> {
    fn visit_attribute(&mut self, attr: &'ast Attribute) {
        self.record_attribute(attr);
        visit::visit_attribute(self, attr);
    }

    fn visit_item_mod(&mut self, item_mod: &'ast ItemMod) {
        let prev_test = self.in_test_scope;
        let prev_feature = self.in_feature_gate;
        if attrs_have_cfg_test(&item_mod.attrs) {
            self.in_test_scope = true;
        }
        if attrs_have_feature_gate(&item_mod.attrs) {
            self.in_feature_gate = true;
        }
        self.mod_path.push(item_mod.ident.to_string());
        visit::visit_item_mod(self, item_mod);
        self.mod_path.pop();
        self.in_test_scope = prev_test;
        self.in_feature_gate = prev_feature;
    }

    fn visit_item_fn(&mut self, item_fn: &'ast ItemFn) {
        let prev_test = self.in_test_scope;
        let prev_feature = self.in_feature_gate;
        if attrs_have_cfg_test(&item_fn.attrs) || attrs_have_test_attr(&item_fn.attrs) {
            self.in_test_scope = true;
        }
        if attrs_have_feature_gate(&item_fn.attrs) {
            self.in_feature_gate = true;
        }
        if let Some(asyncness) = &item_fn.sig.asyncness {
            self.record_production_async(asyncness.span.start().line);
        }
        self.check_ignore_attr(&item_fn.sig.ident.to_string(), &item_fn.attrs);
        visit::visit_item_fn(self, item_fn);
        self.in_test_scope = prev_test;
        self.in_feature_gate = prev_feature;
    }

    fn visit_impl_item_fn(&mut self, item_fn: &'ast ImplItemFn) {
        let prev_test = self.in_test_scope;
        let prev_feature = self.in_feature_gate;
        if attrs_have_cfg_test(&item_fn.attrs) || attrs_have_test_attr(&item_fn.attrs) {
            self.in_test_scope = true;
        }
        if attrs_have_feature_gate(&item_fn.attrs) {
            self.in_feature_gate = true;
        }
        if let Some(asyncness) = &item_fn.sig.asyncness {
            self.record_production_async(asyncness.span.start().line);
        }
        self.check_ignore_attr(&item_fn.sig.ident.to_string(), &item_fn.attrs);
        visit::visit_impl_item_fn(self, item_fn);
        self.in_test_scope = prev_test;
        self.in_feature_gate = prev_feature;
    }

    fn visit_trait_item_fn(&mut self, item_fn: &'ast TraitItemFn) {
        let prev_test = self.in_test_scope;
        let prev_feature = self.in_feature_gate;
        if attrs_have_cfg_test(&item_fn.attrs) || attrs_have_test_attr(&item_fn.attrs) {
            self.in_test_scope = true;
        }
        if attrs_have_feature_gate(&item_fn.attrs) {
            self.in_feature_gate = true;
        }
        if let Some(asyncness) = &item_fn.sig.asyncness {
            self.record_production_async(asyncness.span.start().line);
        }
        visit::visit_trait_item_fn(self, item_fn);
        self.in_test_scope = prev_test;
        self.in_feature_gate = prev_feature;
    }

    fn visit_expr_async(&mut self, expr_async: &'ast ExprAsync) {
        let prev_test = self.in_test_scope;
        if attrs_have_cfg_test(&expr_async.attrs) {
            self.in_test_scope = true;
        }
        self.record_production_async(expr_async.async_token.span.start().line);
        visit::visit_expr_async(self, expr_async);
        self.in_test_scope = prev_test;
    }

    fn visit_item(&mut self, item: &'ast Item) {
        let prev_test = self.in_test_scope;
        let prev_feature = self.in_feature_gate;
        if let Some(attrs) = item_attrs(item) {
            if attrs_have_cfg_test(attrs) {
                self.in_test_scope = true;
            }
            if attrs_have_feature_gate(attrs) {
                self.in_feature_gate = true;
            }
        }
        visit::visit_item(self, item);
        self.in_test_scope = prev_test;
        self.in_feature_gate = prev_feature;
    }
}

fn item_attrs(item: &Item) -> Option<&[Attribute]> {
    match item {
        Item::Const(node) => Some(&node.attrs),
        Item::Enum(node) => Some(&node.attrs),
        Item::ExternCrate(node) => Some(&node.attrs),
        Item::Fn(node) => Some(&node.attrs),
        Item::ForeignMod(node) => Some(&node.attrs),
        Item::Impl(node) => Some(&node.attrs),
        Item::Macro(node) => Some(&node.attrs),
        Item::Mod(node) => Some(&node.attrs),
        Item::Static(node) => Some(&node.attrs),
        Item::Struct(node) => Some(&node.attrs),
        Item::Trait(node) => Some(&node.attrs),
        Item::TraitAlias(node) => Some(&node.attrs),
        Item::Type(node) => Some(&node.attrs),
        Item::Union(node) => Some(&node.attrs),
        Item::Use(node) => Some(&node.attrs),
        _ => None,
    }
}

fn extract_suppressions(attr: &Attribute, cfg_test_gated: bool, out: &mut Vec<ParsedSuppression>) {
    let line = attr.span().start().line;
    if path_is_ident(attr.path(), "allow") {
        if let Some(sup) =
            parse_suppression_meta(attr, SuppressionKind::Allow, line, cfg_test_gated)
        {
            out.push(sup);
        }
    } else if path_is_ident(attr.path(), "expect") {
        if let Some(sup) =
            parse_suppression_meta(attr, SuppressionKind::Expect, line, cfg_test_gated)
        {
            out.push(sup);
        }
    } else if path_is_ident(attr.path(), "cfg_attr") {
        parse_cfg_attr_suppressions(attr, line, cfg_test_gated, out);
    }
}

fn parse_suppression_meta(
    attr: &Attribute,
    kind: SuppressionKind,
    line: usize,
    cfg_test_gated: bool,
) -> Option<ParsedSuppression> {
    let Meta::List(list) = &attr.meta else {
        return None;
    };
    parse_suppression_tokens(list.tokens.clone(), kind, line, cfg_test_gated)
}

fn parse_suppression_tokens(
    tokens: TokenStream,
    kind: SuppressionKind,
    line: usize,
    cfg_test_gated: bool,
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
        cfg_test_gated,
    })
}

fn parse_cfg_attr_suppressions(
    attr: &Attribute,
    line: usize,
    cfg_test_gated: bool,
    out: &mut Vec<ParsedSuppression>,
) {
    let Meta::List(list) = &attr.meta else {
        return;
    };
    parse_cfg_attr_tokens(&list.tokens, line, cfg_test_gated, out);
}

/// Walk nested `cfg_attr(<predicate>, ...)` token lists, invoking `visitor` for each inner attribute.
pub(crate) fn visit_cfg_attr_items(
    tokens: &TokenStream,
    cfg_test_gated: bool,
    visitor: &mut impl FnMut(TokenStream, bool),
) {
    visit_cfg_attr_items_with_predicates(
        tokens,
        cfg_test_gated,
        &mut |attr_tokens, test_gated, _| visitor(attr_tokens, test_gated),
    );
}

fn visit_cfg_attr_items_with_predicates(
    tokens: &TokenStream,
    cfg_test_gated: bool,
    visitor: &mut impl FnMut(TokenStream, bool, &[CfgPredicate]),
) {
    let mut stack = vec![(tokens.clone(), cfg_test_gated, Vec::new())];

    while let Some((current_tokens, current_test_gated, mut predicates)) = stack.pop() {
        let mut parts = split_at_commas(current_tokens).into_iter();
        let Some(predicate_tokens) = parts.next() else {
            continue;
        };
        let predicate = parse_cfg_predicate(predicate_tokens, 0);
        let test_gated = current_test_gated || cfg_value_without_test(&predicate) == Some(false);
        predicates.push(predicate);

        let mut nested = Vec::new();
        for attr_tokens in parts {
            let mut iter = attr_tokens.clone().into_iter();
            if let (Some(TokenTree::Ident(name)), Some(TokenTree::Group(args)), None) =
                (iter.next(), iter.next(), iter.next())
                && ident_is(&name, "cfg_attr")
            {
                nested.push((args.stream(), test_gated, predicates.clone()));
            } else {
                visitor(attr_tokens, test_gated, predicates.as_slice());
            }
        }

        // Push in reverse so nested `cfg_attr` items are visited in source order.
        for frame in nested.into_iter().rev() {
            stack.push(frame);
        }
    }
}

fn find_unapproved_ignore_line(attrs: &[Attribute]) -> Option<usize> {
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
            false,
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

fn parse_cfg_attr_tokens(
    tokens: &TokenStream,
    line: usize,
    cfg_test_gated: bool,
    out: &mut Vec<ParsedSuppression>,
) {
    visit_cfg_attr_items(tokens, cfg_test_gated, &mut |attr_tokens, test_gated| {
        let mut iter = attr_tokens.into_iter();
        let (Some(TokenTree::Ident(name)), Some(TokenTree::Group(args)), None) =
            (iter.next(), iter.next(), iter.next())
        else {
            return;
        };

        if ident_is(&name, "allow") {
            if let Some(sup) =
                parse_suppression_tokens(args.stream(), SuppressionKind::Allow, line, test_gated)
            {
                out.push(sup);
            }
        } else if ident_is(&name, "expect")
            && let Some(sup) =
                parse_suppression_tokens(args.stream(), SuppressionKind::Expect, line, test_gated)
        {
            out.push(sup);
        }
    });
}

#[derive(Clone)]
enum CfgPredicate {
    Test,
    Feature(String),
    Not(Box<Self>),
    All(Vec<Self>),
    Any(Vec<Self>),
    Other,
}

fn parse_cfg_predicate(predicate: TokenStream, depth: usize) -> CfgPredicate {
    if depth >= MAX_CFG_DEPTH {
        return CfgPredicate::Other;
    }
    let mut tokens = predicate.into_iter();
    let Some(TokenTree::Ident(name)) = tokens.next() else {
        return CfgPredicate::Other;
    };
    match (name.unraw().to_string().as_str(), tokens.next()) {
        ("test", None) => CfgPredicate::Test,
        ("feature", Some(TokenTree::Punct(eq))) if eq.as_char() == '=' => {
            match (tokens.next(), tokens.next()) {
                (Some(TokenTree::Literal(lit)), None) => {
                    if let Ok(Lit::Str(lit_str)) =
                        syn::parse2::<Lit>(TokenStream::from(TokenTree::Literal(lit)))
                    {
                        CfgPredicate::Feature(lit_str.value())
                    } else {
                        CfgPredicate::Other
                    }
                }
                _ => CfgPredicate::Other,
            }
        }
        ("not", Some(TokenTree::Group(args)))
            if args.delimiter() == Delimiter::Parenthesis && tokens.next().is_none() =>
        {
            let mut items = split_at_commas(args.stream()).into_iter();
            if let (Some(inner), None) = (items.next(), items.next()) {
                CfgPredicate::Not(Box::new(parse_cfg_predicate(inner, depth + 1)))
            } else {
                CfgPredicate::Other
            }
        }
        ("all", Some(TokenTree::Group(args)))
            if args.delimiter() == Delimiter::Parenthesis && tokens.next().is_none() =>
        {
            CfgPredicate::All(
                split_at_commas(args.stream())
                    .into_iter()
                    .map(|item| parse_cfg_predicate(item, depth + 1))
                    .collect(),
            )
        }
        ("any", Some(TokenTree::Group(args)))
            if args.delimiter() == Delimiter::Parenthesis && tokens.next().is_none() =>
        {
            CfgPredicate::Any(
                split_at_commas(args.stream())
                    .into_iter()
                    .map(|item| parse_cfg_predicate(item, depth + 1))
                    .collect(),
            )
        }
        _ => CfgPredicate::Other,
    }
}

/// Evaluate a `cfg` predicate with `test` disabled; `None` means it depends on other configuration.
fn cfg_value_without_test(predicate: &CfgPredicate) -> Option<bool> {
    match predicate {
        CfgPredicate::Test => Some(false),
        CfgPredicate::Feature(_) | CfgPredicate::Other => None,
        CfgPredicate::Not(inner) => cfg_value_without_test(inner).map(|value| !value),
        CfgPredicate::All(items) => combine_cfg_values(items, false),
        CfgPredicate::Any(items) => combine_cfg_values(items, true),
    }
}

/// Combine `all(...)` (`deciding` = false) or `any(...)` (`deciding` = true) arguments.
fn combine_cfg_values(items: &[CfgPredicate], deciding: bool) -> Option<bool> {
    let values: Vec<Option<bool>> = items.iter().map(cfg_value_without_test).collect();
    if values.contains(&Some(deciding)) {
        Some(deciding)
    } else if values.contains(&None) {
        None
    } else {
        Some(!deciding)
    }
}

/// Return true when enclosing `cfg_attr` predicates depend only on Cargo features (with `test` = true)
/// and some choice of features makes their conjunction false.
fn predicates_allow_conditional_ignore(predicates: &[CfgPredicate]) -> bool {
    let mut features = Vec::new();
    if !predicates
        .iter()
        .all(|predicate| collect_feature_only_names(predicate, &mut features))
    {
        return false;
    }

    // Backtracking depth is bounded by `MAX_CFG_DEPTH` and total states by `MAX_CFG_SOLVER_STEPS`
    // so adversarial predicates cannot cause stack overflow or exponential runtime; anything that
    // exhausts the budget is conservatively rejected and requires `allow-ignored-tests`.
    if features.len() > MAX_CFG_DEPTH {
        return false;
    }

    let mut solver = CfgFalsifier {
        predicates,
        features: &features,
        assignments: vec![None; features.len()],
        steps_remaining: MAX_CFG_SOLVER_STEPS,
    };
    solver.can_falsify(0)
}

struct CfgFalsifier<'a> {
    predicates: &'a [CfgPredicate],
    features: &'a [String],
    assignments: Vec<Option<bool>>,
    steps_remaining: usize,
}

impl CfgFalsifier<'_> {
    fn can_falsify(&mut self, next_index: usize) -> bool {
        if self.steps_remaining == 0 {
            return false;
        }
        self.steps_remaining -= 1;

        let mut all_known_true = true;
        for predicate in self.predicates {
            match evaluate_in_test_build(predicate, self.features, &self.assignments) {
                Some(false) => return true,
                Some(true) => {}
                None => all_known_true = false,
            }
        }
        if all_known_true || next_index >= self.features.len() {
            return false;
        }

        for value in [false, true] {
            if let Some(slot) = self.assignments.get_mut(next_index) {
                *slot = Some(value);
            }
            if self.can_falsify(next_index + 1) {
                return true;
            }
        }
        if let Some(slot) = self.assignments.get_mut(next_index) {
            *slot = None;
        }
        false
    }
}

fn collect_feature_only_names(predicate: &CfgPredicate, features: &mut Vec<String>) -> bool {
    match predicate {
        CfgPredicate::Test => true,
        CfgPredicate::Feature(name) => {
            if !features.contains(name) {
                features.push(name.clone());
            }
            true
        }
        CfgPredicate::Not(inner) => collect_feature_only_names(inner, features),
        CfgPredicate::All(items) | CfgPredicate::Any(items) => items
            .iter()
            .all(|item| collect_feature_only_names(item, features)),
        CfgPredicate::Other => false,
    }
}

fn evaluate_in_test_build(
    predicate: &CfgPredicate,
    features: &[String],
    assignments: &[Option<bool>],
) -> Option<bool> {
    match predicate {
        CfgPredicate::Test | CfgPredicate::Other => Some(true),
        CfgPredicate::Feature(name) => features
            .iter()
            .position(|feature| feature == name)
            .and_then(|idx| assignments.get(idx).copied().flatten()),
        CfgPredicate::Not(inner) => {
            evaluate_in_test_build(inner, features, assignments).map(|value| !value)
        }
        CfgPredicate::All(items) => {
            let mut unknown = false;
            for item in items {
                match evaluate_in_test_build(item, features, assignments) {
                    Some(false) => return Some(false),
                    Some(true) => {}
                    None => unknown = true,
                }
            }
            (!unknown).then_some(true)
        }
        CfgPredicate::Any(items) => {
            let mut unknown = false;
            for item in items {
                match evaluate_in_test_build(item, features, assignments) {
                    Some(true) => return Some(true),
                    Some(false) => {}
                    None => unknown = true,
                }
            }
            (!unknown).then_some(false)
        }
    }
}

fn split_at_commas(tokens: TokenStream) -> Vec<TokenStream> {
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    tokens
        .split(|token| matches!(token, TokenTree::Punct(punct) if punct.as_char() == ','))
        .filter(|part| !part.is_empty())
        .map(|part| part.iter().cloned().collect())
        .collect()
}

/// Return true when the leading `cfg`/`cfg_attr` predicate can never hold without `test`.
fn predicate_requires_test(args: &TokenStream) -> bool {
    split_at_commas(args.clone())
        .into_iter()
        .next()
        .is_some_and(|predicate| {
            cfg_value_without_test(&parse_cfg_predicate(predicate, 0)) == Some(false)
        })
}

pub(crate) fn attrs_have_cfg_test(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        path_is_ident(attr.path(), "cfg")
            && matches!(&attr.meta, Meta::List(list) if predicate_requires_test(&list.tokens))
    })
}

fn attrs_have_feature_gate(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        if !path_is_ident(attr.path(), "cfg") {
            return false;
        }
        let mut found = false;
        if attr
            .parse_nested_meta(|meta| {
                if meta_has_feature(&meta) {
                    found = true;
                }
                Ok(())
            })
            .is_ok()
        {
            return found;
        }
        found
    })
}

fn meta_has_feature(meta: &ParseNestedMeta<'_>) -> bool {
    if path_is_ident(&meta.path, "feature") {
        if let Ok(value) = meta.value()
            && value.parse::<Lit>().is_ok()
        {
            return true;
        }
        return true;
    }
    let mut found = false;
    if meta
        .parse_nested_meta(|nested| {
            if meta_has_feature(&nested) {
                found = true;
            }
            Ok(())
        })
        .is_ok()
    {
        return found;
    }
    found
}

fn attrs_have_test_attr(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path()
            .segments
            .last()
            .is_some_and(|seg| ident_is(&seg.ident, "test"))
    })
}

fn ident_is(ident: &Ident, expected: &str) -> bool {
    ident.unraw() == expected
}

pub(crate) fn path_is_ident(path: &Path, expected: &str) -> bool {
    path.get_ident()
        .is_some_and(|ident| ident_is(ident, expected))
}

fn path_to_string(path: &Path) -> String {
    path.segments
        .iter()
        .map(|seg| seg.ident.unraw().to_string())
        .collect::<Vec<_>>()
        .join("::")
}

/// Run an audit-only AST suppression scan over exempt crate source files.
///
/// Emits zero Stage 1 diagnostics and does not record large-file hints.
pub(crate) fn audit_exempt_suppressions(
    files: &[SourceFileEntry],
    audit: &mut SuppressionAudit,
) -> Result<(), CheckError> {
    let allow_ignored = HashSet::new();
    let mut scratch = SuppressionAudit::default();
    let mut discarded_diagnostics = Vec::new();
    let mut discarded_async_sites = BTreeMap::new();

    for entry in files {
        let content = fs::read_to_string(&entry.abs_path).map_err(|source| CheckError::Io {
            path: entry.abs_path.clone(),
            source,
        })?;

        let Ok(syntax) = syn::parse_file(&content) else {
            continue;
        };

        if is_out_dir_include_file(&syntax) {
            continue;
        }

        let mut visitor = AstVisitor {
            entry,
            allow_ignored: &allow_ignored,
            in_test_scope: entry.is_test_tree,
            in_feature_gate: false,
            mod_path: Vec::new(),
            diagnostics: &mut discarded_diagnostics,
            audit: &mut scratch,
            first_async_sites: &mut discarded_async_sites,
        };
        visitor.visit_file(&syntax);
    }

    scratch.production.sort();
    scratch.test.sort();
    audit.exempt_production = scratch.production;
    audit.exempt_test = scratch.test;
    Ok(())
}
