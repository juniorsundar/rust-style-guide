//! Domain Profile composition checks (crate-root deny blocks and merged crate-local `clippy.toml`).

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::PathBuf;

use crate::baselines::AsyncClippyMode;
use crate::baselines::{Profile, ProfileTarget, profile_baseline};
use crate::check::config::verify_clippy_file;
use crate::check::types::{CheckError, Diagnostic, Severity};
use crate::reconcile::rel_to_root;
use crate::workspace::{CrateTarget, MemberCrate, WorkspaceInfo};

const PROFILE_BEGIN: &str = "// rsg:profile-begin";
const PROFILE_END: &str = "// rsg:profile-end";

/// Run all Domain Profile composition checks across non-exempt workspace members.
pub(crate) fn check_profiles(
    ws: &WorkspaceInfo,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), CheckError> {
    check_crate_root_blocks(ws, diagnostics)?;
    check_crate_local_clippy(ws, diagnostics)?;
    Ok(())
}

fn check_crate_root_blocks(
    ws: &WorkspaceInfo,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), CheckError> {
    let mut target_specs: BTreeMap<PathBuf, (String, Vec<String>)> = BTreeMap::new();

    for member in &ws.members {
        if member.is_exempt {
            continue;
        }
        for target in &member.targets {
            let Some(profile_target) = classify_target(target) else {
                continue;
            };
            let lints = collect_lints_for_target(member, profile_target)?;
            let entry = target_specs
                .entry(target.src_path.clone())
                .or_insert_with(|| (member.name.clone(), Vec::new()));
            for lint in lints {
                if !entry.1.contains(&lint) {
                    entry.1.push(lint);
                }
            }
        }
    }

    for (src_path, (crate_name, expected_lints)) in target_specs {
        if !src_path.is_file() {
            continue;
        }
        let content = fs::read_to_string(&src_path).map_err(|source| CheckError::Io {
            path: src_path.clone(),
            source,
        })?;
        let rel = rel_to_root(&ws.workspace_root, &src_path);
        verify_source_block(&rel, &crate_name, &content, &expected_lints, diagnostics);
    }

    Ok(())
}

fn verify_source_block(
    rel: &std::path::Path,
    crate_name: &str,
    source: &str,
    expected_lints: &[String],
    diagnostics: &mut Vec<Diagnostic>,
) {
    let lines: Vec<&str> = source.lines().collect();
    let begin_idx = lines.iter().position(|line| line.trim() == PROFILE_BEGIN);
    let end_idx = begin_idx.and_then(|start| {
        lines
            .iter()
            .skip(start)
            .position(|line| line.trim() == PROFILE_END)
            .map(|offset| start + offset)
    });

    if expected_lints.is_empty() {
        if let Some(start) = begin_idx {
            diagnostics.push(Diagnostic {
                rule: "profile.block-stale".to_owned(),
                severity: Severity::Error,
                path: Some(rel.to_path_buf()),
                line: Some(start + 1),
                crate_name: Some(crate_name.to_owned()),
                message: format!(
                    "crate `{crate_name}` has a managed profile block, but none of its profiles adds crate-root lints to this target"
                ),
                help: Some("run `cargo rsg sync` to remove stale profile blocks".to_owned()),
            });
        }
        return;
    }

    let (Some(start), Some(end)) = (begin_idx, end_idx) else {
        diagnostics.push(Diagnostic {
            rule: "profile.block-missing".to_owned(),
            severity: Severity::Error,
            path: Some(rel.to_path_buf()),
            line: None,
            crate_name: Some(crate_name.to_owned()),
            message: format!(
                "crate `{crate_name}` is missing its managed `{PROFILE_BEGIN}` .. `{PROFILE_END}` deny block"
            ),
            help: Some("run `cargo rsg sync` to generate the crate-root profile block".to_owned()),
        });
        return;
    };

    let actual_block = lines.get(start..=end).unwrap_or(&[]).join("\n");
    let expected_block = render_expected_block(expected_lints);
    if actual_block != expected_block {
        diagnostics.push(Diagnostic {
            rule: "profile.block-drift".to_owned(),
            severity: Severity::Error,
            path: Some(rel.to_path_buf()),
            line: Some(start + 1),
            crate_name: Some(crate_name.to_owned()),
            message: format!(
                "managed crate-root profile deny block in `{crate_name}` has drifted from declared profiles"
            ),
            help: Some("run `cargo rsg sync` to reconcile the crate-root profile block".to_owned()),
        });
    }
}

fn check_crate_local_clippy(
    ws: &WorkspaceInfo,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), CheckError> {
    for member in &ws.members {
        if member.is_exempt || member.root_dir == ws.workspace_root {
            continue;
        }
        let local_path = member.root_dir.join("clippy.toml");
        if member.profiles.contains(&Profile::Async) {
            verify_clippy_file(
                ws,
                &local_path,
                AsyncClippyMode::Included,
                Some(member.name.clone()),
                "profile.clippy-missing",
                "profile.clippy-drift",
                diagnostics,
            )?;
        } else if local_path.is_file() {
            let existing = fs::read_to_string(&local_path).map_err(|source| CheckError::Io {
                path: local_path.clone(),
                source,
            })?;
            if existing.starts_with("# Managed by cargo-rsg") {
                diagnostics.push(Diagnostic {
                    rule: "profile.clippy-stale".to_owned(),
                    severity: Severity::Error,
                    path: Some(rel_to_root(&ws.workspace_root, &local_path)),
                    line: None,
                    crate_name: Some(member.name.clone()),
                    message: format!(
                        "crate `{}` has a stale managed crate-local `clippy.toml` without the `async` profile",
                        member.name
                    ),
                    help: Some("run `cargo rsg sync` to remove stale crate-local `clippy.toml`".to_owned()),
                });
            }
        }
    }

    Ok(())
}

fn classify_target(target: &CrateTarget) -> Option<ProfileTarget> {
    if target.kinds.iter().any(|kind| {
        matches!(
            kind.as_str(),
            "lib" | "rlib" | "dylib" | "cdylib" | "staticlib" | "proc-macro"
        )
    }) {
        Some(ProfileTarget::Lib)
    } else if target.kinds.iter().any(|kind| kind == "bin") {
        Some(ProfileTarget::Bin)
    } else {
        None
    }
}

fn collect_lints_for_target(
    member: &MemberCrate,
    target_kind: ProfileTarget,
) -> Result<Vec<String>, CheckError> {
    let mut seen = HashSet::new();
    let mut lints = Vec::new();

    for &profile in &member.profiles {
        let baseline = profile_baseline(profile)?;
        if baseline.targets.contains(&target_kind) {
            for lint in baseline.crate_root_deny_lints {
                if seen.insert(lint.clone()) {
                    lints.push(lint);
                }
            }
        }
    }

    Ok(lints)
}

fn render_expected_block(lints: &[String]) -> String {
    let mut out = String::new();
    out.push_str(PROFILE_BEGIN);
    if let [single] = lints {
        out.push_str("\n#![deny(");
        out.push_str(single);
        out.push_str(")]\n");
    } else {
        out.push_str("\n#![deny(\n");
        for (idx, lint) in lints.iter().enumerate() {
            out.push_str("    ");
            out.push_str(lint);
            if idx + 1 < lints.len() {
                out.push(',');
            }
            out.push('\n');
        }
        out.push_str(")]\n");
    }
    out.push_str(PROFILE_END);
    out
}
