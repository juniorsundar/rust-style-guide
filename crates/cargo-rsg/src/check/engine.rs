//! Orchestration engine for `cargo rsg check`.

use std::path::Path;

use crate::check::ast::check_ast_and_audit;
use crate::check::config::check_configs;
use crate::check::diff::compute_diff_summary;
use crate::check::manifest::check_manifests;
use crate::check::profiles::check_profiles;
use crate::check::source::collect_and_check_sources;
use crate::check::types::{CheckError, CheckOptions, CheckReport, ExemptCrateReport};
use crate::workspace::discover_workspace;

/// Run configuration, profile, manifest, source-tree, and AST guardrail checks on the workspace at `manifest_or_dir`.
pub fn run_check(
    manifest_or_dir: &Path,
    options: &CheckOptions,
) -> Result<CheckReport, CheckError> {
    let ws = discover_workspace(manifest_or_dir)?;

    let mut exempt_crates: Vec<ExemptCrateReport> = ws
        .metadata
        .exempt_crates
        .iter()
        .map(|entry| ExemptCrateReport {
            name: entry.name.clone(),
            reason: entry.reason.clone(),
        })
        .collect();
    exempt_crates.sort_by(|left, right| left.name.cmp(&right.name));

    let mut diagnostics = Vec::new();
    check_configs(&ws, &mut diagnostics)?;
    check_profiles(&ws, &mut diagnostics)?;
    check_manifests(manifest_or_dir, &ws, &mut diagnostics)?;

    let source_files = collect_and_check_sources(&ws, &mut diagnostics)?;
    let (suppressions, large_files) = check_ast_and_audit(&ws, &source_files, &mut diagnostics)?;

    let diff_summary = match &options.diff_base {
        Some(base_ref) => Some(compute_diff_summary(&ws, base_ref)?),
        None => None,
    };

    let passed = diagnostics.is_empty();
    Ok(CheckReport {
        workspace_root: ws.workspace_root,
        passed,
        exempt_crates,
        suppressions,
        large_files,
        diff_summary,
        diagnostics,
    })
}
