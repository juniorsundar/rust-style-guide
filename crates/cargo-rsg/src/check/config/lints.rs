//! Managed workspace lint and member lint-inheritance checks.

use std::path::PathBuf;

use super::driver::read_text;
use crate::baselines::workspace_lints_table;
use crate::check::types::{CheckError, Diagnostic, Severity};
use crate::reconcile::rel_to_root;
use crate::workspace::WorkspaceInfo;

pub(super) fn check_root_lints(
    ws: &WorkspaceInfo,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), CheckError> {
    let root_manifest = ws.workspace_root.join("Cargo.toml");
    let content = read_text(&root_manifest)?;
    let parsed: toml::Value = match toml::from_str(&content) {
        Ok(val) => val,
        Err(err) => {
            diagnostics.push(Diagnostic {
                rule: "config.workspace-lints-drift".to_owned(),
                severity: Severity::Error,
                path: Some(PathBuf::from("Cargo.toml")),
                line: None,
                crate_name: None,
                message: format!("failed to parse root `Cargo.toml`: {err}"),
                help: None,
            });
            return Ok(());
        }
    };

    let baseline = workspace_lints_table()?;
    let Some(base_lints) = baseline
        .get("workspace")
        .and_then(toml::Value::as_table)
        .and_then(|table| table.get("lints"))
        .and_then(toml::Value::as_table)
    else {
        return Ok(());
    };

    let actual_lints = if ws.is_single_crate {
        parsed.get("lints").and_then(toml::Value::as_table)
    } else {
        parsed
            .get("workspace")
            .and_then(toml::Value::as_table)
            .and_then(|table| table.get("lints"))
            .and_then(toml::Value::as_table)
    };

    let Some(actual_lints) = actual_lints else {
        let section = if ws.is_single_crate {
            "[lints]"
        } else {
            "[workspace.lints]"
        };
        diagnostics.push(Diagnostic {
            rule: "config.workspace-lints-drift".to_owned(),
            severity: Severity::Error,
            path: Some(PathBuf::from("Cargo.toml")),
            line: None,
            crate_name: None,
            message: format!("missing managed `{section}` table in root Cargo.toml"),
            help: Some("run `cargo rsg sync` to restore Universal Core lints".to_owned()),
        });
        return Ok(());
    };

    for (tool, tool_val) in base_lints {
        let Some(base_tool) = tool_val.as_table() else {
            continue;
        };
        let actual_tool = actual_lints.get(tool).and_then(toml::Value::as_table);
        for (lint_key, expected_val) in base_tool {
            let matches = actual_tool
                .and_then(|table| table.get(lint_key))
                .is_some_and(|actual_val| actual_val == expected_val);
            if !matches {
                diagnostics.push(Diagnostic {
                    rule: "config.workspace-lints-drift".to_owned(),
                    severity: Severity::Error,
                    path: Some(PathBuf::from("Cargo.toml")),
                    line: None,
                    crate_name: None,
                    message: format!(
                        "managed lint `{tool}.{lint_key}` is missing or drifted from Universal Core baseline"
                    ),
                    help: Some("run `cargo rsg sync` to reconcile managed lints".to_owned()),
                });
            }
        }
    }

    Ok(())
}

pub(super) fn check_member_lint_inheritance(
    ws: &WorkspaceInfo,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), CheckError> {
    if ws.is_single_crate {
        return Ok(());
    }

    for member in &ws.members {
        if member.is_exempt {
            continue;
        }
        let content = read_text(&member.manifest_path)?;
        let rel = rel_to_root(&ws.workspace_root, &member.manifest_path);
        let parsed: toml::Value = match toml::from_str(&content) {
            Ok(val) => val,
            Err(_) => continue,
        };

        let inherits = parsed
            .get("lints")
            .and_then(toml::Value::as_table)
            .is_some_and(|table| {
                table.get("workspace").and_then(toml::Value::as_bool) == Some(true)
                    && !table.contains_key("rust")
                    && !table.contains_key("rustdoc")
                    && !table.contains_key("clippy")
            });

        if !inherits {
            diagnostics.push(Diagnostic {
                rule: "config.member-lints-not-inherited".to_owned(),
                severity: Severity::Error,
                path: Some(rel),
                line: None,
                crate_name: Some(member.name.clone()),
                message: format!(
                    "workspace member `{}` does not inherit workspace lints (`[lints] workspace = true`)",
                    member.name
                ),
                help: Some("run `cargo rsg sync` or add `[lints]\\nworkspace = true`".to_owned()),
            });
        }
    }

    Ok(())
}
