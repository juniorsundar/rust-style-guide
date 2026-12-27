//! Runs every configuration-integrity check for `cargo rsg check`.

use std::fs;
use std::path::Path;

use super::clippy::check_root_clippy;
use super::lints::{check_member_lint_inheritance, check_root_lints};
use super::metadata::{check_allow_dyn_trait, check_clippy_checks};
use super::rustfmt::check_rustfmt;
use super::toolchain::check_toolchain;
use super::version::{check_version_parity, check_workflow_tags};
use crate::check::types::{CheckError, Diagnostic};
use crate::workspace::WorkspaceInfo;

/// Run all workspace-level configuration-integrity checks.
pub(crate) fn check_configs(
    ws: &WorkspaceInfo,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), CheckError> {
    check_version_parity(ws, diagnostics);
    check_workflow_tags(ws, diagnostics)?;
    check_toolchain(ws, diagnostics)?;
    check_root_lints(ws, diagnostics)?;
    check_member_lint_inheritance(ws, diagnostics)?;
    check_rustfmt(ws, diagnostics)?;
    check_root_clippy(ws, diagnostics)?;
    check_clippy_checks(ws, diagnostics);
    check_allow_dyn_trait(ws, diagnostics);
    Ok(())
}

pub(super) fn read_text(path: &Path) -> Result<String, CheckError> {
    fs::read_to_string(path).map_err(|source| CheckError::Io {
        path: path.to_path_buf(),
        source,
    })
}
