//! `ast.no-dyn-trait` guardrail for internal (`publish = false`) and binary-only crates.

use std::path::{Path, PathBuf};

use syn::spanned::Spanned;
use syn::{TypeParamBound, TypeTraitObject};

use crate::check::ast::aliases::AliasStack;
use crate::check::source::SourceFileEntry;
use crate::check::types::{Diagnostic, Severity};

/// Whether the current `dyn` trait object appears inside a named `type` alias.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TypeAliasContext {
    Outside,
    Inside,
}

/// Normalize workspace-relative `allow-dyn-trait` paths from metadata.
pub(super) fn normalize_allowed_dyn_paths(raw_paths: impl Iterator<Item = String>) -> Vec<PathBuf> {
    raw_paths
        .filter_map(|raw| {
            let trimmed = raw.trim();
            let normalized = trimmed.trim_start_matches("./").trim_end_matches('/');
            if normalized.is_empty() || normalized == "." || Path::new(trimmed).is_absolute() {
                return None;
            }
            let path = PathBuf::from(normalized);
            if path
                .components()
                .any(|comp| matches!(comp, std::path::Component::ParentDir))
            {
                return None;
            }
            Some(path)
        })
        .collect()
}

/// True when `rel_path` is covered by an audited `allow-dyn-trait` metadata entry.
pub(super) fn is_path_allowed_dyn_trait(rel_path: &Path, allowed_paths: &[PathBuf]) -> bool {
    allowed_paths
        .iter()
        .any(|allowed| rel_path == allowed || rel_path.starts_with(allowed))
}

/// Validate a `dyn` trait object against `ast.no-dyn-trait` and its built-in exceptions.
pub(super) fn check_dyn_trait_object(
    entry: &SourceFileEntry,
    trait_obj: &TypeTraitObject,
    alias_ctx: TypeAliasContext,
    aliases: &AliasStack<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if is_allowed_dyn_trait(trait_obj, alias_ctx, aliases) {
        return;
    }

    diagnostics.push(Diagnostic {
        rule: "ast.no-dyn-trait".to_owned(),
        severity: Severity::Error,
        path: Some(entry.rel_path.clone()),
        line: Some(trait_obj.span().start().line),
        crate_name: Some(entry.crate_name.clone()),
        message: "`dyn` trait object is forbidden in production source of internal or binary-only crates"
            .to_owned(),
        help: Some(
            "Use a closed enum for internal dispatch, a named `type` alias for `dyn Fn*` callbacks, `dyn Error` / `dyn Future`, or record a narrow `allow-dyn-trait` entry with a reason."
                .to_owned(),
        ),
    });
}

fn is_allowed_dyn_trait(
    trait_obj: &TypeTraitObject,
    alias_ctx: TypeAliasContext,
    aliases: &AliasStack<'_>,
) -> bool {
    let mut has_allowed_principal = false;

    for bound in &trait_obj.bounds {
        if let TypeParamBound::Trait(trait_bound) = bound {
            let resolved = aliases.resolve_path(&trait_bound.path);
            let segs: Vec<&str> = resolved.iter().map(String::as_str).collect();
            if is_auto_trait_path(&segs) {
                continue;
            }
            if is_std_error_path(&segs)
                || is_std_future_path(&segs)
                || (alias_ctx == TypeAliasContext::Inside && is_std_fn_trait_path(&segs))
            {
                has_allowed_principal = true;
            } else {
                return false;
            }
        } else if !matches!(
            bound,
            TypeParamBound::Lifetime(_)
                | TypeParamBound::PreciseCapture(_)
                | TypeParamBound::Verbatim(_)
        ) {
            return false;
        }
    }

    has_allowed_principal
}

fn is_auto_trait_path(segs: &[&str]) -> bool {
    matches!(
        segs,
        ["Send" | "Sync" | "Unpin" | "UnwindSafe" | "RefUnwindSafe"]
            | ["marker", "Send" | "Sync" | "Unpin"]
            | ["std" | "core", "marker", "Send" | "Sync" | "Unpin"]
            | ["panic", "UnwindSafe" | "RefUnwindSafe"]
            | ["std" | "core", "panic", "UnwindSafe" | "RefUnwindSafe"]
    )
}

fn is_std_error_path(segs: &[&str]) -> bool {
    matches!(
        segs,
        ["Error"] | ["error", "Error"] | ["std" | "core", "error", "Error"]
    )
}

fn is_std_future_path(segs: &[&str]) -> bool {
    matches!(
        segs,
        ["Future"] | ["future", "Future"] | ["std" | "core", "future", "Future"]
    )
}

fn is_std_fn_trait_path(segs: &[&str]) -> bool {
    matches!(
        segs,
        ["Fn" | "FnMut" | "FnOnce"]
            | ["ops", "Fn" | "FnMut" | "FnOnce"]
            | ["std" | "core", "ops", "Fn" | "FnMut" | "FnOnce"]
    )
}
