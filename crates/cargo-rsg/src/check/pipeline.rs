//! Subprocess stage runners for `cargo rsg check` (fmt, clippy, doc, test, and CI tools).

use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::process::Command;

use crate::baselines::Profile;
use crate::check::types::{CheckError, Diagnostic, Severity, StageResult, StageStatus};
use crate::workspace::WorkspaceInfo;

/// Run Stage 2 (`cargo fmt --all --check`, or scoped to non-exempt packages when ratcheting).
pub(crate) fn run_fmt_stage(ws: &WorkspaceInfo, diagnostics: &mut Vec<Diagnostic>) -> StageResult {
    let scoped = has_exempt_members(ws);
    let mut args = vec!["fmt"];
    if scoped {
        args.push("--check");
        for member in &ws.members {
            if !member.is_exempt {
                args.extend(["-p", member.name.as_str()]);
            }
        }
    } else {
        args.extend(["--all", "--check"]);
    }

    match run_tool(&ws.workspace_root, "cargo", &args, &[]) {
        ToolOutcome::Passed => StageResult {
            stage: 2,
            name: "fmt".to_owned(),
            status: StageStatus::Passed,
            detail: None,
        },
        ToolOutcome::Failed(output) => {
            let (message, help) = if scoped {
                (
                    format!("cargo fmt --check failed on non-exempt crates: {output}"),
                    "Run `cargo fmt` on non-exempt crates to format them.",
                )
            } else {
                (
                    format!("cargo fmt --all --check failed: {output}"),
                    "Run `cargo fmt --all` to format the workspace.",
                )
            };
            diagnostics.push(stage_diagnostic("pipeline.fmt", message, help));
            StageResult {
                stage: 2,
                name: "fmt".to_owned(),
                status: StageStatus::Failed,
                detail: Some("formatting check failed".to_owned()),
            }
        }
        ToolOutcome::Missing => {
            diagnostics.push(stage_diagnostic(
                "pipeline.fmt",
                "cargo binary was unavailable on PATH".to_owned(),
                "Ensure Cargo and rustfmt are installed on PATH.",
            ));
            StageResult {
                stage: 2,
                name: "fmt".to_owned(),
                status: StageStatus::Failed,
                detail: Some("cargo unavailable on PATH".to_owned()),
            }
        }
    }
}

/// Run Stage 3 (`cargo clippy` plus library feature-matrix compilation checks).
pub(crate) fn run_clippy_stage(
    ws: &WorkspaceInfo,
    locked: bool,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(StageResult, bool), CheckError> {
    let mut failed = false;
    let mut clippy_args = vec!["clippy", "--workspace"];
    if has_exempt_members(ws) {
        for member in &ws.members {
            if member.is_exempt {
                clippy_args.extend(["--exclude", member.name.as_str()]);
            }
        }
        clippy_args.push("--no-deps");
    }
    clippy_args.push("--all-targets");
    if locked {
        clippy_args.push("--locked");
    }
    clippy_args.extend(["--", "-D", "warnings"]);

    match run_tool(&ws.workspace_root, "cargo", &clippy_args, &[]) {
        ToolOutcome::Passed => {}
        ToolOutcome::Failed(output) => {
            failed = true;
            diagnostics.push(stage_diagnostic(
                "pipeline.clippy",
                format!("cargo clippy failed: {output}"),
                "Resolve all Clippy warnings and errors reported above.",
            ));
        }
        ToolOutcome::Missing => {
            failed = true;
            diagnostics.push(stage_diagnostic(
                "pipeline.clippy",
                "cargo binary was unavailable on PATH".to_owned(),
                "Ensure Cargo and Clippy are installed on PATH.",
            ));
        }
    }

    for member in &ws.members {
        if member.is_exempt || !member.profiles.contains(&Profile::Library) {
            continue;
        }
        if !has_cargo_features(&member.manifest_path)? {
            continue;
        }
        for feature_flag in ["--no-default-features", "--all-features"] {
            let mut check_args = vec!["check", "-p", member.name.as_str(), feature_flag];
            if locked {
                check_args.push("--locked");
            }
            if let ToolOutcome::Failed(output) =
                run_tool(&ws.workspace_root, "cargo", &check_args, &[])
            {
                failed = true;
                diagnostics.push(stage_diagnostic(
                    "pipeline.feature-matrix",
                    format!(
                        "library feature-matrix check `{feature_flag}` failed for crate `{}`: {output}",
                        member.name
                    ),
                    "Ensure library crates compile cleanly under both --no-default-features and --all-features.",
                ));
            }
        }
    }

    let result = StageResult {
        stage: 3,
        name: "clippy".to_owned(),
        status: if failed {
            StageStatus::Failed
        } else {
            StageStatus::Passed
        },
        detail: if failed {
            Some("clippy or feature-matrix check failed".to_owned())
        } else {
            None
        },
    };
    Ok((result, failed))
}

/// Run Stage 4 (`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --document-private-items`).
pub(crate) fn run_doc_stage(
    ws: &WorkspaceInfo,
    locked: bool,
    diagnostics: &mut Vec<Diagnostic>,
) -> StageResult {
    let mut args = vec!["doc", "--workspace"];
    if has_exempt_members(ws) {
        for member in &ws.members {
            if member.is_exempt {
                args.extend(["--exclude", member.name.as_str()]);
            }
        }
    }
    args.extend(["--no-deps", "--document-private-items"]);
    if locked {
        args.push("--locked");
    }

    match run_tool(
        &ws.workspace_root,
        "cargo",
        &args,
        &[("RUSTDOCFLAGS", "-D warnings")],
    ) {
        ToolOutcome::Passed => StageResult {
            stage: 4,
            name: "doc".to_owned(),
            status: StageStatus::Passed,
            detail: None,
        },
        ToolOutcome::Failed(output) => {
            diagnostics.push(stage_diagnostic(
                "pipeline.doc",
                format!("cargo doc failed: {output}"),
                "Fix rustdoc warnings and broken intra-doc links.",
            ));
            StageResult {
                stage: 4,
                name: "doc".to_owned(),
                status: StageStatus::Failed,
                detail: Some("rustdoc check failed".to_owned()),
            }
        }
        ToolOutcome::Missing => {
            diagnostics.push(stage_diagnostic(
                "pipeline.doc",
                "cargo binary was unavailable on PATH".to_owned(),
                "Ensure Cargo and rustdoc are installed on PATH.",
            ));
            StageResult {
                stage: 4,
                name: "doc".to_owned(),
                status: StageStatus::Failed,
                detail: Some("cargo unavailable on PATH".to_owned()),
            }
        }
    }
}

/// Run Stage 5 (`cargo test --workspace` and `cargo test --doc`).
pub(crate) fn run_test_stage(
    ws: &WorkspaceInfo,
    locked: bool,
    diagnostics: &mut Vec<Diagnostic>,
) -> StageResult {
    let mut ws_args = vec!["test", "--workspace"];
    let mut doc_args = vec!["test", "--doc"];
    if locked {
        ws_args.push("--locked");
        doc_args.push("--locked");
    }

    let mut failed = false;
    if let ToolOutcome::Failed(output) = run_tool(&ws.workspace_root, "cargo", &ws_args, &[]) {
        failed = true;
        diagnostics.push(stage_diagnostic(
            "pipeline.test",
            format!("cargo test --workspace failed: {output}"),
            "Fix failing unit and integration tests.",
        ));
    }
    if let ToolOutcome::Failed(output) = run_tool(&ws.workspace_root, "cargo", &doc_args, &[]) {
        failed = true;
        diagnostics.push(stage_diagnostic(
            "pipeline.test",
            format!("cargo test --doc failed: {output}"),
            "Fix failing documentation tests.",
        ));
    }

    StageResult {
        stage: 5,
        name: "test".to_owned(),
        status: if failed {
            StageStatus::Failed
        } else {
            StageStatus::Passed
        },
        detail: if failed {
            Some("workspace or doc tests failed".to_owned())
        } else {
            None
        },
    }
}

/// Run optional CI ecosystem tools (`cargo-deny`, `cargo-semver-checks`, advisory `cargo-machete`).
pub(crate) fn run_ci_tools_stage(
    ws: &WorkspaceInfo,
    diagnostics: &mut Vec<Diagnostic>,
    advisory_notes: &mut Vec<String>,
) -> Result<StageResult, CheckError> {
    let mut failed = false;

    if ws.workspace_root.join("deny.toml").is_file() {
        match run_tool(&ws.workspace_root, "cargo-deny", &["check"], &[]) {
            ToolOutcome::Passed => {}
            ToolOutcome::Failed(output) => {
                failed = true;
                diagnostics.push(stage_diagnostic(
                    "pipeline.cargo-deny",
                    format!("cargo-deny check failed: {output}"),
                    "Resolve dependency policy issues reported by cargo-deny.",
                ));
            }
            ToolOutcome::Missing => {
                failed = true;
                diagnostics.push(stage_diagnostic(
                    "pipeline.cargo-deny",
                    "cargo-deny is required when deny.toml exists in --ci mode".to_owned(),
                    "Install cargo-deny and ensure it is on PATH.",
                ));
            }
        }
    }

    if run_semver_checks(ws, diagnostics)? {
        failed = true;
    }

    match run_tool(&ws.workspace_root, "cargo-machete", &[], &[]) {
        ToolOutcome::Passed => {
            advisory_notes.push("cargo-machete passed (advisory)".to_owned());
        }
        ToolOutcome::Failed(output) => {
            advisory_notes.push(format!("cargo-machete advisory warning: {output}"));
        }
        ToolOutcome::Missing => {
            advisory_notes.push("cargo-machete unavailable on PATH (advisory skipped)".to_owned());
        }
    }

    Ok(StageResult {
        stage: 6,
        name: "ci-tools".to_owned(),
        status: if failed {
            StageStatus::Failed
        } else {
            StageStatus::Passed
        },
        detail: if failed {
            Some("one or more required CI tools failed".to_owned())
        } else {
            None
        },
    })
}

fn run_semver_checks(
    ws: &WorkspaceInfo,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<bool, CheckError> {
    let mut failed = false;
    for member in &ws.members {
        if member.is_exempt || !member.profiles.contains(&Profile::Library) {
            continue;
        }
        if !is_publishable(&member.manifest_path)? {
            continue;
        }
        let args = ["check-release", "--package", member.name.as_str()];
        match run_tool(&ws.workspace_root, "cargo-semver-checks", &args, &[]) {
            ToolOutcome::Passed => {}
            ToolOutcome::Failed(output) => {
                failed = true;
                diagnostics.push(stage_diagnostic(
                    "pipeline.cargo-semver-checks",
                    format!(
                        "cargo-semver-checks failed for publishable library `{}`: {output}",
                        member.name
                    ),
                    "Resolve SemVer compatibility issues or bump the major version.",
                ));
            }
            ToolOutcome::Missing => {
                failed = true;
                diagnostics.push(stage_diagnostic(
                    "pipeline.cargo-semver-checks",
                    format!(
                        "cargo-semver-checks is required for publishable library `{}` in --ci mode",
                        member.name
                    ),
                    "Install cargo-semver-checks and ensure it is on PATH.",
                ));
            }
        }
    }
    Ok(failed)
}

fn has_exempt_members(ws: &WorkspaceInfo) -> bool {
    ws.members.iter().any(|member| member.is_exempt)
}

enum ToolOutcome {
    Passed,
    Failed(String),
    Missing,
}

fn run_tool(dir: &Path, program: &str, args: &[&str], envs: &[(&str, &str)]) -> ToolOutcome {
    let mut cmd = Command::new(program);
    cmd.args(args).current_dir(dir);
    for (key, value) in envs {
        cmd.env(key, value);
    }

    let output = match cmd.output() {
        Ok(output) => output,
        Err(err) if err.kind() == ErrorKind::NotFound => return ToolOutcome::Missing,
        Err(err) => return ToolOutcome::Failed(format!("failed to spawn `{program}`: {err}")),
    };

    if output.status.success() {
        ToolOutcome::Passed
    } else {
        ToolOutcome::Failed(summarize_output(&output.stdout, &output.stderr))
    }
}

fn summarize_output(stdout: &[u8], stderr: &[u8]) -> String {
    let stderr_text = String::from_utf8_lossy(stderr).trim().to_owned();
    let stdout_text = String::from_utf8_lossy(stdout).trim().to_owned();
    let combined = match (stdout_text.is_empty(), stderr_text.is_empty()) {
        (true, true) => "command exited with non-zero status".to_owned(),
        (false, true) => stdout_text,
        (true, false) => stderr_text,
        (false, false) => format!("{stderr_text}\n{stdout_text}"),
    };
    let lines: Vec<&str> = combined.lines().take(20).collect();
    lines.join("\n")
}

fn stage_diagnostic(rule: &str, message: String, help: &str) -> Diagnostic {
    Diagnostic {
        rule: rule.to_owned(),
        severity: Severity::Error,
        path: None,
        line: None,
        crate_name: None,
        message,
        help: Some(help.to_owned()),
    }
}

fn has_cargo_features(manifest_path: &Path) -> Result<bool, CheckError> {
    let table = read_manifest_toml(manifest_path)?;
    Ok(table
        .get("features")
        .and_then(toml::Value::as_table)
        .is_some_and(|features| !features.is_empty()))
}

fn is_publishable(manifest_path: &Path) -> Result<bool, CheckError> {
    let table = read_manifest_toml(manifest_path)?;
    let Some(publish) = table
        .get("package")
        .and_then(toml::Value::as_table)
        .and_then(|pkg| pkg.get("publish"))
    else {
        return Ok(true);
    };
    match publish {
        toml::Value::Boolean(flag) => Ok(*flag),
        toml::Value::Array(registries) => Ok(!registries.is_empty()),
        _ => Ok(true),
    }
}

fn read_manifest_toml(manifest_path: &Path) -> Result<toml::Value, CheckError> {
    let content = fs::read_to_string(manifest_path).map_err(|source| CheckError::Io {
        path: manifest_path.to_path_buf(),
        source,
    })?;
    Ok(content
        .parse::<toml::Value>()
        .unwrap_or_else(|_| toml::Value::Table(toml::map::Map::new())))
}
