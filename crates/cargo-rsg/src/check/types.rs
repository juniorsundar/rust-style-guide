//! Public data structures and error types for `cargo rsg check`.

use std::path::PathBuf;

use serde::Serialize;
use thiserror::Error;

use crate::baselines::BaselineError;
use crate::workspace::DiscoveryError;

/// Output format for `cargo rsg check`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OutputFormat {
    /// Human-readable terminal diagnostics.
    #[default]
    Human,
    /// Stable machine-readable JSON output.
    Json,
}

/// Options controlling `cargo rsg check` execution.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckOptions {
    /// Desired diagnostic output format.
    pub format: OutputFormat,
    /// Optional git ref used to report touched workspace crates.
    pub diff_base: Option<String>,
    /// Stop at the first failing verification stage.
    pub fail_fast: bool,
    /// Skip docs, tests, `clippy-checks`, and feature-matrix passes, and warn that the run is not final.
    pub quick: bool,
    /// Enable `--locked` builds and optional CI ecosystem tools.
    pub ci: bool,
}

/// Outcome of an individual verification stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum StageStatus {
    /// Stage completed with zero errors.
    Passed,
    /// Stage failed with one or more errors.
    Failed,
    /// Stage was skipped due to mode flags, fail-fast, or compile failure.
    Skipped,
    /// Advisory check completed with informational output.
    Advisory,
}

/// Summary of one verification stage executed by `cargo rsg check`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StageResult {
    /// Stage number in pipeline order.
    pub stage: u8,
    /// Stable stage identifier.
    pub name: String,
    /// Outcome of the stage.
    pub status: StageStatus,
    /// Optional detail message for the stage outcome.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Severity level of a `cargo rsg check` diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// Hard guardrail failure that causes `cargo rsg check` to exit non-zero.
    Error,
}

/// A single guardrail diagnostic emitted by `cargo rsg check`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Diagnostic {
    /// Stable machine-readable rule identifier (e.g. `config.version-mismatch`).
    pub rule: String,
    /// Diagnostic severity.
    pub severity: Severity,
    /// Workspace-relative file path associated with the diagnostic, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    /// 1-based line number within `path`, if applicable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    /// Crate name associated with the diagnostic, if applicable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crate_name: Option<String>,
    /// Human-readable explanation of the violation.
    pub message: String,
    /// Actionable remediation hint, if available.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
}

/// Transparent report entry for a crate exempted via `exempt-crates`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExemptCrateReport {
    /// Cargo package name of the exempt crate.
    pub name: String,
    /// Documented ratcheting reason from workspace metadata.
    pub reason: String,
}

/// Transparent report entry for an audited `allow-dyn-trait` exception.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct AllowDynTraitReport {
    /// Workspace-relative path exempted from `ast.no-dyn-trait`.
    pub path: String,
    /// Documented justification from workspace metadata.
    pub reason: String,
}

/// Attribute kind for a recorded lint suppression.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SuppressionKind {
    /// `#[expect(...)]` or `#![expect(...)]`.
    Expect,
    /// `#[allow(...)]` or `#![allow(...)]`.
    Allow,
}

/// Single recorded `#[expect]` or `#[allow]` suppression for the audit summary.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct SuppressionEntry {
    /// Workspace-relative file path containing the attribute.
    pub path: PathBuf,
    /// 1-based line number of the attribute.
    pub line: usize,
    /// Cargo package name owning the file.
    pub crate_name: String,
    /// Whether the attribute is `expect` or `allow`.
    pub kind: SuppressionKind,
    /// Lint names listed in the attribute.
    pub lints: Vec<String>,
    /// Optional `reason = "..."` string from the attribute.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Deterministic Production versus Test suppression audit summary.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SuppressionAudit {
    /// Active suppressions found in production code.
    pub production: Vec<SuppressionEntry>,
    /// Active suppressions found in test, bench, or example code.
    pub test: Vec<SuppressionEntry>,
    /// Audit-only suppressions found in production code of exempt crates.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub exempt_production: Vec<SuppressionEntry>,
    /// Audit-only suppressions found in test, bench, or example code of exempt crates.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub exempt_test: Vec<SuppressionEntry>,
}

/// Non-blocking informational hint for a large Rust source file.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct LargeFileHint {
    /// Workspace-relative file path.
    pub path: PathBuf,
    /// Cargo package name owning the file.
    pub crate_name: String,
    /// Total line count of the file.
    pub lines: usize,
}

/// Non-blocking informational summary of crates touched relative to `--diff-base`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiffSummary {
    /// Git reference passed to `--diff-base`.
    pub base_ref: String,
    /// Sorted, deduplicated workspace member crate names touched by the diff.
    pub touched_crates: Vec<String>,
    /// Total number of changed files reported by git diff.
    pub touched_files: usize,
}

/// Aggregated result of running `cargo rsg check`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckReport {
    /// Canonical workspace root directory.
    pub workspace_root: PathBuf,
    /// True when zero error diagnostics were produced.
    pub passed: bool,
    /// True when the run used `--quick`.
    pub quick: bool,
    /// True when `--ci` mode enabled locked builds and optional tools.
    pub ci: bool,
    /// Ordered stage execution results.
    pub stages: Vec<StageResult>,
    /// Advisory messages from non-blocking optional tools.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub advisory_notes: Vec<String>,
    /// Crates skipped from member-level enforcement due to `exempt-crates`.
    pub exempt_crates: Vec<ExemptCrateReport>,
    /// Audited `allow-dyn-trait` exceptions from workspace metadata.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub allow_dyn_trait: Vec<AllowDynTraitReport>,
    /// Deterministic Production versus Test suppression audit summary.
    pub suppressions: SuppressionAudit,
    /// Non-blocking large-file hints.
    pub large_files: Vec<LargeFileHint>,
    /// Optional touched-crate summary when `--diff-base` is provided.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diff_summary: Option<DiffSummary>,
    /// Ordered list of guardrail diagnostics.
    pub diagnostics: Vec<Diagnostic>,
}

/// Operational errors that prevent `cargo rsg check` from completing.
#[derive(Debug, Error)]
pub enum CheckError {
    /// Workspace discovery failed.
    #[error(transparent)]
    Discovery(#[from] DiscoveryError),
    /// Embedded baseline parsing failed.
    #[error(transparent)]
    Baseline(#[from] BaselineError),
    /// Failed to spawn `cargo metadata` for resolved dependency analysis.
    #[error("failed to invoke `cargo metadata`: {0}")]
    CargoSpawn(#[source] std::io::Error),
    /// `cargo metadata` exited with a non-zero status.
    #[error("`cargo metadata` failed: {stderr}")]
    CargoFailed {
        /// Captured stderr output from Cargo.
        stderr: String,
    },
    /// Failed to parse JSON output from `cargo metadata`.
    #[error("failed to parse `cargo metadata` JSON: {0}")]
    MetadataJson(#[from] serde_json::Error),
    /// Failed to spawn `git diff` for `--diff-base`.
    #[error("failed to invoke `git diff`: {0}")]
    GitSpawn(#[source] std::io::Error),
    /// `git diff` exited with a non-zero status.
    #[error("`git diff` failed: {stderr}")]
    GitFailed {
        /// Captured stderr output from git.
        stderr: String,
    },
    /// Filesystem read failed.
    #[error("I/O error on `{path}`: {source}")]
    Io {
        /// Path that failed.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },
}
