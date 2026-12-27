//! Managed `clippy.toml` checks, for the root file and merged crate-local files.

use std::path::Path;

use super::driver::read_text;
use crate::baselines::{
    AsyncClippyMode, DisallowedMethod, Profile, clippy_baseline, profile_baseline,
};
use crate::check::types::{CheckError, Diagnostic, Severity};
use crate::reconcile::rel_to_root;
use crate::workspace::WorkspaceInfo;

pub(super) fn check_root_clippy(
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
