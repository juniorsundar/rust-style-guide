//! Managed config file generation and reconciliation (`clippy.toml`, `rustfmt.toml`, `rust-toolchain.toml`).

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;

use toml_edit::{Array, DocumentMut, Item, Table, value};

use crate::baselines::{
    DisallowedMethod, Profile, RUST_TOOLCHAIN_TOML, clippy_baseline, profile_baseline,
    rustfmt_baseline, toolchain_baseline,
};
use crate::reconcile::{ChangeKind, FileOp, MANAGED_BANNER, ReconcileError, rel_to_root};
use crate::workspace::WorkspaceInfo;

/// Plan updates for root `clippy.toml`, crate-local `async` `clippy.toml`s, `rustfmt.toml`,
/// and `rust-toolchain.toml`.
pub(crate) fn plan_config_reconcile(ws: &WorkspaceInfo) -> Result<Vec<FileOp>, ReconcileError> {
    let mut ops = Vec::new();
    ops.extend(plan_clippy_configs(ws)?);
    ops.extend(plan_rustfmt_config(ws)?);
    ops.extend(plan_toolchain_config(ws)?);
    Ok(ops)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AsyncClippyMethods {
    Excluded,
    Included,
}

fn plan_clippy_configs(ws: &WorkspaceInfo) -> Result<Vec<FileOp>, ReconcileError> {
    let mut ops = Vec::new();

    // Root clippy.toml: include async profile methods directly when single-crate + async.
    let root_async = if ws.is_single_crate
        && ws
            .members
            .first()
            .is_some_and(|member| !member.is_exempt && member.profiles.contains(&Profile::Async))
    {
        AsyncClippyMethods::Included
    } else {
        AsyncClippyMethods::Excluded
    };
    let root_clippy_content = render_clippy_toml(ws, root_async)?;
    let root_clippy_path = ws.workspace_root.join("clippy.toml");
    if let Some(op) = plan_text_file(
        ws,
        root_clippy_path,
        root_clippy_content,
        "reconcile managed root clippy.toml",
    )? {
        ops.push(op);
    }

    // Crate-local clippy.toml for non-root workspace members.
    for member in &ws.members {
        if member.root_dir == ws.workspace_root {
            continue;
        }
        let local_path = member.root_dir.join("clippy.toml");
        let needs_async_clippy = !member.is_exempt && member.profiles.contains(&Profile::Async);

        if needs_async_clippy {
            let content = render_clippy_toml(ws, AsyncClippyMethods::Included)?;
            if let Some(op) = plan_text_file(
                ws,
                local_path,
                content,
                "reconcile managed async crate-local clippy.toml",
            )? {
                ops.push(op);
            }
        } else if local_path.is_file() {
            let existing =
                fs::read_to_string(&local_path).map_err(|source| ReconcileError::Io {
                    path: local_path.clone(),
                    source,
                })?;
            if existing.starts_with("# Managed by cargo-rsg") {
                ops.push(FileOp {
                    rel_path: rel_to_root(&ws.workspace_root, &local_path),
                    abs_path: local_path,
                    kind: ChangeKind::Delete,
                    reason: "remove stale managed crate-local clippy.toml".to_owned(),
                    content: None,
                });
            }
        }
    }

    Ok(ops)
}

fn render_clippy_toml(
    ws: &WorkspaceInfo,
    async_methods: AsyncClippyMethods,
) -> Result<String, ReconcileError> {
    let base = clippy_baseline()?;

    let mut disallowed_names = base.disallowed_names;
    for extra in &ws.metadata.clippy.disallowed_names {
        if !disallowed_names.contains(extra) {
            disallowed_names.push(extra.clone());
        }
    }

    let mut disallowed_methods: Vec<DisallowedMethod> = Vec::new();
    let mut seen_paths: HashSet<String> = HashSet::new();

    if async_methods == AsyncClippyMethods::Included {
        let async_base = profile_baseline(Profile::Async)?;
        for method in async_base.disallowed_methods {
            if seen_paths.insert(method.path.clone()) {
                disallowed_methods.push(method);
            }
        }
    }

    for method in &ws.metadata.clippy.disallowed_methods {
        if seen_paths.insert(method.path.clone()) {
            disallowed_methods.push(method.clone());
        }
    }

    let names_rendered: Vec<String> = disallowed_names
        .iter()
        .map(|name| format_toml_string(name))
        .collect();

    let mut sections = vec![format!(
        "{MANAGED_BANNER}\n\n\
             too-many-lines-threshold = {}\n\
             max-fn-params-bools = {}\n\n\
             disallowed-names = [{}]\n\n\
             allow-unwrap-in-tests = {}\n\
             allow-expect-in-tests = {}\n\
             allow-panic-in-tests = {}\n\
             allow-print-in-tests = {}",
        base.too_many_lines_threshold,
        base.max_fn_params_bools,
        names_rendered.join(", "),
        base.allow_unwrap_in_tests,
        base.allow_expect_in_tests,
        base.allow_panic_in_tests,
        base.allow_print_in_tests,
    )];

    for method in disallowed_methods {
        let mut block = format!(
            "[[disallowed-methods]]\npath = {}\nreason = {}",
            format_toml_string(&method.path),
            format_toml_string(&method.reason),
        );
        if method.allow_invalid {
            block.push_str("\nallow-invalid = true");
        }
        sections.push(block);
    }

    let mut out = sections.join("\n\n");
    out.push('\n');
    Ok(out)
}

fn plan_rustfmt_config(ws: &WorkspaceInfo) -> Result<Vec<FileOp>, ReconcileError> {
    let base = rustfmt_baseline()?;
    let style_edition =
        if ws.members.is_empty() || ws.members.iter().any(|member| member.edition == "2024") {
            "2024"
        } else {
            "2021"
        };

    let content = format!(
        "{MANAGED_BANNER}\n\nstyle_edition = {}\nnewline_style = {}\nuse_field_init_shorthand = {}\n",
        format_toml_string(style_edition),
        format_toml_string(&base.newline_style),
        base.use_field_init_shorthand
    );

    let path = ws.workspace_root.join("rustfmt.toml");
    let op = plan_text_file(ws, path, content, "reconcile managed rustfmt.toml")?;
    Ok(op.into_iter().collect())
}

fn plan_toolchain_config(ws: &WorkspaceInfo) -> Result<Vec<FileOp>, ReconcileError> {
    let path = ws.workspace_root.join("rust-toolchain.toml");
    if !path.is_file() {
        return Ok(vec![FileOp {
            rel_path: rel_to_root(&ws.workspace_root, &path),
            abs_path: path,
            kind: ChangeKind::Create,
            reason: "create pinned rust-toolchain.toml".to_owned(),
            content: Some(RUST_TOOLCHAIN_TOML.to_owned()),
        }]);
    }

    let original = fs::read_to_string(&path).map_err(|source| ReconcileError::Io {
        path: path.clone(),
        source,
    })?;
    let mut doc: DocumentMut = original
        .parse()
        .map_err(|source| ReconcileError::TomlEdit {
            path: path.clone(),
            source,
        })?;

    let base = toolchain_baseline()?;
    let min_version = parse_stable_version(&base.toolchain.channel);

    if !doc.contains_key("toolchain") {
        doc["toolchain"] = Item::Table(Table::new());
    }

    if let Some(table) = doc["toolchain"].as_table_mut() {
        let should_bump = match table.get("channel").and_then(Item::as_str) {
            Some(current) => match (parse_stable_version(current), min_version) {
                (Some(cur_ver), Some(min_ver)) => cur_ver < min_ver,
                // Floating channels ("stable", "nightly") or non-semver strings get pinned.
                _ => true,
            },
            None => true,
        };

        if should_bump {
            table["channel"] = value(base.toolchain.channel.clone());
        }

        ensure_components(table, &base.toolchain.components);
    }

    let updated = doc.to_string();
    if updated == original {
        Ok(Vec::new())
    } else {
        Ok(vec![FileOp {
            rel_path: rel_to_root(&ws.workspace_root, &path),
            abs_path: path,
            kind: ChangeKind::Update,
            reason: "reconcile rust-toolchain.toml channel floor and required components"
                .to_owned(),
            content: Some(updated),
        }])
    }
}

fn ensure_components(table: &mut Table, required: &[String]) {
    if !table.contains_key("components") {
        let mut arr = Array::new();
        for comp in required {
            arr.push(comp.as_str());
        }
        table["components"] = value(arr);
        return;
    }

    if let Some(arr) = table["components"].as_array_mut() {
        let existing: HashSet<String> = arr
            .iter()
            .filter_map(|item| item.as_str().map(str::to_owned))
            .collect();
        for comp in required {
            if !existing.contains(comp) {
                arr.push(comp.as_str());
            }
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

fn plan_text_file(
    ws: &WorkspaceInfo,
    abs_path: PathBuf,
    desired: String,
    reason: &str,
) -> Result<Option<FileOp>, ReconcileError> {
    if abs_path.is_file() {
        let existing = fs::read_to_string(&abs_path).map_err(|source| ReconcileError::Io {
            path: abs_path.clone(),
            source,
        })?;
        if existing == desired {
            return Ok(None);
        }
        Ok(Some(FileOp {
            rel_path: rel_to_root(&ws.workspace_root, &abs_path),
            abs_path,
            kind: ChangeKind::Update,
            reason: reason.to_owned(),
            content: Some(desired),
        }))
    } else {
        Ok(Some(FileOp {
            rel_path: rel_to_root(&ws.workspace_root, &abs_path),
            abs_path,
            kind: ChangeKind::Create,
            reason: reason.to_owned(),
            content: Some(desired),
        }))
    }
}

fn format_toml_string(raw: &str) -> String {
    toml_edit::Value::from(raw).to_string()
}
