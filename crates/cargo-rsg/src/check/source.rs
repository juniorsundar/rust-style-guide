//! Source-tree naming, `mod.rs`, and generated-path discovery for `cargo rsg check`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::check::modules::{
    normalize_abs_path, target_root_kind_for_file, traverse_target_modules,
};
use crate::check::types::{CheckError, Diagnostic, Severity};
use crate::reconcile::rel_to_root;
use crate::workspace::{MemberCrate, WorkspaceInfo};

/// Grab-bag file stems and directory names banned by the Universal Core.
const BANNED_GRAB_BAG_STEMS: &[&str] = &[
    "utils", "common", "misc", "helpers", "shared", "data", "info", "obj", "item", "val", "temp",
    "foo",
];

/// Ticket-tracking prefixes that indicate ticket-numbered file or directory names.
const TICKET_PREFIXES: &[&str] = &[
    "issue", "ticket", "bug", "fix", "pr", "gh", "jira", "task", "story", "epic", "case", "defect",
    "hotfix", "patch",
];

/// Standard Cargo source subdirectories to inspect inside each member crate.
const SOURCE_SUBDIRS: &[&str] = &["src", "tests", "benches", "examples"];

/// Classification of whether a source file is a Cargo target root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TargetRootKind {
    /// Not a Cargo target root file.
    None,
    /// Non-proc-macro library target root (`lib`, `rlib`, `dylib`, `cdylib`, `staticlib`).
    Lib,
    /// Procedural macro target root (`proc-macro`).
    ProcMacro,
    /// Binary target root (`bin`).
    Bin,
    /// Integration test, benchmark, or example target root (`test`, `bench`, `example`).
    TestBenchExample,
    /// Other target root (e.g. `custom-build`).
    Other,
}

impl TargetRootKind {
    /// True when the file is any Cargo target root.
    pub(crate) fn is_crate_root(self) -> bool {
        self != Self::None
    }
}

/// A non-generated Rust source file discovered under a workspace member.
#[derive(Debug, Clone)]
pub(crate) struct SourceFileEntry {
    /// Absolute path on disk.
    pub(crate) abs_path: PathBuf,
    /// Workspace-relative path.
    pub(crate) rel_path: PathBuf,
    /// Owning Cargo package name.
    pub(crate) crate_name: String,
    /// Non-exempt workspace members that this file counts as production code for.
    pub(crate) prod_crates: Vec<String>,
    /// True when the file is owned by an exempt crate and only scanned for non-exempt async usage.
    pub(crate) async_only: bool,
    /// True when the file belongs to a test, bench, or example tree.
    pub(crate) is_test_tree: bool,
    /// Cargo target root classification for this file.
    pub(crate) target_root: TargetRootKind,
    /// True when the owning crate has at most one `.rs` file in its production targets.
    pub(crate) is_single_file_crate: bool,
}

struct DiscoveredFile {
    abs_path: PathBuf,
    is_non_src_tree: bool,
    reaching_members: BTreeSet<usize>,
    prod_members: BTreeSet<usize>,
    test_members: BTreeSet<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CollectionScope {
    Active,
    Exempt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PathKind {
    File,
    Directory,
}

/// Walk non-exempt member source trees, run naming/`mod.rs` checks, and return non-generated `.rs` files.
pub(crate) fn collect_and_check_sources(
    ws: &WorkspaceInfo,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Vec<SourceFileEntry>, CheckError> {
    collect_sources(ws, CollectionScope::Active, diagnostics)
}

fn collect_sources(
    ws: &WorkspaceInfo,
    scope: CollectionScope,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Vec<SourceFileEntry>, CheckError> {
    let generated_prefixes: Vec<PathBuf> = ws
        .metadata
        .generated_paths
        .iter()
        .map(|entry| normalize_rel_path(entry))
        .filter(|path| !path.as_os_str().is_empty())
        .collect();
    let canonical_ws_root = fs::canonicalize(&ws.workspace_root).ok();

    let member_roots: Vec<(PathBuf, Option<PathBuf>)> = ws
        .members
        .iter()
        .map(|member| {
            (
                normalize_abs_path(&member.root_dir),
                fs::canonicalize(&member.root_dir).ok(),
            )
        })
        .collect();

    let mut discovered: BTreeMap<PathBuf, DiscoveredFile> = BTreeMap::new();
    for (member_idx, member) in ws.members.iter().enumerate() {
        let other_roots = collect_other_member_roots(&member_roots, member_idx);
        let mut dir_diagnostics = Vec::new();
        let dir_diag_target = if scope == CollectionScope::Active && !member.is_exempt {
            &mut *diagnostics
        } else {
            &mut dir_diagnostics
        };
        walk_member_standard_dirs(
            ws,
            member_idx,
            member,
            &other_roots,
            &generated_prefixes,
            dir_diag_target,
            &mut discovered,
        )?;

        let traversal = traverse_target_modules(
            ws,
            member,
            &generated_prefixes,
            canonical_ws_root.as_deref(),
        );
        for abs_path in traversal.all_reachable {
            let is_prod = traversal.prod_reachable.contains(&abs_path);
            let is_test_only = traversal.test_only.contains(&abs_path);
            let entry = upsert_discovered(&mut discovered, &ws.workspace_root, abs_path);
            entry.reaching_members.insert(member_idx);
            if is_prod {
                entry.prod_members.insert(member_idx);
            }
            if is_test_only {
                entry.test_members.insert(member_idx);
            }
        }
    }

    let mut files = build_source_entries(ws, &member_roots, discovered, scope, diagnostics);
    files.sort_by(|left, right| left.rel_path.cmp(&right.rel_path));
    Ok(files)
}

fn collect_other_member_roots(
    member_roots: &[(PathBuf, Option<PathBuf>)],
    current_idx: usize,
) -> HashSet<PathBuf> {
    let mut roots = HashSet::new();
    for (idx, (norm, canon)) in member_roots.iter().enumerate() {
        if idx == current_idx {
            continue;
        }
        roots.insert(norm.clone());
        if let Some(canon_path) = canon {
            roots.insert(canon_path.clone());
        }
    }
    roots
}

fn walk_member_standard_dirs(
    ws: &WorkspaceInfo,
    member_idx: usize,
    member: &MemberCrate,
    other_roots: &HashSet<PathBuf>,
    generated_prefixes: &[PathBuf],
    diagnostics: &mut Vec<Diagnostic>,
    discovered: &mut BTreeMap<PathBuf, DiscoveredFile>,
) -> Result<(), CheckError> {
    let mut roots = BTreeSet::new();
    for subdir in SOURCE_SUBDIRS {
        let candidate = member.root_dir.join(subdir);
        if candidate.is_dir() && !is_other_member_root(&candidate, other_roots) {
            roots.insert(candidate);
        }
    }

    for root in &roots {
        let is_non_src_tree = root
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name != "src");
        let mut walked = Vec::new();
        walk_source_dir(
            ws,
            member,
            root,
            other_roots,
            generated_prefixes,
            diagnostics,
            &mut walked,
        )?;
        for abs_path in walked {
            let entry = upsert_discovered(discovered, &ws.workspace_root, abs_path);
            entry.is_non_src_tree |= is_non_src_tree;
            entry.reaching_members.insert(member_idx);
        }
    }

    Ok(())
}

fn upsert_discovered<'a>(
    discovered: &'a mut BTreeMap<PathBuf, DiscoveredFile>,
    workspace_root: &Path,
    abs_path: PathBuf,
) -> &'a mut DiscoveredFile {
    let key = fs::canonicalize(&abs_path).unwrap_or_else(|_| normalize_abs_path(&abs_path));
    let entry = discovered.entry(key).or_insert_with(|| DiscoveredFile {
        abs_path: abs_path.clone(),
        is_non_src_tree: false,
        reaching_members: BTreeSet::new(),
        prod_members: BTreeSet::new(),
        test_members: BTreeSet::new(),
    });
    if !entry.abs_path.starts_with(workspace_root) && abs_path.starts_with(workspace_root) {
        entry.abs_path = abs_path;
    }
    entry
}

fn build_source_entries(
    ws: &WorkspaceInfo,
    member_roots: &[(PathBuf, Option<PathBuf>)],
    discovered: BTreeMap<PathBuf, DiscoveredFile>,
    scope: CollectionScope,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<SourceFileEntry> {
    let mut files = Vec::new();
    for (canonical_key, file) in discovered {
        let owner_idx = resolve_owner_member(ws, member_roots, &file, &canonical_key);
        let owner = &ws.members[owner_idx];
        let is_test_tree =
            file.prod_members.is_empty() && (file.is_non_src_tree || !file.test_members.is_empty());
        let non_exempt_prod_crates: Vec<String> = file
            .prod_members
            .iter()
            .filter(|&&idx| !ws.members[idx].is_exempt)
            .map(|&idx| ws.members[idx].name.clone())
            .collect();

        let rel_path = rel_to_root(&ws.workspace_root, &file.abs_path);
        let target_root = resolve_target_root_kind(ws, owner_idx, &file);

        if scope == CollectionScope::Exempt {
            if owner.is_exempt {
                files.push(SourceFileEntry {
                    abs_path: file.abs_path,
                    rel_path,
                    crate_name: owner.name.clone(),
                    prod_crates: Vec::new(),
                    async_only: false,
                    is_test_tree,
                    target_root,
                    is_single_file_crate: false,
                });
            }
            continue;
        }

        if owner.is_exempt {
            if !non_exempt_prod_crates.is_empty() {
                files.push(SourceFileEntry {
                    abs_path: file.abs_path,
                    rel_path,
                    crate_name: owner.name.clone(),
                    prod_crates: non_exempt_prod_crates,
                    async_only: true,
                    is_test_tree: false,
                    target_root,
                    is_single_file_crate: false,
                });
            }
            continue;
        }

        check_rs_file_name(&file.abs_path, &rel_path, &owner.name, diagnostics);
        // A file no target reaches still counts as its owner's production code.
        let prod_crates = if file.prod_members.is_empty() && !is_test_tree {
            vec![owner.name.clone()]
        } else {
            non_exempt_prod_crates
        };
        files.push(SourceFileEntry {
            abs_path: file.abs_path,
            rel_path,
            crate_name: owner.name.clone(),
            prod_crates,
            async_only: false,
            is_test_tree,
            target_root,
            is_single_file_crate: false,
        });
    }

    let mut prod_counts: HashMap<String, usize> = HashMap::new();
    for entry in &files {
        for crate_name in &entry.prod_crates {
            *prod_counts.entry(crate_name.clone()).or_insert(0) += 1;
        }
    }
    for entry in &mut files {
        let count = prod_counts.get(&entry.crate_name).copied().unwrap_or(0);
        entry.is_single_file_crate = count <= 1;
    }

    files
}

fn resolve_owner_member(
    ws: &WorkspaceInfo,
    member_roots: &[(PathBuf, Option<PathBuf>)],
    file: &DiscoveredFile,
    canonical_key: &Path,
) -> usize {
    let norm_file = normalize_abs_path(&file.abs_path);
    let mut deepest: Option<(usize, usize)> = None;

    for (idx, (norm_root, canon_root)) in member_roots.iter().enumerate() {
        let depth = if norm_file.starts_with(norm_root) {
            Some(norm_root.components().count())
        } else if let Some(canon) = canon_root
            && canonical_key.starts_with(canon)
        {
            Some(canon.components().count())
        } else {
            None
        };
        if let Some(d) = depth
            && deepest.is_none_or(|(_, best_depth)| d > best_depth)
        {
            deepest = Some((idx, d));
        }
    }

    if let Some((idx, _)) = deepest {
        return idx;
    }

    file.reaching_members
        .iter()
        .copied()
        .find(|&idx| !ws.members[idx].is_exempt)
        .or_else(|| file.reaching_members.iter().copied().next())
        .unwrap_or(0)
}

fn resolve_target_root_kind(
    ws: &WorkspaceInfo,
    owner_idx: usize,
    file: &DiscoveredFile,
) -> TargetRootKind {
    let owner_kind = target_root_kind_for_file(&ws.members[owner_idx], &file.abs_path);
    if owner_kind != TargetRootKind::None {
        return owner_kind;
    }
    for &idx in &file.reaching_members {
        let kind = target_root_kind_for_file(&ws.members[idx], &file.abs_path);
        if kind != TargetRootKind::None {
            return kind;
        }
    }
    TargetRootKind::None
}

fn is_other_member_root(path: &Path, other_roots: &HashSet<PathBuf>) -> bool {
    if other_roots.contains(path) || other_roots.contains(&normalize_abs_path(path)) {
        return true;
    }
    fs::canonicalize(path).is_ok_and(|canon| other_roots.contains(&canon))
}

fn walk_source_dir(
    ws: &WorkspaceInfo,
    member: &MemberCrate,
    dir: &Path,
    other_roots: &HashSet<PathBuf>,
    generated_prefixes: &[PathBuf],
    diagnostics: &mut Vec<Diagnostic>,
    out_paths: &mut Vec<PathBuf>,
) -> Result<(), CheckError> {
    let read_dir = fs::read_dir(dir).map_err(|source| CheckError::Io {
        path: dir.to_path_buf(),
        source,
    })?;

    let mut entries = Vec::new();
    for entry in read_dir {
        let entry = entry.map_err(|source| CheckError::Io {
            path: dir.to_path_buf(),
            source,
        })?;
        entries.push(entry.path());
    }
    entries.sort();

    for path in entries {
        let rel_path = rel_to_root(&ws.workspace_root, &path);
        if is_generated_path(&rel_path, generated_prefixes) {
            continue;
        }

        if path.is_dir() {
            if is_other_member_root(&path, other_roots) {
                continue;
            }
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                if name.starts_with('.') {
                    continue;
                }
                check_name(
                    name,
                    &rel_path,
                    &member.name,
                    PathKind::Directory,
                    diagnostics,
                );
            }
            walk_source_dir(
                ws,
                member,
                &path,
                other_roots,
                generated_prefixes,
                diagnostics,
                out_paths,
            )?;
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
            out_paths.push(path);
        }
    }

    Ok(())
}

fn check_rs_file_name(
    path: &Path,
    rel_path: &Path,
    crate_name: &str,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if let Some(file_name) = path.file_name().and_then(|n| n.to_str()) {
        if file_name == "mod.rs" {
            diagnostics.push(Diagnostic {
                rule: "source.mod-rs".to_owned(),
                severity: Severity::Error,
                path: Some(rel_path.to_path_buf()),
                line: None,
                crate_name: Some(crate_name.to_owned()),
                message: "legacy `mod.rs` module file is forbidden".to_owned(),
                help: Some(
                    "Replace `foo/mod.rs` with a sibling `foo.rs` file and `foo/` directory."
                        .to_owned(),
                ),
            });
        } else if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
            check_name(stem, rel_path, crate_name, PathKind::File, diagnostics);
        }
    }
}

fn check_name(
    name: &str,
    rel_path: &Path,
    crate_name: &str,
    kind: PathKind,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let lower = name.to_ascii_lowercase();
    let kind_label = match kind {
        PathKind::Directory => "directory",
        PathKind::File => "file",
    };

    if BANNED_GRAB_BAG_STEMS.contains(&lower.as_str()) {
        diagnostics.push(Diagnostic {
            rule: "source.grab-bag-name".to_owned(),
            severity: Severity::Error,
            path: Some(rel_path.to_path_buf()),
            line: None,
            crate_name: Some(crate_name.to_owned()),
            message: format!("grab-bag {kind_label} name `{name}` is forbidden"),
            help: Some(
                "Name modules after their domain responsibility instead of generic buckets."
                    .to_owned(),
            ),
        });
    } else if is_ticket_numbered_name(name) {
        diagnostics.push(Diagnostic {
            rule: "source.ticket-numbered-name".to_owned(),
            severity: Severity::Error,
            path: Some(rel_path.to_path_buf()),
            line: None,
            crate_name: Some(crate_name.to_owned()),
            message: format!("ticket-numbered {kind_label} name `{name}` is forbidden"),
            help: Some(
                "Name modules and test files after the behavior or domain concept they cover."
                    .to_owned(),
            ),
        });
    }
}

fn is_ticket_numbered_name(name: &str) -> bool {
    if name.is_empty() {
        return false;
    }

    if name.bytes().all(|byte| byte.is_ascii_digit()) {
        return true;
    }

    let lower = name.to_ascii_lowercase();
    for prefix in TICKET_PREFIXES {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let trimmed = rest
                .strip_prefix('_')
                .or_else(|| rest.strip_prefix('-'))
                .unwrap_or(rest);
            if !trimmed.is_empty() && trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
                return true;
            }
        }
    }

    // Match tracker keys like `PROJ-123` or uppercase `ENG_123`.
    if let Some((prefix, suffix)) = name.split_once('-')
        && prefix.len() >= 2
        && prefix.bytes().all(|byte| byte.is_ascii_alphabetic())
        && !suffix.is_empty()
        && suffix.bytes().all(|byte| byte.is_ascii_digit())
    {
        return true;
    }

    if let Some((prefix, suffix)) = name.split_once('_')
        && (2..=8).contains(&prefix.len())
        && prefix.bytes().all(|byte| byte.is_ascii_uppercase())
        && !suffix.is_empty()
        && suffix.bytes().all(|byte| byte.is_ascii_digit())
    {
        return true;
    }

    false
}

fn normalize_rel_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim().trim_start_matches("./").trim_end_matches('/');
    PathBuf::from(trimmed)
}

pub(crate) fn is_generated_path(rel_path: &Path, generated_prefixes: &[PathBuf]) -> bool {
    generated_prefixes
        .iter()
        .any(|prefix| rel_path == prefix || rel_path.starts_with(prefix))
}

/// Collect non-generated `.rs` files under exempt workspace members without emitting Stage 1 diagnostics.
pub(crate) fn collect_exempt_sources(
    ws: &WorkspaceInfo,
) -> Result<Vec<SourceFileEntry>, CheckError> {
    collect_sources(ws, CollectionScope::Exempt, &mut Vec::new())
}
