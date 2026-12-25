//! Configuration-integrity checks for `cargo rsg check`.

use std::fs;
use std::path::{Path, PathBuf};

use crate::baselines::{
    DisallowedMethod, Profile, clippy_baseline, profile_baseline, rustfmt_baseline,
    toolchain_baseline, workspace_lints_table,
};
use crate::check::types::{CheckError, Diagnostic, Severity};
use crate::reconcile::{INSTALLED_VERSION, rel_to_root};
use crate::workspace::WorkspaceInfo;

const WORKFLOW_CALLER_PREFIX: &str = "juniorsundar/rust-style-guide/.github/workflows/check.yml@";

/// Run all workspace-level configuration-integrity checks.
pub(crate) fn check_configs(
    ws: &WorkspaceInfo,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), CheckError> {
    check_version_parity(ws, diagnostics);
    check_workflow_tags(ws, diagnostics)?;
    check_toolchain(ws, diagnostics)?;
    check_root_lints(ws, diagnostics)?;
    check_member_lint_inheritance(ws, diagnostics)?;
    check_rustfmt(ws, diagnostics)?;
    check_root_clippy(ws, diagnostics)?;
    check_clippy_checks(ws, diagnostics);
    check_allow_dyn_trait(ws, diagnostics);
    Ok(())
}

fn check_version_parity(ws: &WorkspaceInfo, diagnostics: &mut Vec<Diagnostic>) {
    let manifest_rel = PathBuf::from("Cargo.toml");
    match ws.metadata.version.as_deref() {
        Some(pinned) if pinned == INSTALLED_VERSION => {}
        Some(pinned) => diagnostics.push(Diagnostic {
            rule: "config.version-mismatch".to_owned(),
            severity: Severity::Error,
            path: Some(manifest_rel),
            line: None,
            crate_name: None,
            message: format!(
                "pinned rust-style-guide version `{pinned}` does not match installed cargo-rsg `{INSTALLED_VERSION}`"
            ),
            help: Some("run `cargo rsg sync` or install the matching cargo-rsg version".to_owned()),
        }),
        None => diagnostics.push(Diagnostic {
            rule: "config.version-missing".to_owned(),
            severity: Severity::Error,
            path: Some(manifest_rel),
            line: None,
            crate_name: None,
            message: "missing pinned `rust-style-guide.version` in Cargo.toml metadata".to_owned(),
            help: Some("run `cargo rsg init` or `cargo rsg sync` to pin the version".to_owned()),
        }),
    }
}

fn check_workflow_tags(
    ws: &WorkspaceInfo,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), CheckError> {
    let workflows_dir = ws.workspace_root.join(".github").join("workflows");
    if !workflows_dir.is_dir() {
        return Ok(());
    }

    let mut files: Vec<PathBuf> = fs::read_dir(&workflows_dir)
        .map_err(|source| CheckError::Io {
            path: workflows_dir.clone(),
            source,
        })?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext == "yml" || ext == "yaml")
        })
        .collect();
    files.sort();

    let expected_tag = format!("v{INSTALLED_VERSION}");
    for path in files {
        let content = read_text(&path)?;
        let rel = rel_to_root(&ws.workspace_root, &path);
        for (idx, line) in content.lines().enumerate() {
            if let Some((_, after)) = line.split_once(WORKFLOW_CALLER_PREFIX) {
                let found_tag: String = after
                    .chars()
                    .take_while(|ch| !ch.is_whitespace() && *ch != '#' && *ch != '"' && *ch != '\'')
                    .collect();
                if found_tag != expected_tag {
                    diagnostics.push(Diagnostic {
                        rule: "config.workflow-tag-mismatch".to_owned(),
                        severity: Severity::Error,
                        path: Some(rel.clone()),
                        line: Some(idx + 1),
                        crate_name: None,
                        message: format!(
                            "reusable workflow tag `@{found_tag}` does not match expected `@{expected_tag}`"
                        ),
                        help: Some("run `cargo rsg sync` to update reusable workflow tags".to_owned()),
                    });
                }
            }
        }
    }

    Ok(())
}

fn check_toolchain(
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

fn check_root_lints(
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

fn check_member_lint_inheritance(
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

fn check_rustfmt(ws: &WorkspaceInfo, diagnostics: &mut Vec<Diagnostic>) -> Result<(), CheckError> {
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

/// Whether a `clippy.toml` file should include `async`-profile disallowed methods.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AsyncClippyMode {
    Excluded,
    Included,
}

fn check_root_clippy(
    ws: &WorkspaceInfo,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), CheckError> {
    let async_mode = if ws.is_single_crate
        && ws
            .members
            .first()
            .is_some_and(|member| !member.is_exempt && member.profiles.contains(&Profile::Async))
    {
        AsyncClippyMode::Included
    } else {
        AsyncClippyMode::Excluded
    };
    let path = ws.workspace_root.join("clippy.toml");
    verify_clippy_file(
        ws,
        &path,
        async_mode,
        None,
        "config.clippy-missing",
        "config.clippy-drift",
        diagnostics,
    )
}

/// Verify that a managed `clippy.toml` (root or merged crate-local) matches Universal Core,
/// project-local metadata overrides, and (when `async_mode` is `Included`) `async` profile methods.
pub(crate) fn verify_clippy_file(
    ws: &WorkspaceInfo,
    path: &Path,
    async_mode: AsyncClippyMode,
    crate_name: Option<String>,
    missing_rule: &str,
    drift_rule: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), CheckError> {
    let rel = rel_to_root(&ws.workspace_root, path);
    if !path.is_file() {
        diagnostics.push(Diagnostic {
            rule: missing_rule.to_owned(),
            severity: Severity::Error,
            path: Some(rel),
            line: None,
            crate_name,
            message: format!(
                "missing managed `{}`",
                path.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("clippy.toml")
            ),
            help: Some("run `cargo rsg sync` to generate managed `clippy.toml`".to_owned()),
        });
        return Ok(());
    }

    let content = read_text(path)?;
    let parsed: toml::Value = match toml::from_str(&content) {
        Ok(val) => val,
        Err(err) => {
            diagnostics.push(Diagnostic {
                rule: drift_rule.to_owned(),
                severity: Severity::Error,
                path: Some(rel),
                line: None,
                crate_name,
                message: format!("invalid `clippy.toml`: {err}"),
                help: Some("run `cargo rsg sync` to repair `clippy.toml`".to_owned()),
            });
            return Ok(());
        }
    };

    let base = clippy_baseline()?;
    let mut drift_reasons = Vec::new();
    check_clippy_scalars(&parsed, &base, &mut drift_reasons);
    check_clippy_disallowed_names(&parsed, &base, ws, &mut drift_reasons);
    check_clippy_disallowed_methods(&parsed, ws, async_mode, &mut drift_reasons)?;

    if !drift_reasons.is_empty() {
        diagnostics.push(Diagnostic {
            rule: drift_rule.to_owned(),
            severity: Severity::Error,
            path: Some(rel),
            line: None,
            crate_name,
            message: format!(
                "`clippy.toml` drifted from expected baseline: {}",
                drift_reasons.join(", ")
            ),
            help: Some("run `cargo rsg sync` to reconcile `clippy.toml`".to_owned()),
        });
    }

    Ok(())
}

fn check_clippy_scalars(
    parsed: &toml::Value,
    base: &crate::baselines::ClippyBaseline,
    reasons: &mut Vec<String>,
) {
    let checks: [(&str, bool); 6] = [
        (
            "too-many-lines-threshold",
            parsed
                .get("too-many-lines-threshold")
                .and_then(toml::Value::as_integer)
                .and_then(|val| u64::try_from(val).ok())
                == Some(base.too_many_lines_threshold),
        ),
        (
            "max-fn-params-bools",
            parsed
                .get("max-fn-params-bools")
                .and_then(toml::Value::as_integer)
                .and_then(|val| u64::try_from(val).ok())
                == Some(base.max_fn_params_bools),
        ),
        (
            "allow-unwrap-in-tests",
            parsed
                .get("allow-unwrap-in-tests")
                .and_then(toml::Value::as_bool)
                == Some(base.allow_unwrap_in_tests),
        ),
        (
            "allow-expect-in-tests",
            parsed
                .get("allow-expect-in-tests")
                .and_then(toml::Value::as_bool)
                == Some(base.allow_expect_in_tests),
        ),
        (
            "allow-panic-in-tests",
            parsed
                .get("allow-panic-in-tests")
                .and_then(toml::Value::as_bool)
                == Some(base.allow_panic_in_tests),
        ),
        (
            "allow-print-in-tests",
            parsed
                .get("allow-print-in-tests")
                .and_then(toml::Value::as_bool)
                == Some(base.allow_print_in_tests),
        ),
    ];

    for (key, ok) in checks {
        if !ok {
            reasons.push(format!("`{key}` does not match Universal Core"));
        }
    }
}

fn check_clippy_disallowed_names(
    parsed: &toml::Value,
    base: &crate::baselines::ClippyBaseline,
    ws: &WorkspaceInfo,
    reasons: &mut Vec<String>,
) {
    let actual_names: Vec<&str> = parsed
        .get("disallowed-names")
        .and_then(toml::Value::as_array)
        .map_or_default(|arr| arr.iter().filter_map(toml::Value::as_str).collect());

    for expected in base
        .disallowed_names
        .iter()
        .chain(ws.metadata.clippy.disallowed_names.iter())
    {
        if !actual_names.contains(&expected.as_str()) {
            reasons.push(format!("missing disallowed-name `{expected}`"));
        }
    }
}

fn check_clippy_disallowed_methods(
    parsed: &toml::Value,
    ws: &WorkspaceInfo,
    async_mode: AsyncClippyMode,
    reasons: &mut Vec<String>,
) -> Result<(), CheckError> {
    let actual_methods: Vec<DisallowedMethod> = parsed
        .get("disallowed-methods")
        .and_then(toml::Value::as_array)
        .map_or_default(|arr| {
            arr.iter()
                .filter_map(|val| val.clone().try_into::<DisallowedMethod>().ok())
                .collect()
        });

    let mut expected_methods = Vec::new();
    if async_mode == AsyncClippyMode::Included {
        expected_methods.extend(profile_baseline(Profile::Async)?.disallowed_methods);
    }
    expected_methods.extend(ws.metadata.clippy.disallowed_methods.iter().cloned());

    for expected in expected_methods {
        if !actual_methods.iter().any(|actual| actual == &expected) {
            reasons.push(format!(
                "missing or drifted disallowed-method `{}`",
                expected.path
            ));
        }
    }

    Ok(())
}

fn check_clippy_checks(ws: &WorkspaceInfo, diagnostics: &mut Vec<Diagnostic>) {
    let manifest_rel = PathBuf::from("Cargo.toml");
    for (idx, entry) in ws.metadata.clippy_checks.iter().enumerate() {
        let entry_num = idx + 1;
        if let Some(package) = &entry.package
            && !ws.members.iter().any(|member| member.name == *package)
        {
            diagnostics.push(Diagnostic {
                rule: "config.clippy-check-unknown-package".to_owned(),
                severity: Severity::Error,
                path: Some(manifest_rel.clone()),
                line: None,
                crate_name: None,
                message: format!(
                    "`clippy-checks[{entry_num}]` references unknown workspace package `{package}`"
                ),
                help: Some(
                    "Set `package` to an existing workspace member name, or omit `package` for a workspace-wide check.".to_owned(),
                ),
            });
        }

        if entry.no_default_features && entry.all_features {
            diagnostics.push(Diagnostic {
                rule: "config.clippy-check-contradictory-features".to_owned(),
                severity: Severity::Error,
                path: Some(manifest_rel.clone()),
                line: None,
                crate_name: entry.package.clone(),
                message: format!(
                    "`clippy-checks[{entry_num}]` sets both `no-default-features = true` and `all-features = true`"
                ),
                help: Some(
                    "Choose either `no-default-features = true` or `all-features = true`, not both.".to_owned(),
                ),
            });
        }

        if entry.all_features && !entry.features.is_empty() {
            diagnostics.push(Diagnostic {
                rule: "config.clippy-check-contradictory-features".to_owned(),
                severity: Severity::Error,
                path: Some(manifest_rel.clone()),
                line: None,
                crate_name: entry.package.clone(),
                message: format!(
                    "`clippy-checks[{entry_num}]` sets `all-features = true` alongside explicit `features`"
                ),
                help: Some(
                    "Either use `all-features = true` alone or specify explicit `features` without `all-features`.".to_owned(),
                ),
            });
        }
    }
}

/// Normalize a workspace-relative path from metadata, returning `None` if it is empty, `.`,
/// absolute, or escapes the workspace root via `..`.
pub(crate) fn normalize_workspace_rel_path(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    let normalized = trimmed.trim_start_matches("./").trim_end_matches('/');
    if normalized.is_empty() || normalized == "." || Path::new(trimmed).is_absolute() {
        return None;
    }
    let path = PathBuf::from(normalized);
    if path
        .components()
        .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return None;
    }
    Some(path)
}

fn check_allow_dyn_trait(ws: &WorkspaceInfo, diagnostics: &mut Vec<Diagnostic>) {
    let manifest_rel = PathBuf::from("Cargo.toml");
    for (idx, entry) in ws.metadata.allow_dyn_trait.iter().enumerate() {
        let entry_num = idx + 1;
        if normalize_workspace_rel_path(&entry.path).is_none() {
            diagnostics.push(Diagnostic {
                rule: "config.allow-dyn-trait-invalid".to_owned(),
                severity: Severity::Error,
                path: Some(manifest_rel.clone()),
                line: None,
                crate_name: None,
                message: format!(
                    "`allow-dyn-trait[{entry_num}]` must specify a non-empty workspace-relative path (found `{}`)",
                    entry.path
                ),
                help: Some(
                    "Set `path` to a specific workspace-relative file or directory path (for example `crates/app/src/bridge.rs`)."
                        .to_owned(),
                ),
            });
        }

        if entry.reason.trim().is_empty() {
            diagnostics.push(Diagnostic {
                rule: "config.allow-dyn-trait-invalid".to_owned(),
                severity: Severity::Error,
                path: Some(manifest_rel.clone()),
                line: None,
                crate_name: None,
                message: format!(
                    "`allow-dyn-trait[{entry_num}]` for `{}` must include a non-empty `reason`",
                    entry.path
                ),
                help: Some(
                    "Document why `dyn` trait objects are required at this boundary.".to_owned(),
                ),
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

fn read_text(path: &Path) -> Result<String, CheckError> {
    fs::read_to_string(path).map_err(|source| CheckError::Io {
        path: path.to_path_buf(),
        source,
    })
}
