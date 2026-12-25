//! Stage 6 `cargo-deny` discovery and execution for root and crate-local `deny.toml` manifests.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use crate::check::pipeline::{ToolOutcome, run_tool, stage_diagnostic};
use crate::check::types::{CheckError, Diagnostic, Severity};
use crate::reconcile::rel_to_root;
use crate::workspace::{MemberCrate, WorkspaceInfo};

const DENY_CHECK_SECTIONS: [&str; 4] = ["advisories", "bans", "licenses", "sources"];

#[derive(Default)]
struct DenyRunState {
    failed: bool,
    tool_missing: bool,
}

/// Run workspace-root and non-exempt crate-local `cargo-deny` checks in `--ci` mode.
pub(super) fn run_deny_checks(
    ws: &WorkspaceInfo,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<bool, CheckError> {
    let mut state = DenyRunState::default();

    if ws.workspace_root.join("deny.toml").is_file() {
        run_root_deny_check(ws, diagnostics, &mut state);
    }

    for member in &ws.members {
        if member.is_exempt || member.root_dir == ws.workspace_root {
            continue;
        }
        let deny_path = member.root_dir.join("deny.toml");
        if !deny_path.is_file() {
            continue;
        }
        run_member_deny_check(ws, member, &deny_path, diagnostics, &mut state)?;
    }

    Ok(state.failed)
}

fn run_root_deny_check(
    ws: &WorkspaceInfo,
    diagnostics: &mut Vec<Diagnostic>,
    state: &mut DenyRunState,
) {
    match run_tool(&ws.workspace_root, "cargo-deny", &["check"], &[]) {
        ToolOutcome::Passed => {}
        ToolOutcome::Failed(output) => {
            state.failed = true;
            diagnostics.push(stage_diagnostic(
                "pipeline.cargo-deny",
                format!("cargo-deny check failed: {output}"),
                "Resolve dependency policy issues reported by cargo-deny.",
            ));
        }
        ToolOutcome::Missing => {
            state.failed = true;
            state.tool_missing = true;
            diagnostics.push(missing_deny_diagnostic(None, None));
        }
    }
}

fn run_member_deny_check(
    ws: &WorkspaceInfo,
    member: &MemberCrate,
    deny_path: &Path,
    diagnostics: &mut Vec<Diagnostic>,
    state: &mut DenyRunState,
) -> Result<(), CheckError> {
    let rel_deny = rel_to_root(&ws.workspace_root, deny_path);
    let Some(sections) = parse_member_deny_sections(member, deny_path, &rel_deny, diagnostics)?
    else {
        state.failed = true;
        return Ok(());
    };

    if state.tool_missing {
        return Ok(());
    }

    let rel_manifest = rel_to_root(&ws.workspace_root, &member.manifest_path);
    let mut args: Vec<OsString> = vec![
        OsString::from("--manifest-path"),
        rel_manifest.into_os_string(),
        OsString::from("--config"),
        rel_deny.clone().into_os_string(),
        OsString::from("check"),
    ];
    args.extend(sections.iter().map(OsString::from));

    match run_tool(&ws.workspace_root, "cargo-deny", &args, &[]) {
        ToolOutcome::Passed => {}
        ToolOutcome::Failed(output) => {
            state.failed = true;
            diagnostics.push(Diagnostic {
                rule: "pipeline.cargo-deny".to_owned(),
                severity: Severity::Error,
                path: Some(rel_deny),
                line: None,
                crate_name: Some(member.name.clone()),
                message: format!(
                    "crate-local cargo-deny check ({}) failed for crate `{}`: {output}",
                    sections.join(", "),
                    member.name
                ),
                help: Some("Resolve dependency policy issues reported by cargo-deny.".to_owned()),
            });
        }
        ToolOutcome::Missing => {
            state.failed = true;
            state.tool_missing = true;
            diagnostics.push(missing_deny_diagnostic(
                Some(rel_deny),
                Some(member.name.clone()),
            ));
        }
    }

    Ok(())
}

fn parse_member_deny_sections(
    member: &MemberCrate,
    deny_path: &Path,
    rel_deny: &Path,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Option<Vec<&'static str>>, CheckError> {
    let content = fs::read_to_string(deny_path).map_err(|source| CheckError::Io {
        path: deny_path.to_path_buf(),
        source,
    })?;

    let parsed: toml::Value = match toml::from_str(&content) {
        Ok(val) => val,
        Err(err) => {
            diagnostics.push(Diagnostic {
                rule: "pipeline.cargo-deny".to_owned(),
                severity: Severity::Error,
                path: Some(rel_deny.to_path_buf()),
                line: None,
                crate_name: Some(member.name.clone()),
                message: format!(
                    "invalid crate-local deny.toml for crate `{}`: {err}",
                    member.name
                ),
                help: Some("Fix the TOML syntax in the crate-local deny.toml.".to_owned()),
            });
            return Ok(None);
        }
    };

    let sections: Vec<&'static str> = DENY_CHECK_SECTIONS
        .iter()
        .copied()
        .filter(|section| parsed.get(*section).is_some_and(toml::Value::is_table))
        .collect();

    if sections.is_empty() {
        diagnostics.push(Diagnostic {
            rule: "pipeline.cargo-deny".to_owned(),
            severity: Severity::Error,
            path: Some(rel_deny.to_path_buf()),
            line: None,
            crate_name: Some(member.name.clone()),
            message: format!(
                "crate-local deny.toml for crate `{}` declares none of the supported check tables (`advisories`, `bans`, `licenses`, `sources`)",
                member.name
            ),
            help: Some(
                "Declare at least one of `[advisories]`, `[bans]`, `[licenses]`, or `[sources]` in the crate-local deny.toml.".to_owned(),
            ),
        });
        return Ok(None);
    }

    Ok(Some(sections))
}

fn missing_deny_diagnostic(path: Option<PathBuf>, crate_name: Option<String>) -> Diagnostic {
    Diagnostic {
        rule: "pipeline.cargo-deny".to_owned(),
        severity: Severity::Error,
        path,
        line: None,
        crate_name,
        message: "cargo-deny is required when deny.toml exists in --ci mode".to_owned(),
        help: Some("Install cargo-deny and ensure it is on PATH.".to_owned()),
    }
}
