//! AST traversal driver for guardrails, suppression auditing, and async usage detection.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::PathBuf;

use syn::visit::{self, Visit};
use syn::{Attribute, ExprAsync, ImplItemFn, Item, ItemFn, ItemMod, TraitItemFn};

use crate::baselines::Profile;
use crate::check::ast::cfg::{
    attrs_have_cfg_test, attrs_have_feature_gate, attrs_have_test_attr, item_attrs,
};
use crate::check::ast::structure::{
    LARGE_FILE_LINE_THRESHOLD, check_logic_free_parent, count_production_lines,
    is_out_dir_include_file,
};
use crate::check::ast::suppressions::{
    BANNED_LINT_GROUPS, check_crate_root_suppressions, extract_suppressions,
    find_unapproved_ignore_line,
};
use crate::check::source::SourceFileEntry;
use crate::check::types::{
    CheckError, Diagnostic, LargeFileHint, Severity, SuppressionAudit, SuppressionEntry,
};
use crate::workspace::WorkspaceInfo;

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
