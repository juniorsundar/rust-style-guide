//! Structural AST checks: logic-free parent modules, production line counting, and `OUT_DIR` includes.

use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{File, ImplItem, Item, ItemMacro, TraitItem};

use crate::check::ast::cfg::{attrs_have_cfg_test, item_attrs};
use crate::check::source::{SourceFileEntry, TargetRootKind};
use crate::check::types::{Diagnostic, Severity};

/// Line-count threshold above which a non-blocking large-file hint is emitted.
pub(super) const LARGE_FILE_LINE_THRESHOLD: usize = 500;

pub(super) fn check_logic_free_parent(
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
            Item::Const(_)
            | Item::Enum(_)
            | Item::Fn(_)
            | Item::ForeignMod(_)
            | Item::Impl(_)
            | Item::Static(_)
            | Item::Struct(_)
            | Item::Trait(_)
            | Item::TraitAlias(_)
            | Item::Type(_)
            | Item::Union(_)
            | Item::Verbatim(_)
            | _ => false,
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

pub(super) fn count_production_lines(content: &str, syntax: &File) -> usize {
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
            ImplItem::Verbatim(_) | _ => None,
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
            TraitItem::Verbatim(_) | _ => None,
        };
        if attrs.is_some_and(attrs_have_cfg_test) {
            let span = item.span();
            self.spans.push((span.start().line, span.end().line));
            return;
        }
        visit::visit_trait_item(self, item);
    }
}

pub(super) fn is_out_dir_include_file(syntax: &File) -> bool {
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
