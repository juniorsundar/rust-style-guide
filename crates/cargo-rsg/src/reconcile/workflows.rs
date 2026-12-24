//! Reusable GitHub Actions workflow reference bumping for `cargo rsg sync`.

use std::fs;
use std::path::PathBuf;

use crate::reconcile::{ChangeKind, FileOp, INSTALLED_VERSION, ReconcileError, rel_to_root};
use crate::workspace::WorkspaceInfo;

const WORKFLOW_REF_PREFIX: &str = "juniorsundar/rust-style-guide/.github/workflows/check.yml@v";

/// Plan updates for any reusable `check.yml@v...` workflow references under `.github/workflows/`.
pub(crate) fn plan_workflow_reconcile(ws: &WorkspaceInfo) -> Result<Vec<FileOp>, ReconcileError> {
    let workflows_dir = ws.workspace_root.join(".github").join("workflows");
    if !workflows_dir.is_dir() {
        return Ok(Vec::new());
    }

    let mut entries: Vec<PathBuf> = fs::read_dir(&workflows_dir)
        .map_err(|source| ReconcileError::Io {
            path: workflows_dir.clone(),
            source,
        })?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext == "yml" || ext == "yaml")
        })
        .collect();
    entries.sort();

    let mut ops = Vec::new();
    for path in entries {
        let original = fs::read_to_string(&path).map_err(|source| ReconcileError::Io {
            path: path.clone(),
            source,
        })?;
        let updated = bump_workflow_refs(&original, INSTALLED_VERSION);
        if updated != original {
            ops.push(FileOp {
                rel_path: rel_to_root(&ws.workspace_root, &path),
                abs_path: path,
                kind: ChangeKind::Update,
                reason: format!("bump reusable workflow ref to @v{INSTALLED_VERSION}"),
                content: Some(updated),
            });
        }
    }

    Ok(ops)
}

/// Replace all `juniorsundar/rust-style-guide/.github/workflows/check.yml@v<ver>` refs with `@v<target_version>`.
fn bump_workflow_refs(content: &str, target_version: &str) -> String {
    let mut out = String::with_capacity(content.len());
    let mut remaining = content;

    while let Some((before, after_prefix)) = remaining.split_once(WORKFLOW_REF_PREFIX) {
        out.push_str(before);
        out.push_str(WORKFLOW_REF_PREFIX);
        out.push_str(target_version);

        // Advance past the old version token (alphanumeric, `.`, `-`, `+`).
        let old_len = after_prefix
            .bytes()
            .take_while(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'+'))
            .count();
        remaining = after_prefix.get(old_len..).unwrap_or("");
    }

    out.push_str(remaining);
    out
}
