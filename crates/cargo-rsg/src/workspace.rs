//! Shared Cargo workspace and `rust-style-guide` metadata discovery.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;
use thiserror::Error;

use crate::baselines::{DisallowedMethod, Profile, ProfileError};

/// Errors produced during workspace and metadata discovery.
#[derive(Debug, Error)]
pub enum DiscoveryError {
    /// Failed to spawn `cargo metadata`.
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
    /// Failed to parse `rust-style-guide` metadata table.
    #[error("invalid `rust-style-guide` metadata in {context}: {source}")]
    InvalidMetadata {
        /// Human-readable location (workspace or package name).
        context: String,
        /// Underlying JSON deserialization error.
        #[source]
        source: serde_json::Error,
    },
    /// A package declared an unknown or reserved Domain Profile.
    #[error("invalid profile in crate `{crate_name}`: {source}")]
    InvalidProfile {
        /// Name of the crate with the invalid profile declaration.
        crate_name: String,
        /// Underlying profile validation error.
        #[source]
        source: ProfileError,
    },
}

/// Normalized representation of either a single-crate repo or a multi-crate Cargo workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceInfo {
    /// Canonical workspace root directory reported by Cargo.
    pub workspace_root: PathBuf,
    /// True when the repository is a single-crate package without a `[workspace]` table.
    pub is_single_crate: bool,
    /// Normalized `rust-style-guide` workspace-level metadata.
    pub metadata: WorkspaceMetadata,
    /// Workspace member crates discovered from Cargo metadata.
    pub members: Vec<MemberCrate>,
}

/// Workspace-level `[workspace.metadata.rust-style-guide]` (or single-crate `[package.metadata.rust-style-guide]`) settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct WorkspaceMetadata {
    /// Pinned `rust-style-guide` / `cargo-rsg` SemVer version.
    pub version: Option<String>,
    /// Legacy crates temporarily exempt from Universal Core checks during ratcheting.
    pub exempt_crates: Vec<ExemptCrate>,
    /// Workspace-relative paths to generated code exempt from style checks.
    pub generated_paths: Vec<String>,
    /// Dependency names allowed to omit `default-features = false`.
    pub allow_default_features: Vec<String>,
    /// Test names allowed to carry `#[ignore]`.
    pub allow_ignored_tests: Vec<String>,
    /// Audited file paths permitted to use `dyn` trait objects despite `ast.no-dyn-trait`.
    pub allow_dyn_trait: Vec<AllowDynTrait>,
    /// Project-local additive Clippy overrides.
    pub clippy: ClippyMetadataOverrides,
    /// Additional declarative `cargo clippy` passes run in Stage 3 (full check and `--ci`).
    #[serde(deserialize_with = "deserialize_clippy_checks")]
    pub clippy_checks: Vec<ClippyCheck>,
}

/// A declarative `cargo clippy` check entry configured in `rust-style-guide` metadata.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case", default, deny_unknown_fields)]
pub struct ClippyCheck {
    /// Optional workspace member package name; omitted means workspace-wide.
    pub package: Option<String>,
    /// Whether to pass `--all-targets` (defaults to `true`).
    pub all_targets: bool,
    /// Whether to pass `--no-default-features` (defaults to `false`).
    pub no_default_features: bool,
    /// Whether to pass `--all-features` (defaults to `false`).
    pub all_features: bool,
    /// Explicit Cargo features to enable via `--features` (defaults to empty).
    pub features: Vec<String>,
}

impl Default for ClippyCheck {
    fn default() -> Self {
        Self {
            package: None,
            all_targets: true,
            no_default_features: false,
            all_features: false,
            features: Vec::new(),
        }
    }
}

impl ClippyCheck {
    /// True when the entry combines mutually contradictory Cargo feature flags.
    pub fn has_contradictory_features(&self) -> bool {
        self.all_features && (self.no_default_features || !self.features.is_empty())
    }
}

fn deserialize_clippy_checks<'de, D>(deserializer: D) -> Result<Vec<ClippyCheck>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = Vec::<serde_json::Value>::deserialize(deserializer)?;
    let mut checks = Vec::with_capacity(raw.len());
    for (idx, item) in raw.into_iter().enumerate() {
        let check = serde_json::from_value::<ClippyCheck>(item).map_err(|err| {
            serde::de::Error::custom(format!("`clippy-checks[{}]`: {err}", idx + 1))
        })?;
        checks.push(check);
    }
    Ok(checks)
}

/// A ratcheting exemption entry for a legacy workspace member.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ExemptCrate {
    /// Cargo package name of the exempt crate.
    pub name: String,
    /// Required justification for the exemption.
    pub reason: String,
}

/// An audited `ast.no-dyn-trait` exception entry in workspace metadata.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AllowDynTrait {
    /// Workspace-relative file or directory path permitted to use `dyn` trait objects.
    pub path: String,
    /// Required justification for the exception.
    pub reason: String,
}

/// Project-local additive Clippy overrides propagated to root and merged crate-local `clippy.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct ClippyMetadataOverrides {
    /// Additional disallowed methods.
    pub disallowed_methods: Vec<DisallowedMethod>,
    /// Additional disallowed placeholder names.
    pub disallowed_names: Vec<String>,
}

/// Normalized metadata for a single workspace member crate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberCrate {
    /// Cargo package name.
    pub name: String,
    /// Path to the member's `Cargo.toml`.
    pub manifest_path: PathBuf,
    /// Directory containing the member's `Cargo.toml`.
    pub root_dir: PathBuf,
    /// Rust edition declared by the package (e.g. `"2024"`).
    pub edition: String,
    /// Validated, deduplicated active Domain Profiles for this crate.
    pub profiles: Vec<Profile>,
    /// Build targets belonging to this crate.
    pub targets: Vec<CrateTarget>,
    /// True when this crate is listed in `exempt-crates`.
    pub is_exempt: bool,
}

impl MemberCrate {
    /// True when this crate declares any library target (including `proc-macro`).
    pub(crate) fn has_lib_target(&self) -> bool {
        self.targets.iter().any(|target| {
            target.kinds.iter().any(|kind| {
                matches!(
                    kind.as_str(),
                    "lib" | "rlib" | "dylib" | "cdylib" | "staticlib" | "proc-macro"
                )
            })
        })
    }
}

/// A Cargo build target belonging to a member crate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrateTarget {
    /// Target name.
    pub name: String,
    /// Cargo target kinds (e.g. `"lib"`, `"bin"`, `"test"`).
    pub kinds: Vec<String>,
    /// Path to the target's root source file.
    pub src_path: PathBuf,
}

#[derive(Debug, Deserialize)]
struct RawCargoMetadata {
    workspace_root: PathBuf,
    workspace_members: Vec<String>,
    #[serde(default, rename = "metadata")]
    workspace_metadata: Option<serde_json::Value>,
    packages: Vec<RawPackage>,
}

#[derive(Debug, Deserialize)]
struct RawPackage {
    id: String,
    name: String,
    manifest_path: PathBuf,
    edition: String,
    #[serde(default)]
    metadata: Option<serde_json::Value>,
    targets: Vec<RawTarget>,
}

#[derive(Debug, Deserialize)]
struct RawTarget {
    name: String,
    kind: Vec<String>,
    src_path: PathBuf,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
struct RawPackageRsgMetadata {
    profiles: Vec<String>,
}

/// Discover workspace and `rust-style-guide` metadata starting from `manifest_or_dir`.
///
/// If `manifest_or_dir` is a directory, Cargo resolves `Cargo.toml` in that directory.
/// If it is a file path, it is passed directly to `cargo metadata --manifest-path`.
pub fn discover_workspace(manifest_or_dir: &Path) -> Result<WorkspaceInfo, DiscoveryError> {
    let mut cmd = Command::new("cargo");
    cmd.args(["metadata", "--format-version", "1", "--no-deps"]);

    if manifest_or_dir.is_file() {
        cmd.arg("--manifest-path").arg(manifest_or_dir);
    } else {
        cmd.current_dir(manifest_or_dir);
    }

    let output = cmd.output().map_err(DiscoveryError::CargoSpawn)?;
    if !output.status.success() {
        return Err(DiscoveryError::CargoFailed {
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        });
    }

    let raw: RawCargoMetadata = serde_json::from_slice(&output.stdout)?;
    normalize_metadata(raw)
}

fn normalize_metadata(raw: RawCargoMetadata) -> Result<WorkspaceInfo, DiscoveryError> {
    let member_ids: HashSet<&str> = raw.workspace_members.iter().map(String::as_str).collect();
    let member_packages: Vec<&RawPackage> = raw
        .packages
        .iter()
        .filter(|pkg| member_ids.contains(pkg.id.as_str()))
        .collect();

    let is_single_crate = member_packages.len() == 1
        && member_packages[0].manifest_path.parent() == Some(raw.workspace_root.as_path());

    let workspace_rsg = extract_rsg_table(raw.workspace_metadata.as_ref());
    let metadata = if let Some(table) = workspace_rsg {
        serde_json::from_value::<WorkspaceMetadata>(table.clone()).map_err(|source| {
            DiscoveryError::InvalidMetadata {
                context: "workspace".to_owned(),
                source,
            }
        })?
    } else if is_single_crate {
        if let Some(table) = extract_rsg_table(member_packages[0].metadata.as_ref()) {
            serde_json::from_value::<WorkspaceMetadata>(table.clone()).map_err(|source| {
                DiscoveryError::InvalidMetadata {
                    context: member_packages[0].name.clone(),
                    source,
                }
            })?
        } else {
            WorkspaceMetadata::default()
        }
    } else {
        WorkspaceMetadata::default()
    };

    let exempt_names: HashSet<&str> = metadata
        .exempt_crates
        .iter()
        .map(|entry| entry.name.as_str())
        .collect();

    let mut members = Vec::with_capacity(member_packages.len());
    for pkg in member_packages {
        let profiles = parse_package_profiles(pkg)?;
        let root_dir = pkg
            .manifest_path
            .parent()
            .map_or_else(|| raw.workspace_root.clone(), Path::to_path_buf);
        let targets = pkg
            .targets
            .iter()
            .map(|target| CrateTarget {
                name: target.name.clone(),
                kinds: target.kind.clone(),
                src_path: target.src_path.clone(),
            })
            .collect();

        members.push(MemberCrate {
            is_exempt: exempt_names.contains(pkg.name.as_str()),
            name: pkg.name.clone(),
            manifest_path: pkg.manifest_path.clone(),
            root_dir,
            edition: pkg.edition.clone(),
            profiles,
            targets,
        });
    }

    members.sort_by(|left, right| left.name.cmp(&right.name));

    Ok(WorkspaceInfo {
        workspace_root: raw.workspace_root,
        is_single_crate,
        metadata,
        members,
    })
}

fn extract_rsg_table(metadata: Option<&serde_json::Value>) -> Option<&serde_json::Value> {
    metadata.and_then(|value| value.get("rust-style-guide"))
}

fn parse_package_profiles(pkg: &RawPackage) -> Result<Vec<Profile>, DiscoveryError> {
    let Some(table) = extract_rsg_table(pkg.metadata.as_ref()) else {
        return Ok(Vec::new());
    };

    let raw_meta: RawPackageRsgMetadata =
        serde_json::from_value(table.clone()).map_err(|source| {
            DiscoveryError::InvalidMetadata {
                context: pkg.name.clone(),
                source,
            }
        })?;

    let mut parsed = BTreeSet::new();
    for name in raw_meta.profiles {
        let profile = Profile::parse(&name).map_err(|source| DiscoveryError::InvalidProfile {
            crate_name: pkg.name.clone(),
            source,
        })?;
        parsed.insert(profile);
    }

    Ok(parsed.into_iter().collect())
}

/// Build an advisory note when any exempt workspace member inherits `[lints] workspace = true`.
pub(crate) fn exempt_workspace_lints_advisory(
    ws: &WorkspaceInfo,
) -> Result<Option<String>, (PathBuf, std::io::Error)> {
    if ws.is_single_crate {
        return Ok(None);
    }

    let mut inheriting = Vec::new();
    for member in &ws.members {
        if !member.is_exempt {
            continue;
        }
        let content = std::fs::read_to_string(&member.manifest_path)
            .map_err(|err| (member.manifest_path.clone(), err))?;
        let inherits = content
            .parse::<toml::Value>()
            .ok()
            .and_then(|val| val.get("lints")?.get("workspace")?.as_bool())
            == Some(true);
        if inherits {
            inheriting.push(member.name.as_str());
        }
    }

    if inheriting.is_empty() {
        return Ok(None);
    }

    Ok(Some(format!(
        "exempt crate(s) inheriting `[lints] workspace = true` ({}): workspace rustc deny lints still compile-check on these crates; temporarily removing `[lints] workspace = true` is safe because `cargo rsg sync` restores it when un-exempted",
        inheriting.join(", ")
    )))
}
