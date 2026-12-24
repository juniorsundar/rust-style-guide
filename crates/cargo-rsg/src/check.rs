//! Configuration, profile, and manifest guardrail verification for `cargo rsg check`.

mod config;
mod engine;
mod manifest;
mod profiles;
mod types;

pub use engine::run_check;
pub use types::{
    CheckError, CheckOptions, CheckReport, Diagnostic, ExemptCrateReport, OutputFormat, Severity,
};
