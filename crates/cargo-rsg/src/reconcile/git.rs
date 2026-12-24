//! Git working-tree dirty check for managed files during `cargo rsg sync`.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Return the subset of `rel_paths` that have uncommitted git changes in `workspace_root`.
///
/// Returns an empty list if `workspace_root` is not inside a git work tree or if `git`
/// is unavailable.
pub(crate) fn find_dirty_paths(workspace_root: &Path, rel_paths: &[PathBuf]) -> Vec<PathBuf> {
    if rel_paths.is_empty() || !is_git_work_tree(workspace_root) {
        return Vec::new();
    }

    let mut cmd = Command::new("git");
    cmd.args(["status", "--porcelain", "--untracked-files=all", "--"])
        .current_dir(workspace_root);
    for rel in rel_paths {
        cmd.arg(rel);
    }

    let Ok(output) = cmd.output() else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut dirty = Vec::new();
    for line in stdout.lines() {
        // Porcelain v1 format: `XY <path>` (or `XY <old> -> <new>`).
        if let Some(path_part) = line.get(3..) {
            let trimmed = path_part.trim().trim_matches('"');
            if !trimmed.is_empty() {
                dirty.push(PathBuf::from(trimmed));
            }
        }
    }
    dirty
}

fn is_git_work_tree(dir: &Path) -> bool {
    let Ok(output) = Command::new("git")
        .args(["rev-parse", "--is-inside-work-tree"])
        .current_dir(dir)
        .output()
    else {
        return false;
    };
    output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == "true"
}
