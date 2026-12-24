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

/// Aggregated result of running `cargo rsg check`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckReport {
    /// Canonical workspace root directory.
    pub workspace_root: PathBuf,
    /// True when zero error diagnostics were produced.
    pub passed: bool,
    /// Crates skipped from member-level enforcement due to `exempt-crates`.
    pub exempt_crates: Vec<ExemptCrateReport>,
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
