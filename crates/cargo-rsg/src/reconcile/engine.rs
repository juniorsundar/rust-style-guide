//! Core reconciliation orchestration for `cargo rsg init` and `cargo rsg sync`.

use super::{configs, git, manifest, profile_blocks, workflows};

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::baselines::{BaselineError, DENY_TOML, Profile, ProfileError};
use crate::workspace::{
    DiscoveryError, WorkspaceInfo, discover_workspace, exempt_workspace_lints_advisory,
};

/// Installed `cargo-rsg` crate version used as the pinned baseline version.
pub const INSTALLED_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Header banner written at the top of 100%-generated managed config files.
pub const MANAGED_BANNER: &str =
    "# Managed by cargo-rsg. Do not edit manually. Run `cargo rsg sync` to update.";

/// Concise operational pointer snippet printed by `cargo rsg init` for `AGENTS.md`.
pub const AGENT_INSTRUCTIONS_SNIPPET: &str = "\
## Rust Style Guide (`cargo-rsg`)
- Run `cargo rsg contract` before writing Rust code to load active rules and Domain Profiles.
- Run `cargo rsg check` before finishing any change. Use explicit `#[expect(..., reason = \"...\")]` for any lint exception.
- Run `cargo rsg sync` after upgrading `cargo-rsg` or changing crate profiles.";

/// Options controlling `cargo rsg init`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InitOptions {
    /// Domain Profiles to activate (e.g. `library`, `async`).
    pub profiles: Vec<String>,
    /// Seed explicit reason-bearing `exempt-crates` entries for existing members.
    pub ratchet: bool,
    /// Scaffold a consumer-owned starter `deny.toml` if not already present.
    pub with_deny: bool,
}

/// Options controlling `cargo rsg sync`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncOptions {
    /// Compute planned changes without modifying files on disk.
    pub dry_run: bool,
    /// Permit modifying managed files that have uncommitted git changes.
    pub allow_dirty: bool,
}

/// Kind of filesystem mutation planned or applied by reconciliation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    /// Create a new file.
    Create,
    /// Update an existing file in place.
    Update,
    /// Delete a stale managed file.
    Delete,
}

/// Summary of a single planned or applied file change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedChange {
    /// Path relative to the workspace root.
    pub path: PathBuf,
    /// Mutation kind.
    pub kind: ChangeKind,
    /// Human-readable reason for the change.
    pub reason: String,
}

/// Result returned by [`run_init`] and [`run_sync`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReconcileReport {
    /// Deterministic list of planned or applied changes.
    pub changes: Vec<PlannedChange>,
    /// True when executed in `--dry-run` mode without disk writes.
    pub dry_run: bool,
    /// Operational pointer snippet for `AGENTS.md` (populated by `init`).
    pub agent_snippet: Option<String>,
    /// Non-blocking advisory notes emitted during reconciliation.
    pub advisory_notes: Vec<String>,
}

/// Errors produced during `init` or `sync` reconciliation.
#[derive(Debug, Error)]
pub enum ReconcileError {
    /// Workspace or metadata discovery failed.
    #[error(transparent)]
    Discovery(#[from] DiscoveryError),
    /// Embedded baseline parsing failed.
    #[error(transparent)]
    Baseline(#[from] BaselineError),
    /// Invalid or reserved Domain Profile name.
    #[error(transparent)]
    Profile(#[from] ProfileError),
    /// Failed to parse an existing TOML document with `toml_edit`.
    #[error("failed to parse `{path}`: {source}")]
    TomlEdit {
        /// Path to the malformed TOML file.
        path: PathBuf,
        /// Underlying parse error.
        #[source]
        source: toml_edit::TomlError,
    },
    /// Failed to read or write a file on disk.
    #[error("I/O error on `{path}`: {source}")]
    Io {
        /// Path involved in the I/O operation.
        path: PathBuf,
        /// Underlying OS error.
        #[source]
        source: std::io::Error,
    },
    /// One or more managed files have uncommitted git changes and `--allow-dirty` was not set.
    #[error("refusing to modify managed files with uncommitted git changes (pass --allow-dirty to override): {}", format_paths(.paths))]
    DirtyManagedFiles {
        /// Workspace-relative paths of dirty managed files.
        paths: Vec<PathBuf>,
    },
}

/// Internal representation of a file mutation ready to apply.
#[derive(Debug, Clone)]
pub(crate) struct FileOp {
    /// Absolute path on disk.
    pub abs_path: PathBuf,
    /// Path relative to `workspace_root` for reporting and git checks.
    pub rel_path: PathBuf,
    /// Mutation kind.
    pub kind: ChangeKind,
    /// Human-readable rationale.
    pub reason: String,
    /// New file contents (`None` for [`ChangeKind::Delete`]).
    pub content: Option<String>,
}

/// Onboard a fresh or existing repository with `cargo-rsg` metadata and managed configs.
pub fn run_init(
    manifest_or_dir: &Path,
    options: &InitOptions,
) -> Result<ReconcileReport, ReconcileError> {
    let profiles = parse_profiles(&options.profiles)?;
    let initial_ws = discover_workspace(manifest_or_dir)?;

    let ratchet_mode = if options.ratchet {
        manifest::RatchetMode::Enabled
    } else {
        manifest::RatchetMode::Disabled
    };
    let seed_ops = manifest::plan_init_metadata(&initial_ws, &profiles, ratchet_mode)?;
    apply_ops(&seed_ops)?;

    let refreshed_ws = discover_workspace(&initial_ws.workspace_root)?;
    let mut all_ops = plan_sync_ops(&refreshed_ws)?;

    if options.with_deny {
        let deny_abs = refreshed_ws.workspace_root.join("deny.toml");
        if !deny_abs.exists() {
            all_ops.push(FileOp {
                abs_path: deny_abs,
                rel_path: PathBuf::from("deny.toml"),
                kind: ChangeKind::Create,
                reason: "scaffold starter consumer-owned deny.toml".to_owned(),
                content: Some(DENY_TOML.to_owned()),
            });
        }
    }

    apply_ops(&all_ops)?;

    let mut combined_changes = to_planned_changes(&seed_ops);
    for change in to_planned_changes(&all_ops) {
        if !combined_changes.iter().any(|c| c.path == change.path) {
            combined_changes.push(change);
        }
    }

    let mut advisory_notes = Vec::new();
    if let Some(note) = exempt_workspace_lints_advisory(&refreshed_ws)
        .map_err(|(path, source)| ReconcileError::Io { path, source })?
    {
        advisory_notes.push(note);
    }

    Ok(ReconcileReport {
        changes: combined_changes,
        dry_run: false,
        agent_snippet: Some(AGENT_INSTRUCTIONS_SNIPPET.to_owned()),
        advisory_notes,
    })
}

/// Reconcile managed configs, manifests, profile blocks, and workflow refs to the installed version.
pub fn run_sync(
    manifest_or_dir: &Path,
    options: &SyncOptions,
) -> Result<ReconcileReport, ReconcileError> {
    let ws = discover_workspace(manifest_or_dir)?;
    let ops = plan_sync_ops(&ws)?;

    if !options.dry_run && !options.allow_dirty && !ops.is_empty() {
        let target_paths: Vec<PathBuf> = ops.iter().map(|op| op.rel_path.clone()).collect();
        let dirty = git::find_dirty_paths(&ws.workspace_root, &target_paths);
        if !dirty.is_empty() {
            return Err(ReconcileError::DirtyManagedFiles { paths: dirty });
        }
    }

    if !options.dry_run {
        apply_ops(&ops)?;
    }

    let mut advisory_notes = Vec::new();
    if let Some(note) = exempt_workspace_lints_advisory(&ws)
        .map_err(|(path, source)| ReconcileError::Io { path, source })?
    {
        advisory_notes.push(note);
    }

    Ok(ReconcileReport {
        changes: to_planned_changes(&ops),
        dry_run: options.dry_run,
        agent_snippet: None,
        advisory_notes,
    })
}

fn plan_sync_ops(ws: &WorkspaceInfo) -> Result<Vec<FileOp>, ReconcileError> {
    let mut ops = Vec::new();
    ops.extend(manifest::plan_manifest_reconcile(ws)?);
    ops.extend(configs::plan_config_reconcile(ws)?);
    ops.extend(profile_blocks::plan_profile_blocks(ws)?);
    ops.extend(workflows::plan_workflow_reconcile(ws)?);
    Ok(ops)
}

fn parse_profiles(raw: &[String]) -> Result<Vec<Profile>, ProfileError> {
    let mut set = BTreeSet::new();
    for name in raw {
        set.insert(Profile::parse(name)?);
    }
    Ok(set.into_iter().collect())
}

fn apply_ops(ops: &[FileOp]) -> Result<(), ReconcileError> {
    for op in ops {
        match op.kind {
            ChangeKind::Create | ChangeKind::Update => {
                if let Some(parent) = op.abs_path.parent() {
                    fs::create_dir_all(parent).map_err(|source| ReconcileError::Io {
                        path: parent.to_path_buf(),
                        source,
                    })?;
                }
                if let Some(content) = &op.content {
                    fs::write(&op.abs_path, content).map_err(|source| ReconcileError::Io {
                        path: op.abs_path.clone(),
                        source,
                    })?;
                }
            }
            ChangeKind::Delete => {
                if op.abs_path.exists() {
                    fs::remove_file(&op.abs_path).map_err(|source| ReconcileError::Io {
                        path: op.abs_path.clone(),
                        source,
                    })?;
                }
            }
        }
    }
    Ok(())
}

fn to_planned_changes(ops: &[FileOp]) -> Vec<PlannedChange> {
    ops.iter()
        .map(|op| PlannedChange {
            path: op.rel_path.clone(),
            kind: op.kind,
            reason: op.reason.clone(),
        })
        .collect()
}

fn format_paths(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

/// Compute a workspace-relative path, falling back to the original path if outside root.
pub(crate) fn rel_to_root(workspace_root: &Path, abs_path: &Path) -> PathBuf {
    abs_path
        .strip_prefix(workspace_root)
        .map_or_else(|_| abs_path.to_path_buf(), Path::to_path_buf)
}
