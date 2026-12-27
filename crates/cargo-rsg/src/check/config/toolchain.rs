//! `rust-toolchain.toml` checks.

use std::path::{Path, PathBuf};

use super::driver::read_text;
use crate::baselines::toolchain_baseline;
use crate::check::types::{CheckError, Diagnostic, Severity};
use crate::workspace::WorkspaceInfo;

pub(super) fn check_toolchain(
    ws: &WorkspaceInfo,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), CheckError> {
    let path = ws.workspace_root.join("rust-toolchain.toml");
    let rel = PathBuf::from("rust-toolchain.toml");
    if !path.is_file() {
        diagnostics.push(Diagnostic {
            rule: "config.toolchain-missing".to_owned(),
            severity: Severity::Error,
            path: Some(rel),
            line: None,
            crate_name: None,
            message: "missing pinned `rust-toolchain.toml` at workspace root".to_owned(),
            help: Some("run `cargo rsg sync` to create `rust-toolchain.toml`".to_owned()),
        });
        return Ok(());
    }

    let content = read_text(&path)?;
    let parsed: toml::Value = match toml::from_str(&content) {
        Ok(val) => val,
        Err(err) => {
            diagnostics.push(Diagnostic {
                rule: "config.toolchain-invalid".to_owned(),
                severity: Severity::Error,
                path: Some(rel),
                line: None,
                crate_name: None,
                message: format!("invalid `rust-toolchain.toml`: {err}"),
                help: Some("fix TOML syntax or run `cargo rsg sync`".to_owned()),
            });
            return Ok(());
        }
    };

    let base = toolchain_baseline()?;
    let Some(table) = parsed.get("toolchain").and_then(toml::Value::as_table) else {
        diagnostics.push(Diagnostic {
            rule: "config.toolchain-invalid".to_owned(),
            severity: Severity::Error,
            path: Some(rel),
            line: None,
            crate_name: None,
            message: "`rust-toolchain.toml` is missing `[toolchain]` table".to_owned(),
            help: Some("run `cargo rsg sync` to repair `rust-toolchain.toml`".to_owned()),
        });
        return Ok(());
    };

    check_toolchain_channel(table, &base.toolchain.channel, &rel, diagnostics);
    check_toolchain_components(table, &base.toolchain.components, &rel, diagnostics);
    Ok(())
}

fn check_toolchain_channel(
    table: &toml::map::Map<String, toml::Value>,
    min_channel: &str,
    rel: &Path,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let Some(channel) = table.get("channel").and_then(toml::Value::as_str) else {
        diagnostics.push(Diagnostic {
            rule: "config.toolchain-invalid".to_owned(),
            severity: Severity::Error,
            path: Some(rel.to_path_buf()),
            line: None,
            crate_name: None,
            message: "`rust-toolchain.toml` is missing `toolchain.channel`".to_owned(),
            help: Some(format!("pin `channel = \"{min_channel}\"` or newer")),
        });
        return;
    };

    let Some(actual_ver) = parse_stable_version(channel) else {
        diagnostics.push(Diagnostic {
            rule: "config.toolchain-floating-channel".to_owned(),
            severity: Severity::Error,
            path: Some(rel.to_path_buf()),
            line: None,
            crate_name: None,
            message: format!(
                "toolchain channel `{channel}` is floating or non-semver. Pin an `X.Y.Z` stable release"
            ),
            help: Some(format!("pin `channel = \"{min_channel}\"` or newer")),
        });
        return;
    };

    if let Some(min_ver) = parse_stable_version(min_channel)
        && actual_ver < min_ver
    {
        diagnostics.push(Diagnostic {
            rule: "config.toolchain-below-baseline".to_owned(),
            severity: Severity::Error,
            path: Some(rel.to_path_buf()),
            line: None,
            crate_name: None,
            message: format!(
                "toolchain channel `{channel}` is below the required baseline `{min_channel}`"
            ),
            help: Some(format!("upgrade `channel` to at least `{min_channel}`")),
        });
    }
}

fn check_toolchain_components(
    table: &toml::map::Map<String, toml::Value>,
    required: &[String],
    rel: &Path,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let present: Vec<&str> = table
        .get("components")
        .and_then(toml::Value::as_array)
        .map_or_default(|arr| arr.iter().filter_map(toml::Value::as_str).collect());

    for comp in required {
        if !present.contains(&comp.as_str()) {
            diagnostics.push(Diagnostic {
                rule: "config.toolchain-missing-component".to_owned(),
                severity: Severity::Error,
                path: Some(rel.to_path_buf()),
                line: None,
                crate_name: None,
                message: format!("`rust-toolchain.toml` is missing required component `{comp}`"),
                help: Some("run `cargo rsg sync` to add required toolchain components".to_owned()),
            });
        }
    }
}

fn parse_stable_version(channel: &str) -> Option<(u64, u64, u64)> {
    let mut parts = channel.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}
