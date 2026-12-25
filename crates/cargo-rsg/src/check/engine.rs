//! Orchestration engine for `cargo rsg check`.

use std::path::Path;

use crate::check::ast::check_ast_and_audit;
use crate::check::config::check_configs;
use crate::check::diff::compute_diff_summary;
use crate::check::manifest::check_manifests;
use crate::check::pipeline::{
    run_ci_tools_stage, run_clippy_stage, run_doc_stage, run_fmt_stage, run_test_stage,
};
use crate::check::profiles::check_profiles;
use crate::check::source::collect_and_check_sources;
use crate::check::types::{
    CheckError, CheckOptions, CheckReport, ExemptCrateReport, StageResult, StageStatus,
};
use crate::workspace::discover_workspace;

/// Run the fastest-first `cargo rsg check` verification pipeline on `manifest_or_dir`.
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
    let mut stages = Vec::new();
    let mut advisory_notes = Vec::new();

    // Stage 1: Custom structural, AST, manifest, profile, and config checks.
    check_configs(&ws, &mut diagnostics)?;
    check_profiles(&ws, &mut diagnostics)?;
    let manifest_facts = check_manifests(manifest_or_dir, &ws, &mut diagnostics)?;
    let source_files = collect_and_check_sources(&ws, &mut diagnostics)?;
    let (suppressions, large_files) = check_ast_and_audit(
        &ws,
        &source_files,
        &manifest_facts.test_support_crates,
        &mut diagnostics,
    )?;

    let stage1_failed = !diagnostics.is_empty();
    stages.push(StageResult {
        stage: 1,
        name: "custom".to_owned(),
        status: if stage1_failed {
            StageStatus::Failed
        } else {
            StageStatus::Passed
        },
        detail: if stage1_failed {
            Some(format!("{} diagnostic(s)", diagnostics.len()))
        } else {
            None
        },
    });

    let halted = options.fail_fast && stage1_failed;
    run_cargo_stages(
        &ws,
        options,
        halted,
        &mut stages,
        &mut diagnostics,
        &mut advisory_notes,
    )?;

    // Stage 6: Suppression and exempt-crates audit summary.
    stages.push(StageResult {
        stage: if options.ci { 7 } else { 6 },
        name: "audit".to_owned(),
        status: StageStatus::Passed,
        detail: Some(format!(
            "{} production, {} test suppressions, {} exempt crate(s)",
            suppressions.production.len(),
            suppressions.test.len(),
            exempt_crates.len()
        )),
    });

    let diff_summary = match &options.diff_base {
        Some(base_ref) => Some(compute_diff_summary(&ws, base_ref)?),
        None => None,
    };

    let passed = diagnostics.is_empty();
    Ok(CheckReport {
        workspace_root: ws.workspace_root,
        passed,
        quick: options.quick,
        ci: options.ci,
        stages,
        advisory_notes,
        exempt_crates,
        suppressions,
        large_files,
        diff_summary,
        diagnostics,
    })
}

fn run_cargo_stages(
    ws: &crate::workspace::WorkspaceInfo,
    options: &CheckOptions,
    mut halted: bool,
    stages: &mut Vec<StageResult>,
    diagnostics: &mut Vec<crate::check::types::Diagnostic>,
    advisory_notes: &mut Vec<String>,
) -> Result<(), CheckError> {
    if halted {
        stages.push(skipped_stage(2, "fmt", "stopped by --fail-fast"));
    } else {
        let fmt_result = run_fmt_stage(ws, diagnostics);
        if options.fail_fast && fmt_result.status == StageStatus::Failed {
            halted = true;
        }
        stages.push(fmt_result);
    }

    let mut compile_failed = false;
    if halted {
        stages.push(skipped_stage(3, "clippy", "stopped by --fail-fast"));
    } else {
        let (clippy_result, failed) = run_clippy_stage(ws, options.ci, diagnostics)?;
        compile_failed = failed;
        if options.fail_fast && failed {
            halted = true;
        }
        stages.push(clippy_result);
    }

    if options.quick {
        stages.push(skipped_stage(4, "doc", "skipped in --quick mode"));
    } else if halted {
        stages.push(skipped_stage(4, "doc", "stopped by --fail-fast"));
    } else {
        let doc_result = run_doc_stage(ws, options.ci, diagnostics);
        if options.fail_fast && doc_result.status == StageStatus::Failed {
            halted = true;
        }
        stages.push(doc_result);
    }

    if options.quick {
        stages.push(skipped_stage(5, "test", "skipped in --quick mode"));
    } else if halted {
        stages.push(skipped_stage(5, "test", "stopped by --fail-fast"));
    } else if compile_failed {
        stages.push(skipped_stage(
            5,
            "test",
            "skipped due to compilation failure in stage 3",
        ));
    } else {
        let test_result = run_test_stage(ws, options.ci, diagnostics);
        if options.fail_fast && test_result.status == StageStatus::Failed {
            halted = true;
        }
        stages.push(test_result);
    }

    if options.ci {
        if halted {
            stages.push(skipped_stage(6, "ci-tools", "stopped by --fail-fast"));
        } else {
            stages.push(run_ci_tools_stage(ws, diagnostics, advisory_notes)?);
        }
    }

    Ok(())
}

fn skipped_stage(stage: u8, name: &str, reason: &str) -> StageResult {
    StageResult {
        stage,
        name: name.to_owned(),
        status: StageStatus::Skipped,
        detail: Some(reason.to_owned()),
    }
}
