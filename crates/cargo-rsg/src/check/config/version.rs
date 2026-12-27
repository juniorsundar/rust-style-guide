//! Version pin and reusable-workflow tag checks.

use std::fs;
use std::path::PathBuf;

use super::driver::read_text;
use crate::check::types::{CheckError, Diagnostic, Severity};
use crate::reconcile::{INSTALLED_VERSION, rel_to_root};
use crate::workspace::WorkspaceInfo;

const WORKFLOW_CALLER_PREFIX: &str = "juniorsundar/rust-style-guide/.github/workflows/check.yml@";

pub(super) fn check_version_parity(ws: &WorkspaceInfo, diagnostics: &mut Vec<Diagnostic>) {
    let manifest_rel = PathBuf::from("Cargo.toml");
    match ws.metadata.version.as_deref() {
        Some(pinned) if pinned == INSTALLED_VERSION => {}
        Some(pinned) => diagnostics.push(Diagnostic {
            rule: "config.version-mismatch".to_owned(),
            severity: Severity::Error,
            path: Some(manifest_rel),
            line: None,
            crate_name: None,
            message: format!(
                "pinned rust-style-guide version `{pinned}` does not match installed cargo-rsg `{INSTALLED_VERSION}`"
            ),
            help: Some("run `cargo rsg sync` or install the matching cargo-rsg version".to_owned()),
        }),
        None => diagnostics.push(Diagnostic {
            rule: "config.version-missing".to_owned(),
            severity: Severity::Error,
            path: Some(manifest_rel),
            line: None,
            crate_name: None,
            message: "missing pinned `rust-style-guide.version` in Cargo.toml metadata".to_owned(),
            help: Some("run `cargo rsg init` or `cargo rsg sync` to pin the version".to_owned()),
        }),
    }
}

pub(super) fn check_workflow_tags(
    ws: &WorkspaceInfo,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), CheckError> {
    let workflows_dir = ws.workspace_root.join(".github").join("workflows");
    if !workflows_dir.is_dir() {
        return Ok(());
    }

    let mut files: Vec<PathBuf> = fs::read_dir(&workflows_dir)
        .map_err(|source| CheckError::Io {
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
    files.sort();

    let expected_tag = format!("v{INSTALLED_VERSION}");
    for path in files {
        let content = read_text(&path)?;
        let rel = rel_to_root(&ws.workspace_root, &path);
        for (idx, line) in content.lines().enumerate() {
            if let Some((_, after)) = line.split_once(WORKFLOW_CALLER_PREFIX) {
                let found_tag: String = after
                    .chars()
                    .take_while(|ch| !ch.is_whitespace() && *ch != '#' && *ch != '"' && *ch != '\'')
                    .collect();
                if found_tag != expected_tag {
                    diagnostics.push(Diagnostic {
                        rule: "config.workflow-tag-mismatch".to_owned(),
                        severity: Severity::Error,
                        path: Some(rel.clone()),
                        line: Some(idx + 1),
                        crate_name: None,
                        message: format!(
                            "reusable workflow tag `@{found_tag}` does not match expected `@{expected_tag}`"
                        ),
                        help: Some("run `cargo rsg sync` to update reusable workflow tags".to_owned()),
                    });
                }
            }
        }
    }

    Ok(())
}
