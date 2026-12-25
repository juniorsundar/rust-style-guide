//! Subprocess stage runners for `cargo rsg check` (fmt, clippy, doc, test, and CI tools).

use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::process::Command;

use crate::baselines::{Profile, profile_baseline};
use crate::check::deny::run_deny_checks;
use crate::check::types::{
    CheckError, CheckOptions, Diagnostic, Severity, StageResult, StageStatus,
};
use crate::workspace::{ClippyCheck, MemberCrate, WorkspaceInfo};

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
    options: &CheckOptions,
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
    if options.ci {
        clippy_args.push("--locked");
    }
    let lint_args = clippy_lint_args(ws, None);
    clippy_args.extend(lint_args.iter().map(String::as_str));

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

    if !options.quick {
        if run_declarative_clippy_checks(ws, options, diagnostics) {
            failed = true;
        }
        if run_profile_feature_matrix_checks(ws, options, diagnostics)? {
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
    options: &CheckOptions,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<bool, CheckError> {
    let locked = options.ci;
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
            let lint_args = clippy_lint_args(ws, Some(&member.name));
            clippy_args.extend(lint_args.iter().map(String::as_str));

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
                            "Fix the Clippy warnings this feature set reports. The crate must pass with both --no-default-features and --all-features.".to_owned(),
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
    options: &CheckOptions,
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
    if options.ci {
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

/// Run Stage 5 (`cargo test --workspace`, which also runs the documentation tests of every library).
pub(crate) fn run_test_stage(
    ws: &WorkspaceInfo,
    options: &CheckOptions,
    diagnostics: &mut Vec<Diagnostic>,
) -> StageResult {
    let mut args = vec!["test", "--workspace"];
    if options.ci {
        args.push("--locked");
    }

    let failure = match run_tool(&ws.workspace_root, "cargo", &args, &[]) {
        ToolOutcome::Passed => None,
        ToolOutcome::Failed(output) => Some(stage_diagnostic(
            "pipeline.test",
            format!("cargo test --workspace failed: {output}"),
            "Fix failing unit, integration, and documentation tests.",
        )),
        ToolOutcome::Missing => Some(stage_diagnostic(
            "pipeline.test",
            "cargo binary was unavailable on PATH".to_owned(),
            "Ensure Cargo is installed on PATH.",
        )),
    };

    let (status, detail) = if failure.is_some() {
        (
            StageStatus::Failed,
            Some("workspace or doc tests failed".to_owned()),
        )
    } else {
        (StageStatus::Passed, None)
    };
    diagnostics.extend(failure);

    StageResult {
        stage: 5,
        name: "test".to_owned(),
        status,
        detail,
    }
}

/// Run optional CI ecosystem tools (`cargo-deny`, `cargo-semver-checks`, advisory `cargo-machete`).
pub(crate) fn run_ci_tools_stage(
    ws: &WorkspaceInfo,
    diagnostics: &mut Vec<Diagnostic>,
    advisory_notes: &mut Vec<String>,
) -> Result<StageResult, CheckError> {
    let mut failed = run_deny_checks(ws, diagnostics)?;

    if run_semver_checks(ws, diagnostics, advisory_notes)? {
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

/// Run `cargo-semver-checks` for publishable `library` crates, or note that it was skipped.
fn run_semver_checks(
    ws: &WorkspaceInfo,
    diagnostics: &mut Vec<Diagnostic>,
    advisory_notes: &mut Vec<String>,
) -> Result<bool, CheckError> {
    let mut failed = false;
    let mut skipped = Vec::new();
    for member in &ws.members {
        if member.is_exempt || !member.profiles.contains(&Profile::Library) {
            continue;
        }
        if !is_publishable(ws, &member.manifest_path)? {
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
            ToolOutcome::Missing => skipped.push(member.name.as_str()),
        }
    }
    if !skipped.is_empty() {
        advisory_notes.push(format!(
            "cargo-semver-checks is not installed, so SemVer compatibility was not checked for: {}",
            skipped.join(", ")
        ));
    }
    Ok(failed)
}

fn run_declarative_clippy_checks(
    ws: &WorkspaceInfo,
    options: &CheckOptions,
    diagnostics: &mut Vec<Diagnostic>,
) -> bool {
    let mut failed = false;

    for entry in &ws.metadata.clippy_checks {
        let Some((args, label)) = build_declarative_clippy_args(ws, entry, options) else {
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
    options: &CheckOptions,
) -> Option<(Vec<String>, String)> {
    let locked = options.ci;
    if entry.has_contradictory_features() {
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
    args.extend(clippy_lint_args(ws, entry.package.as_deref()));

    Some((args, label))
}

/// The arguments after `--` for a Clippy run on `package`, or on every crate that is not exempt.
///
/// With `--no-deps`, Clippy builds dependencies without linting them. Cargo does not track which
/// packages were selected, so it would reuse such a build when a later run selects that package.
/// It does track these arguments, so the unused `cfg` that names the selection forces a new build.
fn clippy_lint_args(ws: &WorkspaceInfo, package: Option<&str>) -> Vec<String> {
    let mut args = vec!["--".to_owned(), "-D".to_owned(), "warnings".to_owned()];
    if has_exempt_members(ws) {
        let selected: Vec<String> = ws
            .members
            .iter()
            .filter(|member| package.map_or(!member.is_exempt, |name| member.name == name))
            .map(|member| format!("\"{}\"", member.name))
            .collect();
        args.extend([
            "--check-cfg".to_owned(),
            format!("cfg(rsg_selected, values({}))", selected.join(", ")),
        ]);
    }
    args
}

fn has_exempt_members(ws: &WorkspaceInfo) -> bool {
    ws.members.iter().any(|member| member.is_exempt)
}

pub(super) enum ToolOutcome {
    Passed,
    Failed(String),
    Missing,
}

pub(super) fn run_tool<S: AsRef<std::ffi::OsStr>>(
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

pub(super) fn stage_diagnostic(rule: &str, message: String, help: &str) -> Diagnostic {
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

fn is_publishable(ws: &WorkspaceInfo, manifest_path: &Path) -> Result<bool, CheckError> {
    let manifest = read_manifest_toml(manifest_path)?;
    let publish = manifest
        .get("package")
        .and_then(|package| package.get("publish"));
    let is_inherited = publish
        .and_then(|value| value.get("workspace"))
        .and_then(toml::Value::as_bool)
        == Some(true);
    if !is_inherited {
        return Ok(publish_value_allows_release(publish));
    }

    let root_manifest = read_manifest_toml(&ws.workspace_root.join("Cargo.toml"))?;
    let inherited = root_manifest
        .get("workspace")
        .and_then(|workspace| workspace.get("package"))
        .and_then(|package| package.get("publish"));
    Ok(publish_value_allows_release(inherited))
}

/// Cargo publishes by default, so only `false` and an empty registry list forbid a release.
fn publish_value_allows_release(publish: Option<&toml::Value>) -> bool {
    match publish {
        Some(toml::Value::Boolean(flag)) => *flag,
        Some(toml::Value::Array(registries)) => !registries.is_empty(),
        None
        | Some(
            toml::Value::String(_)
            | toml::Value::Integer(_)
            | toml::Value::Float(_)
            | toml::Value::Datetime(_)
            | toml::Value::Table(_),
        ) => true,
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
