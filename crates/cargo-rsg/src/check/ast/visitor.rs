//! AST traversal for guardrails, suppression auditing, and async usage detection.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{
    Arm, Attribute, Block, ExprAssign, ExprAsync, ExprCall, Field, File, ForeignItem, ImplItem,
    ImplItemFn, ImplItemType, Item, ItemFn, ItemImpl, ItemMod, ItemTrait, ItemType, Local, Macro,
    Signature, Stmt, TraitItem, TraitItemFn, TraitItemType, TypeTraitObject, Variant,
};

use crate::check::ast::aliases::AliasStack;
use crate::check::ast::cfg::{
    TestGating, attrs_have_cfg_test, attrs_have_feature_gate, attrs_have_test_attr,
    foreign_item_attrs, impl_item_attrs, item_attrs, trait_item_attrs,
};
use crate::check::ast::comments::SourceComments;
use crate::check::ast::discards::{self, Extent};
use crate::check::ast::dyn_trait::{TypeAliasContext, check_dyn_trait_object};
use crate::check::ast::macro_discards;
use crate::check::ast::signatures::{check_function_signature, collect_into_path_params};
use crate::check::ast::suppressions::{
    BANNED_LINT_GROUPS, extract_suppressions, find_unapproved_ignore_line,
};
use crate::check::ast::test_branch::{self, Site, TestArms};
use crate::check::source::SourceFileEntry;
use crate::check::types::{Diagnostic, Severity, SuppressionAudit, SuppressionEntry};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ProdRuleScope {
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

    fn checks_statements(self) -> bool {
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

pub(super) struct AstVisitor<'a, 'ast> {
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
    comments: SourceComments,
    enclosing: Vec<Extent>,
    /// Attributes already checked for test branches where their owner was known.
    checked_attrs: HashSet<*const Attribute>,
    /// The site of the next item to be visited: `BlockItem` for one declared inside a block.
    next_item_site: Site,
    test_arms: &'a mut TestArms,
    diagnostics: &'a mut Vec<Diagnostic>,
    audit: &'a mut SuppressionAudit,
    first_async_sites: &'a mut BTreeMap<String, (PathBuf, usize)>,
}

impl<'a> AstVisitor<'a, '_> {
    pub(super) fn new(
        entry: &'a SourceFileEntry,
        allow_ignored: &'a HashSet<&'a str>,
        prod_scope: ProdRuleScope,
        diagnostics: &'a mut Vec<Diagnostic>,
        audit: &'a mut SuppressionAudit,
        first_async_sites: &'a mut BTreeMap<String, (PathBuf, usize)>,
        test_arms: &'a mut TestArms,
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
            comments: SourceComments::default(),
            enclosing: Vec::new(),
            checked_attrs: HashSet::new(),
            next_item_site: Site::Item,
            test_arms,
            diagnostics,
            audit,
            first_async_sites,
        }
    }

    /// Give the discard rules the comments of the file about to be visited.
    pub(super) fn read_comments(&mut self, source: &str) {
        if self.prod_scope.checks_statements() {
            self.comments = SourceComments::new(source);
        }
    }

    /// The innermost statement or `match` arm, or `node` itself outside any.
    fn enclosing_extent(&self, node: &impl Spanned) -> Extent {
        self.enclosing
            .last()
            .copied()
            .unwrap_or_else(|| Extent::of(node))
    }

    /// Check attributes for test branches. Call before entering the test scope they open.
    fn check_test_gates(&mut self, attrs: &[Attribute], site: Site) {
        let enforced = self.enforces_statement_rules();
        for attr in attrs {
            if self.checked_attrs.insert(std::ptr::from_ref(attr)) && enforced {
                test_branch::check_attribute(self.entry, attr, site, self.diagnostics);
            }
        }
    }

    fn enforces_statement_rules(&self) -> bool {
        self.prod_scope.checks_statements() && !self.in_test_scope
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
                FnKind::Free => {
                    let empty = HashSet::new();
                    check_function_signature(
                        self.entry,
                        signature,
                        &empty,
                        &self.aliases,
                        self.diagnostics,
                    );
                }
                FnKind::ImplMethod if self.in_trait_impl => {}
                FnKind::ImplMethod | FnKind::TraitMethod => {
                    check_function_signature(
                        self.entry,
                        signature,
                        &self.enclosing_into_path_params,
                        &self.aliases,
                        self.diagnostics,
                    );
                }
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
        self.check_test_gates(&file.attrs, Site::Item);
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
        // Anything not checked with its owner sits on an expression, field, or parameter.
        self.check_test_gates(std::slice::from_ref(attr), Site::Code);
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

    fn visit_item_trait(&mut self, item_trait: &'ast ItemTrait) {
        let prev_params = std::mem::replace(
            &mut self.enclosing_into_path_params,
            collect_into_path_params(&item_trait.generics, &self.aliases),
        );
        visit::visit_item_trait(self, item_trait);
        self.enclosing_into_path_params = prev_params;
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
        if let Some(attrs) = impl_item_attrs(item) {
            self.check_test_gates(attrs, Site::Item);
        }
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
        if let Some(attrs) = trait_item_attrs(item) {
            self.check_test_gates(attrs, Site::Item);
        }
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
        self.check_test_gates(&variant.attrs, Site::Item);
        if self.prod_scope.checks_statements() {
            self.test_arms.record_variant(self.entry, variant);
        }
        self.visit_with_cfg_test(&variant.attrs, |this| visit::visit_variant(this, variant));
    }

    fn visit_field(&mut self, field: &'ast Field) {
        self.check_test_gates(&field.attrs, Site::Code);
        self.visit_with_cfg_test(&field.attrs, |this| visit::visit_field(this, field));
    }

    fn visit_local(&mut self, local: &'ast Local) {
        self.check_test_gates(&local.attrs, Site::Code);
        self.visit_with_cfg_test(&local.attrs, |this| {
            if this.enforces_statement_rules() {
                discards::check_local(this.entry, local, &mut this.comments, this.diagnostics);
            }
            visit::visit_local(this, local);
        });
    }

    fn visit_expr_assign(&mut self, assign: &'ast ExprAssign) {
        if self.enforces_statement_rules() {
            let enclosing = self.enclosing_extent(assign);
            discards::check_assign(
                self.entry,
                assign,
                enclosing,
                &mut self.comments,
                self.diagnostics,
            );
        }
        visit::visit_expr_assign(self, assign);
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        if self.enforces_statement_rules() {
            let enclosing = self.enclosing_extent(call);
            discards::check_call(
                self.entry,
                call,
                &self.aliases,
                enclosing,
                &mut self.comments,
                self.diagnostics,
            );
        }
        visit::visit_expr_call(self, call);
    }

    fn visit_arm(&mut self, arm: &'ast Arm) {
        self.enclosing.push(Extent::of(arm));
        self.check_test_gates(&arm.attrs, Site::Arm);
        if self.enforces_statement_rules() {
            self.test_arms.record_arm(self.entry, arm);
        }
        self.visit_with_cfg_test(&arm.attrs, |this| visit::visit_arm(this, arm));
        self.enclosing.pop();
    }

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        self.enclosing.push(Extent::of(stmt));
        if matches!(stmt, Stmt::Item(_)) {
            self.next_item_site = Site::BlockItem;
        }
        visit::visit_stmt(self, stmt);
        self.enclosing.pop();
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

    fn visit_macro(&mut self, node: &'ast Macro) {
        if self.enforces_statement_rules() {
            let executed = macro_discards::executed_tokens(node);
            test_branch::check_macro(self.entry, node, executed.clone(), self.diagnostics);
            macro_discards::check_macro(
                self.entry,
                executed,
                &self.aliases,
                &mut self.comments,
                self.diagnostics,
            );
        }
        visit::visit_macro(self, node);
    }

    fn visit_foreign_item(&mut self, item: &'ast ForeignItem) {
        if let Some(attrs) = foreign_item_attrs(item) {
            self.check_test_gates(attrs, Site::Item);
        }
        visit::visit_foreign_item(self, item);
    }

    fn visit_expr_async(&mut self, expr_async: &'ast ExprAsync) {
        self.check_test_gates(&expr_async.attrs, Site::Code);
        self.visit_with_cfg_test(&expr_async.attrs, |this| {
            this.record_production_async(expr_async.async_token.span.start().line);
            visit::visit_expr_async(this, expr_async);
        });
    }

    fn visit_item(&mut self, item: &'ast Item) {
        let site = std::mem::replace(&mut self.next_item_site, Site::Item);
        if let Some(attrs) = item_attrs(item) {
            self.check_test_gates(attrs, site);
        }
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
