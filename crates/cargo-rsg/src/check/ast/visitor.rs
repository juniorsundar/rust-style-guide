//! AST traversal driver for guardrails, suppression auditing, and async usage detection.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::PathBuf;

use syn::visit::{self, Visit};
use syn::{
    Arm, Attribute, Block, ExprAsync, Field, File, ImplItem, ImplItemFn, ImplItemType, Item,
    ItemFn, ItemImpl, ItemMod, ItemType, Local, Signature, TraitItem, TraitItemFn, TraitItemType,
    TypeTraitObject, Variant,
};

use crate::baselines::Profile;
use crate::check::ast::aliases::AliasStack;
use crate::check::ast::cfg::{
    TestGating, attrs_have_cfg_test, attrs_have_feature_gate, attrs_have_test_attr,
    impl_item_attrs, item_attrs, trait_item_attrs,
};
use crate::check::ast::dyn_trait::{
    TypeAliasContext, check_dyn_trait_object, is_path_allowed_dyn_trait,
    normalize_allowed_dyn_paths,
};
use crate::check::ast::signatures::{check_function_signature, collect_into_path_params};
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
    no_dyn_trait_crates: &HashSet<String>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(SuppressionAudit, Vec<LargeFileHint>), CheckError> {
    let ctx = AstCheckContext {
        allow_ignored: ws
            .metadata
            .allow_ignored_tests
            .iter()
            .map(String::as_str)
            .collect(),
        no_dyn_trait_crates,
        allowed_dyn_paths: normalize_allowed_dyn_paths(
            ws.metadata
                .allow_dyn_trait
                .iter()
                .map(|entry| entry.path.as_str()),
        ),
    };
    let mut audit = SuppressionAudit::default();
    let mut large_files = Vec::new();
    let mut first_async_sites: BTreeMap<String, (PathBuf, usize)> = BTreeMap::new();

    for entry in files {
        check_source_file(
            entry,
            &ctx,
            diagnostics,
            &mut audit,
            &mut large_files,
            &mut first_async_sites,
        )?;
    }

    emit_async_profile_diagnostics(ws, test_support_crates, first_async_sites, diagnostics);
    audit.production.sort();
    audit.test.sort();
    large_files.sort();
    Ok((audit, large_files))
}

struct AstCheckContext<'a> {
    allow_ignored: HashSet<&'a str>,
    no_dyn_trait_crates: &'a HashSet<String>,
    allowed_dyn_paths: Vec<PathBuf>,
}

fn check_source_file(
    entry: &SourceFileEntry,
    ctx: &AstCheckContext<'_>,
    diagnostics: &mut Vec<Diagnostic>,
    audit: &mut SuppressionAudit,
    large_files: &mut Vec<LargeFileHint>,
    first_async_sites: &mut BTreeMap<String, (PathBuf, usize)>,
) -> Result<(), CheckError> {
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
            return Ok(());
        }
    };

    if is_out_dir_include_file(&syntax) {
        return Ok(());
    }

    if entry.async_only {
        let mut visitor = AstVisitor::new(
            entry,
            &ctx.allow_ignored,
            ProdRuleScope::Disabled,
            diagnostics,
            audit,
            first_async_sites,
        );
        visitor.visit_file(&syntax);
        return Ok(());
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

    let enforce_prod_rules = !entry.is_test_tree && !entry.prod_crates.is_empty();
    let enforce_no_dyn = enforce_prod_rules
        && entry
            .prod_crates
            .iter()
            .any(|name| ctx.no_dyn_trait_crates.contains(name))
        && !is_path_allowed_dyn_trait(&entry.rel_path, &ctx.allowed_dyn_paths);
    let prod_scope = if !enforce_prod_rules {
        ProdRuleScope::Disabled
    } else if enforce_no_dyn {
        ProdRuleScope::Full
    } else {
        ProdRuleScope::SignaturesOnly
    };

    let mut visitor = AstVisitor::new(
        entry,
        &ctx.allow_ignored,
        prod_scope,
        diagnostics,
        audit,
        first_async_sites,
    );
    visitor.visit_file(&syntax);
    Ok(())
}

fn emit_async_profile_diagnostics(
    ws: &WorkspaceInfo,
    test_support_crates: &HashSet<String>,
    first_async_sites: BTreeMap<String, (PathBuf, usize)>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let crates_requiring_async: HashSet<&str> = ws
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
        if crates_requiring_async.contains(crate_name.as_str()) {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProdRuleScope {
    Disabled,
    SignaturesOnly,
    Full,
}

impl ProdRuleScope {
    fn checks_signatures(self) -> bool {
        match self {
            Self::Disabled => false,
            Self::SignaturesOnly | Self::Full => true,
        }
    }

    fn checks_no_dyn(self) -> bool {
        match self {
            Self::Disabled | Self::SignaturesOnly => false,
            Self::Full => true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FnKind {
    Free,
    ImplMethod,
    TraitMethod,
}

struct AstVisitor<'a, 'ast> {
    entry: &'a SourceFileEntry,
    allow_ignored: &'a HashSet<&'a str>,
    prod_scope: ProdRuleScope,
    in_test_scope: bool,
    in_feature_gate: bool,
    in_trait_impl: bool,
    type_alias_ctx: TypeAliasContext,
    enclosing_into_path_params: HashSet<String>,
    aliases: AliasStack<'ast>,
    mod_path: Vec<String>,
    diagnostics: &'a mut Vec<Diagnostic>,
    audit: &'a mut SuppressionAudit,
    first_async_sites: &'a mut BTreeMap<String, (PathBuf, usize)>,
}

impl<'a> AstVisitor<'a, '_> {
    fn new(
        entry: &'a SourceFileEntry,
        allow_ignored: &'a HashSet<&'a str>,
        prod_scope: ProdRuleScope,
        diagnostics: &'a mut Vec<Diagnostic>,
        audit: &'a mut SuppressionAudit,
        first_async_sites: &'a mut BTreeMap<String, (PathBuf, usize)>,
    ) -> Self {
        Self {
            entry,
            allow_ignored,
            prod_scope,
            in_test_scope: entry.is_test_tree,
            in_feature_gate: false,
            in_trait_impl: false,
            type_alias_ctx: TypeAliasContext::Outside,
            enclosing_into_path_params: HashSet::new(),
            aliases: AliasStack::default(),
            mod_path: Vec::new(),
            diagnostics,
            audit,
            first_async_sites,
        }
    }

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
        extract_suppressions(attr, TestGating::Production, &mut parsed);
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

    fn visit_fn_like(
        &mut self,
        kind: FnKind,
        attrs: &[Attribute],
        signature: &Signature,
        recurse: impl FnOnce(&mut Self),
    ) {
        let prev_test = self.in_test_scope;
        let prev_feature = self.in_feature_gate;
        if attrs_have_cfg_test(attrs) || attrs_have_test_attr(attrs) {
            self.in_test_scope = true;
        }
        if attrs_have_feature_gate(attrs) {
            self.in_feature_gate = true;
        }
        if let Some(asyncness) = &signature.asyncness {
            self.record_production_async(asyncness.span.start().line);
        }
        if self.prod_scope.checks_signatures() && !self.in_test_scope {
            match kind {
                FnKind::Free | FnKind::TraitMethod => {
                    let empty = HashSet::new();
                    check_function_signature(
                        self.entry,
                        signature,
                        &empty,
                        &self.aliases,
                        self.diagnostics,
                    );
                }
                FnKind::ImplMethod if !self.in_trait_impl => {
                    check_function_signature(
                        self.entry,
                        signature,
                        &self.enclosing_into_path_params,
                        &self.aliases,
                        self.diagnostics,
                    );
                }
                FnKind::ImplMethod => {}
            }
        }
        if kind != FnKind::TraitMethod {
            self.check_ignore_attr(&signature.ident.to_string(), attrs);
        }
        recurse(self);
        self.in_test_scope = prev_test;
        self.in_feature_gate = prev_feature;
    }

    fn visit_with_cfg_test(&mut self, attrs: &[Attribute], recurse: impl FnOnce(&mut Self)) {
        let prev_test = self.in_test_scope;
        if attrs_have_cfg_test(attrs) {
            self.in_test_scope = true;
        }
        recurse(self);
        self.in_test_scope = prev_test;
    }
}

impl<'ast> Visit<'ast> for AstVisitor<'_, 'ast> {
    fn visit_file(&mut self, file: &'ast File) {
        self.aliases.push_items(&file.items);
        visit::visit_file(self, file);
        self.aliases.pop();
    }

    fn visit_block(&mut self, block: &'ast Block) {
        self.aliases.push_stmts(&block.stmts);
        visit::visit_block(self, block);
        self.aliases.pop();
    }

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
        if let Some((_, items)) = &item_mod.content {
            self.aliases.push_items(items);
            visit::visit_item_mod(self, item_mod);
            self.aliases.pop();
        } else {
            visit::visit_item_mod(self, item_mod);
        }
        self.mod_path.pop();
        self.in_test_scope = prev_test;
        self.in_feature_gate = prev_feature;
    }

    fn visit_item_impl(&mut self, item_impl: &'ast ItemImpl) {
        let prev_test = self.in_test_scope;
        let prev_trait_impl = self.in_trait_impl;
        let prev_params = std::mem::take(&mut self.enclosing_into_path_params);
        if attrs_have_cfg_test(&item_impl.attrs) {
            self.in_test_scope = true;
        }
        self.in_trait_impl = item_impl.trait_.is_some();
        if !self.in_trait_impl {
            self.enclosing_into_path_params =
                collect_into_path_params(&item_impl.generics, &self.aliases);
        }
        visit::visit_item_impl(self, item_impl);
        self.enclosing_into_path_params = prev_params;
        self.in_trait_impl = prev_trait_impl;
        self.in_test_scope = prev_test;
    }

    fn visit_item_type(&mut self, item_type: &'ast ItemType) {
        self.visit_with_cfg_test(&item_type.attrs, |this| {
            for attr in &item_type.attrs {
                this.visit_attribute(attr);
            }
            this.visit_visibility(&item_type.vis);
            this.visit_ident(&item_type.ident);
            this.visit_generics(&item_type.generics);
            let prev_ctx = this.type_alias_ctx;
            this.type_alias_ctx = TypeAliasContext::Inside;
            this.visit_type(&item_type.ty);
            this.type_alias_ctx = prev_ctx;
        });
    }

    fn visit_impl_item_type(&mut self, item_type: &'ast ImplItemType) {
        self.visit_with_cfg_test(&item_type.attrs, |this| {
            for attr in &item_type.attrs {
                this.visit_attribute(attr);
            }
            this.visit_visibility(&item_type.vis);
            this.visit_ident(&item_type.ident);
            this.visit_generics(&item_type.generics);
            let prev_ctx = this.type_alias_ctx;
            this.type_alias_ctx = TypeAliasContext::Inside;
            this.visit_type(&item_type.ty);
            this.type_alias_ctx = prev_ctx;
        });
    }

    fn visit_trait_item_type(&mut self, item_type: &'ast TraitItemType) {
        self.visit_with_cfg_test(&item_type.attrs, |this| {
            for attr in &item_type.attrs {
                this.visit_attribute(attr);
            }
            this.visit_ident(&item_type.ident);
            this.visit_generics(&item_type.generics);
            for bound in &item_type.bounds {
                this.visit_type_param_bound(bound);
            }
            if let Some((_, default_ty)) = &item_type.default {
                let prev_ctx = this.type_alias_ctx;
                this.type_alias_ctx = TypeAliasContext::Inside;
                this.visit_type(default_ty);
                this.type_alias_ctx = prev_ctx;
            }
        });
    }

    fn visit_item_fn(&mut self, item_fn: &'ast ItemFn) {
        self.visit_fn_like(FnKind::Free, &item_fn.attrs, &item_fn.sig, |this| {
            visit::visit_item_fn(this, item_fn);
        });
    }

    fn visit_impl_item(&mut self, item: &'ast ImplItem) {
        let prev_test = self.in_test_scope;
        if impl_item_attrs(item).is_some_and(attrs_have_cfg_test) {
            self.in_test_scope = true;
        }
        visit::visit_impl_item(self, item);
        self.in_test_scope = prev_test;
    }

    fn visit_impl_item_fn(&mut self, item_fn: &'ast ImplItemFn) {
        self.visit_fn_like(FnKind::ImplMethod, &item_fn.attrs, &item_fn.sig, |this| {
            visit::visit_impl_item_fn(this, item_fn);
        });
    }

    fn visit_trait_item(&mut self, item: &'ast TraitItem) {
        let prev_test = self.in_test_scope;
        if trait_item_attrs(item).is_some_and(attrs_have_cfg_test) {
            self.in_test_scope = true;
        }
        visit::visit_trait_item(self, item);
        self.in_test_scope = prev_test;
    }

    fn visit_trait_item_fn(&mut self, item_fn: &'ast TraitItemFn) {
        self.visit_fn_like(FnKind::TraitMethod, &item_fn.attrs, &item_fn.sig, |this| {
            visit::visit_trait_item_fn(this, item_fn);
        });
    }

    fn visit_variant(&mut self, variant: &'ast Variant) {
        self.visit_with_cfg_test(&variant.attrs, |this| visit::visit_variant(this, variant));
    }

    fn visit_field(&mut self, field: &'ast Field) {
        self.visit_with_cfg_test(&field.attrs, |this| visit::visit_field(this, field));
    }

    fn visit_local(&mut self, local: &'ast Local) {
        self.visit_with_cfg_test(&local.attrs, |this| visit::visit_local(this, local));
    }

    fn visit_arm(&mut self, arm: &'ast Arm) {
        self.visit_with_cfg_test(&arm.attrs, |this| visit::visit_arm(this, arm));
    }

    fn visit_type_trait_object(&mut self, trait_obj: &'ast TypeTraitObject) {
        if self.prod_scope.checks_no_dyn() && !self.in_test_scope {
            check_dyn_trait_object(
                self.entry,
                trait_obj,
                self.type_alias_ctx,
                &self.aliases,
                self.diagnostics,
            );
        }
        visit::visit_type_trait_object(self, trait_obj);
    }

    fn visit_expr_async(&mut self, expr_async: &'ast ExprAsync) {
        self.visit_with_cfg_test(&expr_async.attrs, |this| {
            this.record_production_async(expr_async.async_token.span.start().line);
            visit::visit_expr_async(this, expr_async);
        });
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

        let mut visitor = AstVisitor::new(
            entry,
            &allow_ignored,
            ProdRuleScope::Disabled,
            &mut discarded_diagnostics,
            &mut scratch,
            &mut discarded_async_sites,
        );
        visitor.visit_file(&syntax);
    }

    scratch.production.sort();
    scratch.test.sort();
    audit.exempt_production = scratch.production;
    audit.exempt_test = scratch.test;
    Ok(())
}
