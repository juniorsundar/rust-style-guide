//! Checks of `clippy-checks` and `allow-dyn-trait` metadata entries.

use std::path::{Path, PathBuf};

use crate::check::types::{Diagnostic, Severity};
use crate::workspace::WorkspaceInfo;

pub(super) fn check_clippy_checks(ws: &WorkspaceInfo, diagnostics: &mut Vec<Diagnostic>) {
    let manifest_rel = PathBuf::from("Cargo.toml");
    for (idx, entry) in ws.metadata.clippy_checks.iter().enumerate() {
        let entry_num = idx + 1;
        if let Some(package) = &entry.package
            && !ws.members.iter().any(|member| member.name == *package)
        {
            diagnostics.push(Diagnostic {
                rule: "config.clippy-check-unknown-package".to_owned(),
                severity: Severity::Error,
                path: Some(manifest_rel.clone()),
                line: None,
                crate_name: None,
                message: format!(
                    "`clippy-checks[{entry_num}]` references unknown workspace package `{package}`"
                ),
                help: Some(
                    "Set `package` to an existing workspace member name, or omit `package` for a workspace-wide check.".to_owned(),
                ),
            });
        }

        if entry.no_default_features && entry.all_features {
            diagnostics.push(Diagnostic {
                rule: "config.clippy-check-contradictory-features".to_owned(),
                severity: Severity::Error,
                path: Some(manifest_rel.clone()),
                line: None,
                crate_name: entry.package.clone(),
                message: format!(
                    "`clippy-checks[{entry_num}]` sets both `no-default-features = true` and `all-features = true`"
                ),
                help: Some(
                    "Choose either `no-default-features = true` or `all-features = true`, not both.".to_owned(),
                ),
            });
        }

        if entry.all_features && !entry.features.is_empty() {
            diagnostics.push(Diagnostic {
                rule: "config.clippy-check-contradictory-features".to_owned(),
                severity: Severity::Error,
                path: Some(manifest_rel.clone()),
                line: None,
                crate_name: entry.package.clone(),
                message: format!(
                    "`clippy-checks[{entry_num}]` sets `all-features = true` alongside explicit `features`"
                ),
                help: Some(
                    "Either use `all-features = true` alone or specify explicit `features` without `all-features`.".to_owned(),
                ),
            });
        }
    }
}

/// Normalize a workspace-relative path from metadata, returning `None` if it is empty, `.`,
/// absolute, or escapes the workspace root via `..`.
pub(crate) fn normalize_workspace_rel_path(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    let normalized = trimmed.trim_start_matches("./").trim_end_matches('/');
    if normalized.is_empty() || normalized == "." || Path::new(trimmed).is_absolute() {
        return None;
    }
    let path = PathBuf::from(normalized);
    if path
        .components()
        .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return None;
    }
    Some(path)
}

pub(super) fn check_allow_dyn_trait(ws: &WorkspaceInfo, diagnostics: &mut Vec<Diagnostic>) {
    let manifest_rel = PathBuf::from("Cargo.toml");
    for (idx, entry) in ws.metadata.allow_dyn_trait.iter().enumerate() {
        let entry_num = idx + 1;
        if normalize_workspace_rel_path(&entry.path).is_none() {
            diagnostics.push(Diagnostic {
                rule: "config.allow-dyn-trait-invalid".to_owned(),
                severity: Severity::Error,
                path: Some(manifest_rel.clone()),
                line: None,
                crate_name: None,
                message: format!(
                    "`allow-dyn-trait[{entry_num}]` must specify a non-empty workspace-relative path (found `{}`)",
                    entry.path
                ),
                help: Some(
                    "Set `path` to a specific workspace-relative file or directory path (for example `crates/app/src/bridge.rs`)."
                        .to_owned(),
                ),
            });
        }

        if entry.reason.trim().is_empty() {
            diagnostics.push(Diagnostic {
                rule: "config.allow-dyn-trait-invalid".to_owned(),
                severity: Severity::Error,
                path: Some(manifest_rel.clone()),
                line: None,
                crate_name: None,
                message: format!(
                    "`allow-dyn-trait[{entry_num}]` for `{}` must include a non-empty `reason`",
                    entry.path
                ),
                help: Some(
                    "Document why `dyn` trait objects are required at this boundary.".to_owned(),
                ),
            });
        }
    }
}
