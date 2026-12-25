//! Orchestration engine for `cargo rsg check`.

use std::fmt::Write as _;
use std::path::Path;

use crate::check::ast::{audit_exempt_suppressions, check_ast_and_audit};
use crate::check::config::check_configs;
use crate::check::diff::compute_diff_summary;
use crate::check::manifest::check_manifests;
use crate::check::pipeline::{
    run_ci_tools_stage, run_clippy_stage, run_doc_stage, run_fmt_stage, run_test_stage,
};
use crate::check::profiles::check_profiles;
use crate::check::source::{collect_and_check_sources, collect_exempt_sources};
use crate::check::types::{
    AllowDynTraitReport, CheckError, CheckOptions, CheckReport, ExemptCrateReport, StageResult,
    StageStatus,
};
use crate::workspace::{discover_workspace, exempt_workspace_lints_advisory};

/// Run the fastest-first `cargo rsg check` verification pipeline on `manifest_or_dir`.
pub fn run_check(
    manifest_or_dir: &Path,
    options: &CheckOptions,
) -> Result<CheckReport, CheckError> {
    let ws = discover_workspace(manifest_or_dir)?;
    let (exempt_crates, allow_dyn_trait) = collect_metadata_reports(&ws);

    let mut diagnostics = Vec::new();
    let mut stages = Vec::new();
    let mut advisory_notes = Vec::new();
    if let Some(note) = exempt_workspace_lints_advisory(&ws)
        .map_err(|(path, source)| CheckError::Io { path, source })?
    {
        advisory_notes.push(note);
    }

    // Stage 1: Custom structural, AST, manifest, profile, and config checks.
    check_configs(&ws, &mut diagnostics)?;
    check_profiles(&ws, &mut diagnostics)?;
    let manifest_facts = check_manifests(manifest_or_dir, &ws, &mut diagnostics)?;
    let source_files = collect_and_check_sources(&ws, &mut diagnostics)?;
    let (mut suppressions, large_files) = check_ast_and_audit(
        &ws,
        &source_files,
        &manifest_facts.test_support_crates,
        &manifest_facts.no_dyn_trait_crates,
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

    let initial_state = if options.fail_fast && stage1_failed {
        PipelineState::Halted
    } else {
        PipelineState::Running
    };
    run_cargo_stages(
        &ws,
        options,
        initial_state,
        &mut stages,
        &mut diagnostics,
        &mut advisory_notes,
    )?;

    // Stage 6: Suppression and exempt-crates audit summary.
    stages.push(run_audit_stage(
        &ws,
        options,
        exempt_crates.len(),
        allow_dyn_trait.len(),
        &mut suppressions,
    )?);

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
        allow_dyn_trait,
        suppressions,
        large_files,
        diff_summary,
        diagnostics,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PipelineState {
    Running,
    Halted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MemberExemptionState {
    SomeActive,
    AllExempt,
}

fn run_cargo_stages(
    ws: &crate::workspace::WorkspaceInfo,
    options: &CheckOptions,
    mut state: PipelineState,
    stages: &mut Vec<StageResult>,
    diagnostics: &mut Vec<crate::check::types::Diagnostic>,
    advisory_notes: &mut Vec<String>,
) -> Result<(), CheckError> {
    let member_state = if !ws.members.is_empty() && ws.members.iter().all(|member| member.is_exempt)
    {
        MemberExemptionState::AllExempt
    } else {
        MemberExemptionState::SomeActive
    };

    if let Some(reason) = skip_reason(state, member_state) {
        stages.push(skipped_stage(2, "fmt", reason));
    } else {
        let fmt_result = run_fmt_stage(ws, diagnostics);
        if options.fail_fast && fmt_result.status == StageStatus::Failed {
            state = PipelineState::Halted;
        }
        stages.push(fmt_result);
    }

    let mut compile_failed = false;
    if let Some(reason) = skip_reason(state, member_state) {
        stages.push(skipped_stage(3, "clippy", reason));
    } else {
        let (clippy_result, failed) = run_clippy_stage(ws, options, diagnostics)?;
        compile_failed = failed;
        if options.fail_fast && failed {
            state = PipelineState::Halted;
        }
        stages.push(clippy_result);
    }

    if options.quick {
        stages.push(skipped_stage(4, "doc", "skipped in --quick mode"));
    } else if let Some(reason) = skip_reason(state, member_state) {
        stages.push(skipped_stage(4, "doc", reason));
    } else {
        let doc_result = run_doc_stage(ws, options, diagnostics);
        if options.fail_fast && doc_result.status == StageStatus::Failed {
            state = PipelineState::Halted;
        }
        stages.push(doc_result);
    }

    if options.quick {
        stages.push(skipped_stage(5, "test", "skipped in --quick mode"));
    } else if state == PipelineState::Halted {
        stages.push(skipped_stage(5, "test", "stopped by --fail-fast"));
    } else if compile_failed {
        stages.push(skipped_stage(
            5,
            "test",
            "skipped due to compilation failure in stage 3",
        ));
    } else {
        let test_result = run_test_stage(ws, options, diagnostics);
        if options.fail_fast && test_result.status == StageStatus::Failed {
            state = PipelineState::Halted;
        }
        stages.push(test_result);
    }

    if options.ci {
        if state == PipelineState::Halted {
            stages.push(skipped_stage(6, "ci-tools", "stopped by --fail-fast"));
        } else {
            stages.push(run_ci_tools_stage(ws, diagnostics, advisory_notes)?);
        }
    }

    Ok(())
}

/// Explain why Stages 2-4 should not run, if they should not.
fn skip_reason(state: PipelineState, member_state: MemberExemptionState) -> Option<&'static str> {
    if state == PipelineState::Halted {
        Some("stopped by --fail-fast")
    } else if member_state == MemberExemptionState::AllExempt {
        Some("all workspace members are exempt via exempt-crates")
    } else {
        None
    }
}

fn run_audit_stage(
    ws: &crate::workspace::WorkspaceInfo,
    options: &CheckOptions,
    exempt_count: usize,
    allow_dyn_count: usize,
    suppressions: &mut crate::check::types::SuppressionAudit,
) -> Result<StageResult, CheckError> {
    let exempt_sources = collect_exempt_sources(ws)?;
    audit_exempt_suppressions(&exempt_sources, suppressions)?;

    let mut detail = if exempt_count == 0 {
        format!(
            "{} production, {} test suppressions, 0 exempt crate(s)",
            suppressions.production.len(),
            suppressions.test.len(),
        )
    } else {
        format!(
            "{} active production, {} active test, {} exempt production, {} exempt test suppressions, {exempt_count} exempt crate(s)",
            suppressions.production.len(),
            suppressions.test.len(),
            suppressions.exempt_production.len(),
            suppressions.exempt_test.len(),
        )
    };
    if allow_dyn_count > 0 {
        // Writing to an in-memory `String` is infallible.
        let _ = write!(detail, ", {allow_dyn_count} allow-dyn-trait exception(s)");
    }

    Ok(StageResult {
        stage: if options.ci { 7 } else { 6 },
        name: "audit".to_owned(),
        status: StageStatus::Passed,
        detail: Some(detail),
    })
}

fn collect_metadata_reports(
    ws: &crate::workspace::WorkspaceInfo,
) -> (Vec<ExemptCrateReport>, Vec<AllowDynTraitReport>) {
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

    let mut allow_dyn_trait: Vec<AllowDynTraitReport> = ws
        .metadata
        .allow_dyn_trait
        .iter()
        .map(|entry| AllowDynTraitReport {
            path: entry.path.clone(),
            reason: entry.reason.clone(),
        })
        .collect();
    allow_dyn_trait.sort();

    (exempt_crates, allow_dyn_trait)
}

fn skipped_stage(stage: u8, name: &str, reason: &str) -> StageResult {
    StageResult {
        stage,
        name: name.to_owned(),
        status: StageStatus::Skipped,
        detail: Some(reason.to_owned()),
    }
}
