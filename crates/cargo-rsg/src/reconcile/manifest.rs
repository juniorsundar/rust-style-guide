//! Comment-preserving `Cargo.toml` manifest reconciliation via `toml_edit`.

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use toml_edit::{Array, ArrayOfTables, DocumentMut, Item, Table, value};

use crate::baselines::{Profile, WORKSPACE_LINTS_TOML};
use crate::reconcile::{ChangeKind, FileOp, INSTALLED_VERSION, ReconcileError, rel_to_root};
use crate::workspace::WorkspaceInfo;

const RATCHET_DEFAULT_REASON: &str = "TODO: migrate legacy crate to Universal Core";

const WORKSPACE_METADATA_KEYS: &[&str] = &[
    "version",
    "exempt-crates",
    "generated-paths",
    "allow-default-features",
    "allow-ignored-tests",
    "allow-dyn-trait",
    "clippy",
    "clippy-checks",
];

/// Whether `cargo rsg init` should seed `exempt-crates` ratcheting entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RatchetMode {
    Disabled,
    Enabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CrateLayout {
    Workspace,
    SingleCrate,
}

impl CrateLayout {
    fn from_workspace(ws: &WorkspaceInfo) -> Self {
        if ws.is_single_crate {
            Self::SingleCrate
        } else {
            Self::Workspace
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TableStyle {
    Explicit,
    Implicit,
}

/// Plan metadata seeding edits for `cargo rsg init` (`version`, `--ratchet`, `--profile`).
pub(crate) fn plan_init_metadata(
    ws: &WorkspaceInfo,
    profiles: &[Profile],
    ratchet: RatchetMode,
) -> Result<Vec<FileOp>, ReconcileError> {
    let mut ops = Vec::new();
    let root_manifest = ws.workspace_root.join("Cargo.toml");
    let original_root =
        fs::read_to_string(&root_manifest).map_err(|source| ReconcileError::Io {
            path: root_manifest.clone(),
            source,
        })?;
    let mut root_doc = parse_toml(&root_manifest, &original_root)?;

    let layout = CrateLayout::from_workspace(ws);
    let meta_table = ensure_rsg_metadata_table(&mut root_doc, layout);
    meta_table["version"] = value(INSTALLED_VERSION);

    if ratchet == RatchetMode::Enabled {
        seed_ratchet_exemptions(meta_table, ws);
    }

    if layout == CrateLayout::SingleCrate && !profiles.is_empty() {
        set_profiles_array(meta_table, profiles);
    }

    let updated_root = root_doc.to_string();
    if updated_root != original_root {
        ops.push(FileOp {
            rel_path: rel_to_root(&ws.workspace_root, &root_manifest),
            abs_path: root_manifest.clone(),
            kind: ChangeKind::Update,
            reason: "initialize rust-style-guide metadata".to_owned(),
            content: Some(updated_root),
        });
    }

    if layout == CrateLayout::Workspace && !profiles.is_empty() && ratchet == RatchetMode::Disabled
    {
        for member in &ws.members {
            if member.is_exempt {
                continue;
            }
            let original =
                fs::read_to_string(&member.manifest_path).map_err(|source| ReconcileError::Io {
                    path: member.manifest_path.clone(),
                    source,
                })?;
            let mut doc = parse_toml(&member.manifest_path, &original)?;
            let pkg_meta = ensure_package_rsg_table(&mut doc);
            set_profiles_array(pkg_meta, profiles);
            let updated = doc.to_string();
            if updated != original {
                ops.push(FileOp {
                    rel_path: rel_to_root(&ws.workspace_root, &member.manifest_path),
                    abs_path: member.manifest_path.clone(),
                    kind: ChangeKind::Update,
                    reason: "set Domain Profile metadata".to_owned(),
                    content: Some(updated),
                });
            }
        }
    }

    Ok(ops)
}

/// Plan `Cargo.toml` reconciliation for root manifest and workspace members.
pub(crate) fn plan_manifest_reconcile(ws: &WorkspaceInfo) -> Result<Vec<FileOp>, ReconcileError> {
    let mut ops = Vec::new();
    let baseline_doc = parse_toml(Path::new("workspace-lints.toml"), WORKSPACE_LINTS_TOML)?;

    let root_manifest = ws.workspace_root.join("Cargo.toml");
    let original_root =
        fs::read_to_string(&root_manifest).map_err(|source| ReconcileError::Io {
            path: root_manifest.clone(),
            source,
        })?;
    let mut root_doc = parse_toml(&root_manifest, &original_root)?;

    let layout = CrateLayout::from_workspace(ws);
    if layout == CrateLayout::Workspace {
        migrate_single_crate_root_to_workspace(&mut root_doc);
    }

    let meta_table = ensure_rsg_metadata_table(&mut root_doc, layout);
    if meta_table.get("version").and_then(Item::as_str) != Some(INSTALLED_VERSION) {
        meta_table["version"] = value(INSTALLED_VERSION);
    }

    reconcile_lints_table(&mut root_doc, &baseline_doc, layout);

    if !ws.is_single_crate && root_doc.contains_key("package") {
        let root_is_exempt = ws
            .members
            .iter()
            .find(|member| member.manifest_path == root_manifest)
            .is_some_and(|member| member.is_exempt);
        if !root_is_exempt {
            ensure_member_workspace_lints(&mut root_doc);
        }
    }

    let updated_root = root_doc.to_string();
    if updated_root != original_root {
        ops.push(FileOp {
            rel_path: rel_to_root(&ws.workspace_root, &root_manifest),
            abs_path: root_manifest.clone(),
            kind: ChangeKind::Update,
            reason: "reconcile Universal Core lints and pinned version".to_owned(),
            content: Some(updated_root),
        });
    }

    if !ws.is_single_crate {
        for member in &ws.members {
            if member.manifest_path == root_manifest || member.is_exempt {
                continue;
            }
            let original =
                fs::read_to_string(&member.manifest_path).map_err(|source| ReconcileError::Io {
                    path: member.manifest_path.clone(),
                    source,
                })?;
            let mut doc = parse_toml(&member.manifest_path, &original)?;
            ensure_member_workspace_lints(&mut doc);
            let updated = doc.to_string();
            if updated != original {
                ops.push(FileOp {
                    rel_path: rel_to_root(&ws.workspace_root, &member.manifest_path),
                    abs_path: member.manifest_path.clone(),
                    kind: ChangeKind::Update,
                    reason: "inherit workspace Universal Core lints".to_owned(),
                    content: Some(updated),
                });
            }
        }
    }

    Ok(ops)
}

fn migrate_single_crate_root_to_workspace(root_doc: &mut DocumentMut) {
    // Move workspace-level metadata keys from [package.metadata.rust-style-guide] to
    // [workspace.metadata.rust-style-guide] if the repo transitioned from single-crate.
    let mut migrated_items: Vec<(String, Item)> = Vec::new();
    if let Some(pkg_rsg) = root_doc
        .get_mut("package")
        .and_then(Item::as_table_mut)
        .and_then(|pkg| pkg.get_mut("metadata"))
        .and_then(Item::as_table_mut)
        .and_then(|meta| meta.get_mut("rust-style-guide"))
        .and_then(Item::as_table_mut)
    {
        for &key in WORKSPACE_METADATA_KEYS {
            if let Some(item) = pkg_rsg.remove(key) {
                migrated_items.push((key.to_owned(), item));
            }
        }
    }

    if !migrated_items.is_empty() {
        let ws_rsg = ensure_rsg_metadata_table(root_doc, CrateLayout::Workspace);
        for (key, item) in migrated_items {
            if !ws_rsg.contains_key(&key) {
                ws_rsg.insert(&key, item);
            }
        }
    }

    // For virtual workspaces (no [package]), remove any stale top-level [lints] table.
    if !root_doc.contains_key("package") {
        root_doc.remove("lints");
    }
}

fn reconcile_lints_table(doc: &mut DocumentMut, baseline_doc: &DocumentMut, layout: CrateLayout) {
    let Some(baseline_lints) = baseline_doc
        .get("workspace")
        .and_then(Item::as_table)
        .and_then(|ws| ws.get("lints"))
        .and_then(Item::as_table)
    else {
        return;
    };

    let target_lints = match layout {
        CrateLayout::SingleCrate => ensure_table(doc.as_table_mut(), "lints", TableStyle::Implicit),
        CrateLayout::Workspace => {
            let ws_table = ensure_table(doc.as_table_mut(), "workspace", TableStyle::Explicit);
            ensure_table(ws_table, "lints", TableStyle::Implicit)
        }
    };

    for (tool_name, tool_item) in baseline_lints {
        let Some(base_tool_table) = tool_item.as_table() else {
            continue;
        };
        let target_tool = ensure_table(target_lints, tool_name, TableStyle::Explicit);
        for (lint_key, lint_item) in base_tool_table {
            let needs_update = match target_tool.get(lint_key) {
                Some(existing) => !toml_items_equal(existing, lint_item),
                None => true,
            };
            if needs_update {
                target_tool.insert(lint_key, lint_item.clone());
            }
        }
    }
}

fn ensure_member_workspace_lints(doc: &mut DocumentMut) {
    let lints = ensure_table(doc.as_table_mut(), "lints", TableStyle::Explicit);
    // Clear any inline tool subtables left over from a single-crate-to-workspace transition.
    lints.remove("rust");
    lints.remove("rustdoc");
    lints.remove("clippy");
    if lints.get("workspace").and_then(Item::as_bool) != Some(true) {
        lints["workspace"] = value(true);
    }
}

fn seed_ratchet_exemptions(meta_table: &mut Table, ws: &WorkspaceInfo) {
    let mut existing_names: HashSet<String> = HashSet::new();
    if let Some(arr) = meta_table
        .get("exempt-crates")
        .and_then(Item::as_array_of_tables)
    {
        for table in arr {
            if let Some(name) = table.get("name").and_then(Item::as_str) {
                existing_names.insert(name.to_owned());
            }
        }
    }

    if !meta_table.contains_key("exempt-crates") {
        meta_table.insert("exempt-crates", Item::ArrayOfTables(ArrayOfTables::new()));
    }

    if let Some(arr) = meta_table
        .get_mut("exempt-crates")
        .and_then(Item::as_array_of_tables_mut)
    {
        for member in &ws.members {
            if existing_names.insert(member.name.clone()) {
                let mut entry = Table::new();
                entry["name"] = value(member.name.clone());
                entry["reason"] = value(RATCHET_DEFAULT_REASON);
                arr.push(entry);
            }
        }
    }
}

fn set_profiles_array(meta_table: &mut Table, profiles: &[Profile]) {
    let mut arr = Array::new();
    for profile in profiles {
        arr.push(profile.as_str());
    }
    meta_table["profiles"] = value(arr);
}

fn ensure_rsg_metadata_table(doc: &mut DocumentMut, layout: CrateLayout) -> &mut Table {
    match layout {
        CrateLayout::SingleCrate => ensure_package_rsg_table(doc),
        CrateLayout::Workspace => {
            let ws = ensure_table(doc.as_table_mut(), "workspace", TableStyle::Explicit);
            let meta = ensure_table(ws, "metadata", TableStyle::Implicit);
            ensure_table(meta, "rust-style-guide", TableStyle::Explicit)
        }
    }
}

fn ensure_package_rsg_table(doc: &mut DocumentMut) -> &mut Table {
    let pkg = ensure_table(doc.as_table_mut(), "package", TableStyle::Explicit);
    let meta = ensure_table(pkg, "metadata", TableStyle::Implicit);
    ensure_table(meta, "rust-style-guide", TableStyle::Explicit)
}

#[expect(
    clippy::expect_used,
    reason = "a missing entry is inserted as a table on the lines above"
)]
fn ensure_table<'doc>(parent: &'doc mut Table, key: &str, style: TableStyle) -> &'doc mut Table {
    if !parent.contains_key(key) {
        let mut table = Table::new();
        table.set_implicit(style == TableStyle::Implicit);
        parent.insert(key, Item::Table(table));
    }
    parent[key]
        .as_table_mut()
        .expect("inserted table entry is always a table")
}

fn toml_items_equal(left: &Item, right: &Item) -> bool {
    match (left.as_value(), right.as_value()) {
        (Some(lv), Some(rv)) => {
            if let (Some(ls), Some(rs)) = (lv.as_str(), rv.as_str()) {
                return ls == rs;
            }
            if let (Some(li), Some(ri)) = (lv.as_inline_table(), rv.as_inline_table()) {
                return li.len() == ri.len()
                    && li.iter().all(|(k, v)| {
                        ri.get(k).is_some_and(|rv_inner| {
                            v.to_string().trim() == rv_inner.to_string().trim()
                        })
                    });
            }
            lv.to_string().trim() == rv.to_string().trim()
        }
        _ => left.to_string().trim() == right.to_string().trim(),
    }
}

fn parse_toml(path: &Path, content: &str) -> Result<DocumentMut, ReconcileError> {
    content.parse().map_err(|source| ReconcileError::TomlEdit {
        path: path.to_path_buf(),
        source,
    })
}
