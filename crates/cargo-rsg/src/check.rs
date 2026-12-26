//! Configuration, profile, manifest, source-tree, and AST guardrail verification for `cargo rsg check`.

mod ast;
mod config;
mod deny;
mod diff;
mod engine;
mod manifest;
mod modules;
mod pipeline;
mod profiles;
mod source;
mod summary;
mod types;

pub use engine::run_check;
pub use types::{
    AllowDynTraitReport, CheckError, CheckOptions, CheckReport, Diagnostic, DiffSummary,
    ExemptCrateReport, LargeFileHint, OutputFormat, Severity, StageResult, StageStatus,
    SuppressionAudit, SuppressionEntry, SuppressionKind,
};
