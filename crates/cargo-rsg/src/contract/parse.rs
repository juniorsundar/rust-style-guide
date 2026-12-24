//! Delimiter-based parser for the single-source embedded `agent-contract.md`.

use std::collections::BTreeMap;

use thiserror::Error;

use crate::baselines::{Profile, ProfileError};

/// Single-source root `agent-contract.md` embedded at compile time.
pub const AGENT_CONTRACT_MD: &str = include_str!("../../../../agent-contract.md");

const REPO_ONLY_BEGIN: &str = "<!-- rsg:repo-only:begin -->";
const REPO_ONLY_END: &str = "<!-- rsg:repo-only:end -->";
const PROFILE_PREFIX: &str = "<!-- rsg:profile:";
const BEGIN_SUFFIX: &str = ":begin -->";
const END_SUFFIX: &str = ":end -->";

/// Errors produced when parsing `agent-contract.md` delimiter blocks.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ContractParseError {
    /// A delimiter block was opened while another block was still open.
    #[error("nested delimiter `{marker}` on line {line} while inside `{active}`")]
    NestedBlock {
        /// Marker encountered.
        marker: String,
        /// Currently open block name.
        active: String,
        /// 1-based line number.
        line: usize,
    },
    /// A closing delimiter did not match the currently open block.
    #[error("unexpected closing delimiter `{marker}` on line {line}")]
    UnexpectedEnd {
        /// Marker encountered.
        marker: String,
        /// 1-based line number.
        line: usize,
    },
    /// A delimiter block was opened but never closed before end-of-file.
    #[error("unclosed delimiter block `{active}`")]
    UnclosedBlock {
        /// Name of the unclosed block.
        active: String,
    },
    /// A profile delimiter referenced an unknown or reserved profile name.
    #[error("invalid profile in delimiter on line {line}: {source}")]
    InvalidProfile {
        /// 1-based line number.
        line: usize,
        /// Underlying profile validation error.
        #[source]
        source: ProfileError,
    },
    /// The same profile block appeared more than once.
    #[error("duplicate profile block `{profile}` on line {line}")]
    DuplicateProfile {
        /// Duplicate profile name.
        profile: &'static str,
        /// 1-based line number.
        line: usize,
    },
}

/// Parsed structure of `agent-contract.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedContract {
    /// Lines belonging to Universal Core (excluding repo-only and profile blocks).
    pub core_lines: Vec<String>,
    /// Per-profile delta lines keyed by `Profile`.
    pub profiles: BTreeMap<Profile, Vec<String>>,
    /// Number of `rsg:repo-only` blocks stripped during parsing.
    pub repo_only_blocks: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveBlock {
    RepoOnly,
    Profile(Profile),
}

impl ActiveBlock {
    fn label(self) -> &'static str {
        match self {
            Self::RepoOnly => "repo-only",
            Self::Profile(profile) => profile.as_str(),
        }
    }
}

/// Parse `agent-contract.md` into Universal Core and per-profile sections.
pub fn parse_contract(source: &str) -> Result<ParsedContract, ContractParseError> {
    let mut core_lines = Vec::new();
    let mut profiles: BTreeMap<Profile, Vec<String>> = BTreeMap::new();
    let mut repo_only_blocks = 0usize;
    let mut active: Option<ActiveBlock> = None;

    for (index, raw_line) in source.lines().enumerate() {
        let line_no = index + 1;
        let trimmed = raw_line.trim();

        if handle_marker(
            trimmed,
            line_no,
            &mut active,
            &mut profiles,
            &mut repo_only_blocks,
        )? {
            continue;
        }

        match active {
            None => core_lines.push(raw_line.to_owned()),
            Some(ActiveBlock::RepoOnly) => {}
            Some(ActiveBlock::Profile(profile)) => {
                if let Some(lines) = profiles.get_mut(&profile) {
                    lines.push(raw_line.to_owned());
                }
            }
        }
    }

    if let Some(current) = active {
        return Err(ContractParseError::UnclosedBlock {
            active: current.label().to_owned(),
        });
    }

    Ok(ParsedContract {
        core_lines: normalize_blank_lines(core_lines),
        profiles: profiles
            .into_iter()
            .map(|(profile, lines)| (profile, normalize_blank_lines(lines)))
            .collect(),
        repo_only_blocks,
    })
}

fn handle_marker(
    trimmed: &str,
    line_no: usize,
    active: &mut Option<ActiveBlock>,
    profiles: &mut BTreeMap<Profile, Vec<String>>,
    repo_only_blocks: &mut usize,
) -> Result<bool, ContractParseError> {
    if trimmed == REPO_ONLY_BEGIN {
        ensure_no_active_block(*active, trimmed, line_no)?;
        *active = Some(ActiveBlock::RepoOnly);
        *repo_only_blocks += 1;
        return Ok(true);
    }

    if trimmed == REPO_ONLY_END {
        if *active != Some(ActiveBlock::RepoOnly) {
            return Err(ContractParseError::UnexpectedEnd {
                marker: trimmed.to_owned(),
                line: line_no,
            });
        }
        *active = None;
        return Ok(true);
    }

    if let Some(profile_name) = parse_profile_marker(trimmed, BEGIN_SUFFIX) {
        ensure_no_active_block(*active, trimmed, line_no)?;
        let profile =
            Profile::parse(profile_name).map_err(|source| ContractParseError::InvalidProfile {
                line: line_no,
                source,
            })?;
        if profiles.contains_key(&profile) {
            return Err(ContractParseError::DuplicateProfile {
                profile: profile.as_str(),
                line: line_no,
            });
        }
        profiles.insert(profile, Vec::new());
        *active = Some(ActiveBlock::Profile(profile));
        return Ok(true);
    }

    if let Some(profile_name) = parse_profile_marker(trimmed, END_SUFFIX) {
        let profile =
            Profile::parse(profile_name).map_err(|source| ContractParseError::InvalidProfile {
                line: line_no,
                source,
            })?;
        if *active != Some(ActiveBlock::Profile(profile)) {
            return Err(ContractParseError::UnexpectedEnd {
                marker: trimmed.to_owned(),
                line: line_no,
            });
        }
        *active = None;
        return Ok(true);
    }

    Ok(false)
}

fn ensure_no_active_block(
    active: Option<ActiveBlock>,
    marker: &str,
    line: usize,
) -> Result<(), ContractParseError> {
    if let Some(current) = active {
        return Err(ContractParseError::NestedBlock {
            marker: marker.to_owned(),
            active: current.label().to_owned(),
            line,
        });
    }
    Ok(())
}

fn parse_profile_marker<'a>(line: &'a str, suffix: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(PROFILE_PREFIX)?;
    rest.strip_suffix(suffix)
}

fn normalize_blank_lines(lines: Vec<String>) -> Vec<String> {
    let mut normalized = Vec::with_capacity(lines.len());
    let mut prev_blank = true;

    for line in lines {
        let is_blank = line.trim().is_empty();
        if is_blank {
            if !prev_blank {
                normalized.push(String::new());
            }
        } else {
            normalized.push(line);
        }
        prev_blank = is_blank;
    }

    while normalized.last().is_some_and(|line| line.trim().is_empty()) {
        normalized.pop();
    }

    normalized
}
