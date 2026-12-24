//! Managed crate-root `#![deny(...)]` profile block reconciliation.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::PathBuf;

use crate::baselines::{ProfileTarget, profile_baseline};
use crate::reconcile::{ChangeKind, FileOp, ReconcileError, rel_to_root};
use crate::workspace::{CrateTarget, MemberCrate, WorkspaceInfo};

/// Opening delimiter for managed crate-root profile deny blocks.
pub(crate) const PROFILE_BEGIN: &str = "// rsg:profile-begin";

/// Closing delimiter for managed crate-root profile deny blocks.
pub(crate) const PROFILE_END: &str = "// rsg:profile-end";

/// Plan updates to crate-root `// rsg:profile-begin` ... `// rsg:profile-end` blocks.
pub(crate) fn plan_profile_blocks(ws: &WorkspaceInfo) -> Result<Vec<FileOp>, ReconcileError> {
    let mut target_lints: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();

    for member in &ws.members {
        for target in &member.targets {
            let Some(profile_target) = classify_target(target) else {
                continue;
            };

            let lints = if member.is_exempt {
                Vec::new()
            } else {
                collect_lints_for_target(member, profile_target)?
            };

            let entry = target_lints.entry(target.src_path.clone()).or_default();
            for lint in lints {
                if !entry.contains(&lint) {
                    entry.push(lint);
                }
            }
        }
    }

    let mut ops = Vec::new();
    for (src_path, lints) in target_lints {
        if !src_path.is_file() {
            continue;
        }
        let original = fs::read_to_string(&src_path).map_err(|source| ReconcileError::Io {
            path: src_path.clone(),
            source,
        })?;
        let updated = reconcile_source_block(&original, &lints);
        if updated != original {
            let reason = if lints.is_empty() {
                "remove empty managed crate-root profile block".to_owned()
            } else {
                "reconcile managed crate-root profile deny block".to_owned()
            };
            ops.push(FileOp {
                rel_path: rel_to_root(&ws.workspace_root, &src_path),
                abs_path: src_path,
                kind: ChangeKind::Update,
                reason,
                content: Some(updated),
            });
        }
    }

    Ok(ops)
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
) -> Result<Vec<String>, ReconcileError> {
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

fn render_block(lints: &[String]) -> String {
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

fn reconcile_source_block(source: &str, deny_lints: &[String]) -> String {
    let source_lines: Vec<&str> = source.lines().collect();
    let begin_idx = source_lines
        .iter()
        .position(|line| line.trim() == PROFILE_BEGIN);
    let end_idx = begin_idx.and_then(|start| {
        source_lines
            .iter()
            .skip(start)
            .position(|line| line.trim() == PROFILE_END)
            .map(|offset| start + offset)
    });

    if let (Some(start), Some(end)) = (begin_idx, end_idx) {
        return replace_or_remove_range(&source_lines, start, end, deny_lints);
    }

    if deny_lints.is_empty() {
        return source.to_owned();
    }

    insert_new_block(&source_lines, &render_block(deny_lints))
}

fn replace_or_remove_range(
    source_lines: &[&str],
    start: usize,
    end: usize,
    deny_lints: &[String],
) -> String {
    let mut result: Vec<String> = Vec::with_capacity(source_lines.len());
    let before = source_lines.get(..start).unwrap_or(&[]);
    let after = source_lines.get(end + 1..).unwrap_or(&[]);

    if deny_lints.is_empty() {
        result.extend(before.iter().map(|line| (*line).to_owned()));
        // Drop a single separating blank line after the removed block if it would leave
        // leading blank lines or consecutive blank lines.
        let mut after_iter = after.iter();
        if let Some(first_after) = after_iter.next() {
            let prev_is_blank_or_empty = result.last().is_none_or(|line| line.trim().is_empty());
            if !(first_after.trim().is_empty() && prev_is_blank_or_empty) {
                result.push((*first_after).to_owned());
            }
            result.extend(after_iter.map(|line| (*line).to_owned()));
        }
        while result.last().is_some_and(|line| line.trim().is_empty()) {
            result.pop();
        }
    } else {
        result.extend(before.iter().map(|line| (*line).to_owned()));
        result.push(render_block(deny_lints));
        result.extend(after.iter().map(|line| (*line).to_owned()));
    }

    if result.is_empty() {
        String::new()
    } else {
        let mut joined = result.join("\n");
        joined.push('\n');
        joined
    }
}

fn insert_new_block(lines: &[&str], block: &str) -> String {
    // Insert after leading `//!` inner doc comments and `#![...]` inner attributes.
    let mut insert_at = 0;
    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("//!") || trimmed.starts_with("#![") || trimmed.is_empty() {
            insert_at = idx + 1;
        } else {
            break;
        }
    }

    // Back up past trailing blank lines in the header so we emit exactly one blank separator.
    while insert_at > 0
        && lines
            .get(insert_at - 1)
            .is_some_and(|line| line.trim().is_empty())
    {
        insert_at -= 1;
    }

    let mut out = Vec::new();
    let before = lines.get(..insert_at).unwrap_or(&[]);
    let after = lines.get(insert_at..).unwrap_or(&[]);

    out.extend(before.iter().map(|line| (*line).to_owned()));
    if !before.is_empty() {
        out.push(String::new());
    }
    out.push(block.to_owned());

    let trimmed_after: Vec<&str> = after
        .iter()
        .copied()
        .skip_while(|line| line.trim().is_empty())
        .collect();
    if !trimmed_after.is_empty() {
        out.push(String::new());
        out.extend(trimmed_after.into_iter().map(str::to_owned));
    }

    let mut joined = out.join("\n");
    joined.push('\n');
    joined
}
