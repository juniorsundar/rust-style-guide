//! Managed `rustfmt.toml` checks.

use std::path::PathBuf;

use super::driver::read_text;
use crate::baselines::rustfmt_baseline;
use crate::check::types::{CheckError, Diagnostic, Severity};
use crate::workspace::WorkspaceInfo;

pub(super) fn check_rustfmt(
    ws: &WorkspaceInfo,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), CheckError> {
    let path = ws.workspace_root.join("rustfmt.toml");
    let rel = PathBuf::from("rustfmt.toml");
    if !path.is_file() {
        diagnostics.push(Diagnostic {
            rule: "config.rustfmt-missing".to_owned(),
            severity: Severity::Error,
            path: Some(rel),
            line: None,
            crate_name: None,
            message: "missing managed `rustfmt.toml` at workspace root".to_owned(),
            help: Some("run `cargo rsg sync` to create `rustfmt.toml`".to_owned()),
        });
        return Ok(());
    }

    let content = read_text(&path)?;
    let parsed: toml::Value = match toml::from_str(&content) {
        Ok(val) => val,
        Err(err) => {
            diagnostics.push(Diagnostic {
                rule: "config.rustfmt-drift".to_owned(),
                severity: Severity::Error,
                path: Some(rel),
                line: None,
                crate_name: None,
                message: format!("invalid `rustfmt.toml`: {err}"),
                help: Some("run `cargo rsg sync` to repair `rustfmt.toml`".to_owned()),
            });
            return Ok(());
        }
    };

    let base = rustfmt_baseline()?;
    let expected_edition =
        if ws.members.is_empty() || ws.members.iter().any(|member| member.edition == "2024") {
            "2024"
        } else {
            "2021"
        };

    let edition_ok =
        parsed.get("style_edition").and_then(toml::Value::as_str) == Some(expected_edition);
    let newline_ok = parsed.get("newline_style").and_then(toml::Value::as_str)
        == Some(base.newline_style.as_str());
    let shorthand_ok = parsed
        .get("use_field_init_shorthand")
        .and_then(toml::Value::as_bool)
        == Some(base.use_field_init_shorthand);

    if !(edition_ok && newline_ok && shorthand_ok) {
        diagnostics.push(Diagnostic {
            rule: "config.rustfmt-drift".to_owned(),
            severity: Severity::Error,
            path: Some(rel),
            line: None,
            crate_name: None,
            message: "managed `rustfmt.toml` has drifted from Universal Core baseline".to_owned(),
            help: Some("run `cargo rsg sync` to reconcile `rustfmt.toml`".to_owned()),
        });
    }

    Ok(())
}
