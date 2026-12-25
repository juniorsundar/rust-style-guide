//! Offline rendering and workspace filtering for `cargo rsg contract`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use thiserror::Error;

use crate::baselines::{Profile, ProfileError};
use crate::contract::parse::{AGENT_CONTRACT_MD, ContractParseError, parse_contract};
use crate::workspace::{DiscoveryError, WorkspaceInfo, discover_workspace};

/// Options controlling `cargo rsg contract` output.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContractOptions {
    /// Filter strictly to a single workspace member crate's profiles (`-p <crate>`).
    pub package: Option<String>,
    /// Explicit repeatable profile overrides (`--profile <p>`).
    pub profiles: Vec<String>,
    /// Render Universal Core plus every profile, used or not (`--all`).
    pub all: bool,
}

/// Errors produced when rendering the offline contract.
#[derive(Debug, Error)]
pub enum ContractError {
    /// Failed to parse the embedded `agent-contract.md`.
    #[error("embedded contract is malformed: {0}")]
    Parse(#[from] ContractParseError),
    /// An explicit `--profile` flag named an unknown or reserved profile.
    #[error("invalid `--profile` flag: {0}")]
    InvalidProfile(#[from] ProfileError),
    /// Workspace discovery failed when `-p <crate>` required a workspace.
    #[error("failed to discover Cargo workspace for `-p {package}`: {source}")]
    WorkspaceRequired {
        /// Requested crate name.
        package: String,
        /// Underlying Cargo discovery error.
        #[source]
        source: DiscoveryError,
    },
    /// The crate named by `-p <crate>` was not found in the workspace.
    #[error("package `{package}` not found in workspace (members: {members})")]
    UnknownPackage {
        /// Requested crate name.
        package: String,
        /// Comma-separated list of workspace members.
        members: String,
    },
}

/// Render the offline contract for `target` (workspace directory or `Cargo.toml`).
pub fn render_contract(target: &Path, options: &ContractOptions) -> Result<String, ContractError> {
    let parsed = parse_contract(AGENT_CONTRACT_MD)?;

    let explicit_profiles = parse_explicit_profiles(&options.profiles)?;
    let workspace = match discover_workspace(target) {
        Ok(ws) => Some(ws),
        Err(err) => {
            if let Some(package) = &options.package {
                return Err(ContractError::WorkspaceRequired {
                    package: package.clone(),
                    source: err,
                });
            }
            None
        }
    };

    let initialized_workspace = workspace.as_ref().filter(|ws| is_initialized_workspace(ws));

    let (selected_profiles, used_fallback) = resolve_profiles(
        options,
        &explicit_profiles,
        workspace.as_ref(),
        initialized_workspace,
    )?;

    let version = initialized_workspace
        .and_then(|ws| ws.metadata.version.as_deref())
        .unwrap_or(env!("CARGO_PKG_VERSION"));

    let exempt_names: Vec<&str> = initialized_workspace.map_or_default(|ws| {
        ws.metadata
            .exempt_crates
            .iter()
            .map(|entry| entry.name.as_str())
            .collect()
    });

    let mut out = String::new();
    out.push_str(&format_header(version, &selected_profiles, &exempt_names));
    out.push_str("\n\n");

    for line in &parsed.core_lines {
        out.push_str(&strip_relative_markdown_links(line));
        out.push('\n');
    }

    for (profile, crates) in &selected_profiles {
        if let Some(lines) = parsed.profiles.get(profile) {
            out.push('\n');
            for (index, line) in lines.iter().enumerate() {
                let stripped = strip_relative_markdown_links(line);
                if index == 0 && stripped.starts_with("## ") && !crates.is_empty() {
                    out.push_str(&stripped);
                    out.push_str(" (crates: ");
                    out.push_str(&crates.join(", "));
                    out.push(')');
                } else {
                    out.push_str(&stripped);
                }
                out.push('\n');
            }
        }
    }

    if used_fallback {
        out.push_str(
            "\nRunning outside an initialized repository, showing Universal Core only. Use --profile <name> or --all to include Domain Profiles.\n",
        );
    }

    Ok(out)
}

/// Strip relative Markdown link targets `[label](relative/path.md)` to plain `label`.
///
/// External URLs (`http://`, `https://`, `mailto:`) are preserved intact.
pub fn strip_relative_markdown_links(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut rest = input;

    while !rest.is_empty() {
        if let Some((label, target, after_link)) = parse_markdown_link(rest)
            && is_relative_target(target)
        {
            output.push_str(label);
            rest = after_link;
            continue;
        }

        let mut chars = rest.chars();
        if let Some(ch) = chars.next() {
            output.push(ch);
            rest = chars.as_str();
        } else {
            break;
        }
    }

    output
}

fn parse_markdown_link(input: &str) -> Option<(&str, &str, &str)> {
    let after_open = input.strip_prefix('[')?;
    let (label, after_bracket) = after_open.split_once(']')?;
    let after_paren = after_bracket.strip_prefix('(')?;
    let (target, after_link) = after_paren.split_once(')')?;
    Some((label, target, after_link))
}

fn is_relative_target(target: &str) -> bool {
    let trimmed = target.trim();
    !trimmed.is_empty()
        && !trimmed.starts_with("http://")
        && !trimmed.starts_with("https://")
        && !trimmed.starts_with("mailto:")
}

fn parse_explicit_profiles(raw: &[String]) -> Result<Vec<Profile>, ContractError> {
    let mut set = BTreeSet::new();
    for name in raw {
        set.insert(Profile::parse(name)?);
    }
    Ok(set.into_iter().collect())
}

fn is_initialized_workspace(ws: &WorkspaceInfo) -> bool {
    ws.metadata.version.is_some()
        || !ws.metadata.exempt_crates.is_empty()
        || ws.members.iter().any(|member| !member.profiles.is_empty())
}

fn resolve_profiles(
    options: &ContractOptions,
    explicit_profiles: &[Profile],
    workspace: Option<&WorkspaceInfo>,
    initialized_workspace: Option<&WorkspaceInfo>,
) -> Result<(BTreeMap<Profile, Vec<String>>, bool), ContractError> {
    if options.all {
        let mut map = BTreeMap::new();
        map.insert(Profile::Library, Vec::new());
        map.insert(Profile::Async, Vec::new());
        return Ok((map, false));
    }

    if !explicit_profiles.is_empty() {
        let mut map = BTreeMap::new();
        for &profile in explicit_profiles {
            map.insert(profile, Vec::new());
        }
        return Ok((map, false));
    }

    if let Some(package_name) = &options.package {
        let Some(ws) = workspace else {
            return Ok((BTreeMap::new(), true));
        };
        let Some(member) = ws
            .members
            .iter()
            .find(|member| member.name == *package_name)
        else {
            let members = ws
                .members
                .iter()
                .map(|member| member.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            return Err(ContractError::UnknownPackage {
                package: package_name.clone(),
                members,
            });
        };

        let mut map = BTreeMap::new();
        for &profile in &member.profiles {
            map.insert(profile, vec![member.name.clone()]);
        }
        return Ok((map, false));
    }

    let Some(ws) = initialized_workspace else {
        return Ok((BTreeMap::new(), true));
    };

    let mut map: BTreeMap<Profile, Vec<String>> = BTreeMap::new();
    for member in &ws.members {
        if member.is_exempt {
            continue;
        }
        for &profile in &member.profiles {
            map.entry(profile).or_default().push(member.name.clone());
        }
    }

    Ok((map, false))
}

fn format_header(
    version: &str,
    selected_profiles: &BTreeMap<Profile, Vec<String>>,
    exempt_crates: &[&str],
) -> String {
    let profiles_str = if selected_profiles.is_empty() {
        "core-only".to_owned()
    } else {
        selected_profiles
            .keys()
            .map(|profile| profile.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };

    let mut header = format!("rust-style-guide v{version} | profiles: {profiles_str}");
    if !exempt_crates.is_empty() {
        header.push_str(" | exempt-crates: ");
        header.push_str(&exempt_crates.join(", "));
    }
    header
}
