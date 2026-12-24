//! Non-blocking `--diff-base` touched-crate reporting for `cargo rsg check`.

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use crate::check::types::{CheckError, DiffSummary};
use crate::workspace::WorkspaceInfo;

/// Compute the workspace crates touched relative to `base_ref` using `git diff --name-only`.
pub(crate) fn compute_diff_summary(
    ws: &WorkspaceInfo,
    base_ref: &str,
) -> Result<DiffSummary, CheckError> {
    let output = Command::new("git")
        .args(["diff", "--name-only", base_ref])
        .current_dir(&ws.workspace_root)
        .output()
        .map_err(CheckError::GitSpawn)?;

    if !output.status.success() {
        return Err(CheckError::GitFailed {
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        });
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut touched_files = 0usize;
    let mut touched_crates = BTreeSet::new();

    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        touched_files += 1;
        let abs_path = ws.workspace_root.join(Path::new(trimmed));
        for member in &ws.members {
            if abs_path.starts_with(&member.root_dir) {
                touched_crates.insert(member.name.clone());
            }
        }
    }

    Ok(DiffSummary {
        base_ref: base_ref.to_owned(),
        touched_crates: touched_crates.into_iter().collect(),
        touched_files,
    })
}
