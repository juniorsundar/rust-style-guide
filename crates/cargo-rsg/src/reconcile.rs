//! Configuration reconciliation for `cargo rsg init` and `cargo rsg sync`.

mod configs;
mod engine;
mod git;
mod manifest;
mod profile_blocks;
mod workflows;

pub use engine::{
    AGENT_INSTRUCTIONS_SNIPPET, ChangeKind, INSTALLED_VERSION, InitOptions, MANAGED_BANNER,
    PlannedChange, ReconcileError, ReconcileReport, SyncOptions, run_init, run_sync,
};
pub(crate) use engine::{FileOp, rel_to_root};
