//! Scoped in-file `use` and `type` alias resolution for production AST guardrails.

use std::collections::HashMap;

use syn::ext::IdentExt as _;
use syn::{Item, Path, Stmt, Type, UseTree};

use crate::check::ast::cfg::attrs_have_cfg_test;

/// Maximum alias expansion steps to guard against cyclic `use` or `type` definitions.
pub(super) const MAX_ALIAS_DEPTH: usize = 8;

#[derive(Default)]
struct AliasScope<'ast> {
    use_aliases: HashMap<String, Vec<String>>,
    type_aliases: HashMap<String, &'ast Type>,
}

/// Lexical stack of in-file `use` and `type` aliases for the current module/block.
#[derive(Default)]
pub(super) struct AliasStack<'ast> {
    scopes: Vec<AliasScope<'ast>>,
}

impl<'ast> AliasStack<'ast> {
    /// Push a new lexical scope populated from a slice of items.
    pub(super) fn push_items(&mut self, items: &'ast [Item]) {
        let mut scope = AliasScope::default();
        for item in items {
            collect_item_aliases(item, &mut scope);
        }
        self.scopes.push(scope);
    }

    /// Push a new lexical scope populated from block statements.
    pub(super) fn push_stmts(&mut self, stmts: &'ast [Stmt]) {
        let mut scope = AliasScope::default();
        for stmt in stmts {
            if let Stmt::Item(item) = stmt {
                collect_item_aliases(item, &mut scope);
            }
        }
        self.scopes.push(scope);
    }

    /// Pop the innermost lexical scope.
    pub(super) fn pop(&mut self) {
        self.scopes.pop();
    }

    /// Resolve a `syn::Path` to unraw segment names, expanding any in-scope `use` aliases.
    pub(super) fn resolve_path(&self, path: &Path) -> Vec<String> {
        let mut segments: Vec<String> = path
            .segments
            .iter()
            .map(|seg| seg.ident.unraw().to_string())
            .collect();

        if path.leading_colon.is_some() || segments.is_empty() {
            return segments;
        }

        for _ in 0..MAX_ALIAS_DEPTH {
            let Some(first) = segments.first() else {
                break;
            };
            let Some(target) = self.lookup_use(first) else {
                break;
            };
            if target.is_empty() || target.first().map(String::as_str) == Some(first.as_str()) {
                break;
            }
            let mut expanded = Vec::with_capacity(target.len() + segments.len() - 1);
            expanded.extend(target.iter().cloned());
            expanded.extend(segments.into_iter().skip(1));
            segments = expanded;
        }

        segments
    }

    /// Look up an in-scope `type` alias by unraw identifier name.
    pub(super) fn lookup_type_alias(&self, name: &str) -> Option<&'ast Type> {
        for scope in self.scopes.iter().rev() {
            if let Some(ty) = scope.type_aliases.get(name) {
                return Some(*ty);
            }
        }
        None
    }

    fn lookup_use(&self, name: &str) -> Option<&[String]> {
        for scope in self.scopes.iter().rev() {
            if let Some(target) = scope.use_aliases.get(name) {
                return Some(target.as_slice());
            }
        }
        None
    }
}

/// Strip surrounding `Type::Group` and `Type::Paren` wrappers.
pub(super) fn unwrap_parens(mut ty: &Type) -> &Type {
    loop {
        if let Type::Group(group) = ty {
            ty = &group.elem;
        } else if let Type::Paren(paren) = ty {
            ty = &paren.elem;
        } else {
            return ty;
        }
    }
}

fn collect_item_aliases<'ast>(item: &'ast Item, scope: &mut AliasScope<'ast>) {
    if let Item::Use(item_use) = item {
        if !attrs_have_cfg_test(&item_use.attrs) {
            let mut prefix = Vec::new();
            collect_use_tree(&item_use.tree, &mut prefix, &mut scope.use_aliases);
        }
    } else if let Item::Type(item_type) = item {
        if !attrs_have_cfg_test(&item_type.attrs) {
            let name = item_type.ident.unraw().to_string();
            scope.type_aliases.insert(name, &item_type.ty);
        }
    } else if let Item::Trait(item_trait) = item {
        if !attrs_have_cfg_test(&item_trait.attrs) {
            // Local trait definitions shadow std/core names like `Error` or `Future`.
            let name = item_trait.ident.unraw().to_string();
            scope
                .use_aliases
                .insert(name.clone(), vec!["self".to_owned(), name]);
        }
    } else if let Item::Mod(item_mod) = item
        && !attrs_have_cfg_test(&item_mod.attrs)
    {
        // Local modules shadow std/core module prefixes like `error::Error` or `future::Future`.
        let name = item_mod.ident.unraw().to_string();
        scope
            .use_aliases
            .insert(name.clone(), vec!["self".to_owned(), name]);
    }
}

fn collect_use_tree(
    tree: &UseTree,
    prefix: &mut Vec<String>,
    out: &mut HashMap<String, Vec<String>>,
) {
    match tree {
        UseTree::Path(use_path) => {
            prefix.push(use_path.ident.unraw().to_string());
            collect_use_tree(&use_path.tree, prefix, out);
            prefix.pop();
        }
        UseTree::Name(use_name) => {
            let ident = use_name.ident.unraw().to_string();
            if ident == "self" {
                if let Some(last) = prefix.last().cloned() {
                    out.insert(last, prefix.clone());
                }
            } else {
                let mut full = prefix.clone();
                full.push(ident.clone());
                out.insert(ident, full);
            }
        }
        UseTree::Rename(use_rename) => {
            let alias = use_rename.rename.unraw().to_string();
            if alias == "_" {
                return;
            }
            let ident = use_rename.ident.unraw().to_string();
            if ident == "self" {
                if !prefix.is_empty() {
                    out.insert(alias, prefix.clone());
                }
            } else {
                let mut full = prefix.clone();
                full.push(ident);
                out.insert(alias, full);
            }
        }
        UseTree::Group(use_group) => {
            for item in &use_group.items {
                collect_use_tree(item, prefix, out);
            }
        }
        UseTree::Glob(_) => {}
    }
}
