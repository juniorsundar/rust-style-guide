//! Subprocess stage runners for `cargo rsg check` (fmt, clippy, doc, test, and CI tools).

use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::process::Command;

use crate::baselines::{Profile, profile_baseline};
use crate::check::types::{CheckError, Diagnostic, Severity, StageResult, StageStatus};
use crate::reconcile::rel_to_root;
use crate::workspace::{ClippyCheck, MemberCrate, WorkspaceInfo};

const DENY_CHECK_SECTIONS: [&str; 4] = ["advisories", "bans", "licenses", "sources"];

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

/// Run Stage 3 (`cargo clippy`, declarative `clippy-checks`, and profile feature-matrix checks).
pub(crate) fn run_clippy_stage(
    ws: &WorkspaceInfo,
    quick: bool,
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

    if !quick {
        if run_declarative_clippy_checks(ws, locked, diagnostics) {
            failed = true;
        }
        if run_profile_feature_matrix_checks(ws, locked, diagnostics)? {
            failed = true;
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

fn run_profile_feature_matrix_checks(
    ws: &WorkspaceInfo,
    locked: bool,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<bool, CheckError> {
    let mut failed = false;
    let has_exempt = has_exempt_members(ws);

    for member in &ws.members {
        if member.is_exempt || !requires_feature_matrix_check(member)? {
            continue;
        }
        if !has_cargo_features(&member.manifest_path)? {
            continue;
        }
        for feature_flag in ["--no-default-features", "--all-features"] {
            let mut clippy_args = vec!["clippy", "-p", member.name.as_str()];
            if has_exempt {
                clippy_args.push("--no-deps");
            }
            clippy_args.push(feature_flag);
            if locked {
                clippy_args.push("--locked");
            }
            clippy_args.extend(["--", "-D", "warnings"]);

            match run_tool(&ws.workspace_root, "cargo", &clippy_args, &[]) {
                ToolOutcome::Passed => {}
                ToolOutcome::Failed(output) => {
                    failed = true;
                    diagnostics.push(Diagnostic {
                        rule: "pipeline.feature-matrix".to_owned(),
                        severity: Severity::Error,
                        path: None,
                        line: None,
                        crate_name: Some(member.name.clone()),
                        message: format!(
                            "profile feature-matrix Clippy check `{feature_flag}` failed for crate `{}`: {output}",
                            member.name
                        ),
                        help: Some(
                            "Ensure crates with feature-matrix checks pass Clippy with `-D warnings` under both --no-default-features and --all-features.".to_owned(),
                        ),
                    });
                }
                ToolOutcome::Missing => {
                    failed = true;
                    diagnostics.push(stage_diagnostic(
                        "pipeline.feature-matrix",
                        "cargo binary was unavailable on PATH".to_owned(),
                        "Ensure Cargo and Clippy are installed on PATH.",
                    ));
                }
            }
        }
    }

    Ok(failed)
}

fn requires_feature_matrix_check(member: &MemberCrate) -> Result<bool, CheckError> {
    for profile in &member.profiles {
        if profile_baseline(*profile)?.feature_matrix_check {
            return Ok(true);
        }
    }
    Ok(false)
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
    let mut failed = run_deny_checks(ws, diagnostics)?;

    if run_semver_checks(ws, diagnostics)? {
        failed = true;
    }

    let no_args: [&str; 0] = [];
    match run_tool(&ws.workspace_root, "cargo-machete", &no_args, &[]) {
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

fn run_deny_checks(
    ws: &WorkspaceInfo,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<bool, CheckError> {
    let mut failed = false;
    let mut deny_missing = false;

    if ws.workspace_root.join("deny.toml").is_file() {
        run_root_deny_check(ws, diagnostics, &mut failed, &mut deny_missing);
    }

    for member in &ws.members {
        if member.is_exempt || member.root_dir == ws.workspace_root {
            continue;
        }
        let deny_path = member.root_dir.join("deny.toml");
        if !deny_path.is_file() {
            continue;
        }
        run_member_deny_check(
            ws,
            member,
            &deny_path,
            diagnostics,
            &mut failed,
            &mut deny_missing,
        )?;
    }

    Ok(failed)
}

fn run_root_deny_check(
    ws: &WorkspaceInfo,
    diagnostics: &mut Vec<Diagnostic>,
    failed: &mut bool,
    deny_missing: &mut bool,
) {
    match run_tool(&ws.workspace_root, "cargo-deny", &["check"], &[]) {
        ToolOutcome::Passed => {}
        ToolOutcome::Failed(output) => {
            *failed = true;
            diagnostics.push(stage_diagnostic(
                "pipeline.cargo-deny",
                format!("cargo-deny check failed: {output}"),
                "Resolve dependency policy issues reported by cargo-deny.",
            ));
        }
        ToolOutcome::Missing => {
            *failed = true;
            *deny_missing = true;
            diagnostics.push(stage_diagnostic(
                "pipeline.cargo-deny",
                "cargo-deny is required when deny.toml exists in --ci mode".to_owned(),
                "Install cargo-deny and ensure it is on PATH.",
            ));
        }
    }
}

fn run_member_deny_check(
    ws: &WorkspaceInfo,
    member: &MemberCrate,
    deny_path: &Path,
    diagnostics: &mut Vec<Diagnostic>,
    failed: &mut bool,
    deny_missing: &mut bool,
) -> Result<(), CheckError> {
    let rel_deny = rel_to_root(&ws.workspace_root, deny_path);
    let Some(sections) = parse_member_deny_sections(member, deny_path, &rel_deny, diagnostics)?
    else {
        *failed = true;
        return Ok(());
    };

    if *deny_missing {
        return Ok(());
    }

    let rel_manifest = rel_to_root(&ws.workspace_root, &member.manifest_path);
    let mut args: Vec<OsString> = vec![
        OsString::from("--manifest-path"),
        rel_manifest.into_os_string(),
        OsString::from("--config"),
        rel_deny.clone().into_os_string(),
        OsString::from("check"),
    ];
    args.extend(sections.iter().map(OsString::from));

    match run_tool(&ws.workspace_root, "cargo-deny", &args, &[]) {
        ToolOutcome::Passed => {}
        ToolOutcome::Failed(output) => {
            *failed = true;
            diagnostics.push(Diagnostic {
                rule: "pipeline.cargo-deny".to_owned(),
                severity: Severity::Error,
                path: Some(rel_deny),
                line: None,
                crate_name: Some(member.name.clone()),
                message: format!(
                    "crate-local cargo-deny check ({}) failed for crate `{}`: {output}",
                    sections.join(", "),
                    member.name
                ),
                help: Some("Resolve dependency policy issues reported by cargo-deny.".to_owned()),
            });
        }
        ToolOutcome::Missing => {
            *failed = true;
            *deny_missing = true;
            diagnostics.push(Diagnostic {
                rule: "pipeline.cargo-deny".to_owned(),
                severity: Severity::Error,
                path: Some(rel_deny),
                line: None,
                crate_name: Some(member.name.clone()),
                message: "cargo-deny is required when deny.toml exists in --ci mode".to_owned(),
                help: Some("Install cargo-deny and ensure it is on PATH.".to_owned()),
            });
        }
    }

    Ok(())
}

fn parse_member_deny_sections(
    member: &MemberCrate,
    deny_path: &Path,
    rel_deny: &Path,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Option<Vec<&'static str>>, CheckError> {
    let content = fs::read_to_string(deny_path).map_err(|source| CheckError::Io {
        path: deny_path.to_path_buf(),
        source,
    })?;

    let parsed: toml::Value = match toml::from_str(&content) {
        Ok(val) => val,
        Err(err) => {
            diagnostics.push(Diagnostic {
                rule: "pipeline.cargo-deny".to_owned(),
                severity: Severity::Error,
                path: Some(rel_deny.to_path_buf()),
                line: None,
                crate_name: Some(member.name.clone()),
                message: format!(
                    "invalid crate-local deny.toml for crate `{}`: {err}",
                    member.name
                ),
                help: Some("Fix the TOML syntax in the crate-local deny.toml.".to_owned()),
            });
            return Ok(None);
        }
    };

    let sections: Vec<&'static str> = DENY_CHECK_SECTIONS
        .iter()
        .copied()
        .filter(|section| parsed.get(*section).is_some_and(toml::Value::is_table))
        .collect();

    if sections.is_empty() {
        diagnostics.push(Diagnostic {
            rule: "pipeline.cargo-deny".to_owned(),
            severity: Severity::Error,
            path: Some(rel_deny.to_path_buf()),
            line: None,
            crate_name: Some(member.name.clone()),
            message: format!(
                "crate-local deny.toml for crate `{}` declares none of the supported check tables (`advisories`, `bans`, `licenses`, `sources`)",
                member.name
            ),
            help: Some(
                "Declare at least one of `[advisories]`, `[bans]`, `[licenses]`, or `[sources]` in the crate-local deny.toml.".to_owned(),
            ),
        });
        return Ok(None);
    }

    Ok(Some(sections))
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

fn run_declarative_clippy_checks(
    ws: &WorkspaceInfo,
    locked: bool,
    diagnostics: &mut Vec<Diagnostic>,
) -> bool {
    let mut failed = false;

    for entry in &ws.metadata.clippy_checks {
        let Some((args, label)) = build_declarative_clippy_args(ws, entry, locked) else {
            continue;
        };

        match run_tool(&ws.workspace_root, "cargo", &args, &[]) {
            ToolOutcome::Passed => {}
            ToolOutcome::Failed(output) => {
                failed = true;
                diagnostics.push(Diagnostic {
                    rule: "pipeline.clippy-checks".to_owned(),
                    severity: Severity::Error,
                    path: None,
                    line: None,
                    crate_name: entry.package.clone(),
                    message: format!("declarative clippy check for {label} failed: {output}"),
                    help: Some(
                        "Resolve all Clippy warnings and errors reported for this declarative clippy-check entry.".to_owned(),
                    ),
                });
            }
            ToolOutcome::Missing => {
                failed = true;
                diagnostics.push(stage_diagnostic(
                    "pipeline.clippy-checks",
                    "cargo binary was unavailable on PATH".to_owned(),
                    "Ensure Cargo and Clippy are installed on PATH.",
                ));
            }
        }
    }

    failed
}

fn build_declarative_clippy_args(
    ws: &WorkspaceInfo,
    entry: &ClippyCheck,
    locked: bool,
) -> Option<(Vec<String>, String)> {
    if has_contradictory_features(entry) {
        return None;
    }

    let has_exempt = has_exempt_members(ws);
    let all_exempt = !ws.members.is_empty() && ws.members.iter().all(|member| member.is_exempt);

    let mut args: Vec<String> = vec!["clippy".to_owned()];
    let label = if let Some(package) = &entry.package {
        let member = ws.members.iter().find(|member| member.name == *package)?;
        if member.is_exempt {
            return None;
        }
        args.push("-p".to_owned());
        args.push(package.clone());
        if has_exempt {
            args.push("--no-deps".to_owned());
        }
        format!("package `{package}`")
    } else {
        if all_exempt {
            return None;
        }
        args.push("--workspace".to_owned());
        if has_exempt {
            for member in &ws.members {
                if member.is_exempt {
                    args.push("--exclude".to_owned());
                    args.push(member.name.clone());
                }
            }
            args.push("--no-deps".to_owned());
        }
        "workspace".to_owned()
    };

    if entry.all_targets {
        args.push("--all-targets".to_owned());
    }
    if entry.no_default_features {
        args.push("--no-default-features".to_owned());
    }
    if entry.all_features {
        args.push("--all-features".to_owned());
    }
    if !entry.features.is_empty() {
        args.push("--features".to_owned());
        args.push(entry.features.join(","));
    }
    if locked {
        args.push("--locked".to_owned());
    }
    args.extend(["--".to_owned(), "-D".to_owned(), "warnings".to_owned()]);

    Some((args, label))
}

fn has_contradictory_features(entry: &ClippyCheck) -> bool {
    entry.all_features && (entry.no_default_features || !entry.features.is_empty())
}

fn has_exempt_members(ws: &WorkspaceInfo) -> bool {
    ws.members.iter().any(|member| member.is_exempt)
}

enum ToolOutcome {
    Passed,
    Failed(String),
    Missing,
}

fn run_tool<S: AsRef<std::ffi::OsStr>>(
    dir: &Path,
    program: &str,
    args: &[S],
    envs: &[(&str, &str)],
) -> ToolOutcome {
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
