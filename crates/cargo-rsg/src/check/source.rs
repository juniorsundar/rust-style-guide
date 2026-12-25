//! Source-tree naming, `mod.rs`, and generated-path discovery for `cargo rsg check`.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

use syn::ext::IdentExt;
use syn::{Attribute, Expr, ExprLit, Item, Lit, Meta};

use crate::check::ast::attrs_have_cfg_test;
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

/// A non-generated Rust source file discovered under a non-exempt workspace member.
#[derive(Debug, Clone)]
pub(crate) struct SourceFileEntry {
    /// Absolute path on disk.
    pub(crate) abs_path: PathBuf,
    /// Workspace-relative path.
    pub(crate) rel_path: PathBuf,
    /// Owning Cargo package name.
    pub(crate) crate_name: String,
    /// True when the file belongs to a test, bench, or example tree.
    pub(crate) is_test_tree: bool,
    /// Cargo target root classification for this file.
    pub(crate) target_root: TargetRootKind,
    /// True when the owning crate has at most one production `.rs` file in `src/`.
    pub(crate) is_single_file_crate: bool,
}

/// Walk non-exempt member source trees, run naming/`mod.rs` checks, and return non-generated `.rs` files.
pub(crate) fn collect_and_check_sources(
    ws: &WorkspaceInfo,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Vec<SourceFileEntry>, CheckError> {
    collect_sources(ws, false, diagnostics)
}

fn collect_sources(
    ws: &WorkspaceInfo,
    exempt: bool,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Vec<SourceFileEntry>, CheckError> {
    let generated_prefixes: Vec<PathBuf> = ws
        .metadata
        .generated_paths
        .iter()
        .map(|entry| normalize_rel_path(entry))
        .filter(|path| !path.as_os_str().is_empty())
        .collect();

    let mut files = Vec::new();
    for member in &ws.members {
        if member.is_exempt != exempt {
            continue;
        }
        collect_member_sources(ws, member, &generated_prefixes, diagnostics, &mut files)?;
    }

    files.sort_by(|left, right| left.rel_path.cmp(&right.rel_path));
    Ok(files)
}

fn collect_member_sources(
    ws: &WorkspaceInfo,
    member: &MemberCrate,
    generated_prefixes: &[PathBuf],
    diagnostics: &mut Vec<Diagnostic>,
    out_files: &mut Vec<SourceFileEntry>,
) -> Result<(), CheckError> {
    let mut roots = BTreeSet::new();
    for subdir in SOURCE_SUBDIRS {
        let candidate = member.root_dir.join(subdir);
        if candidate.is_dir() {
            roots.insert(candidate);
        }
    }

    let mut discovered_paths = BTreeSet::new();
    for root in &roots {
        let is_test_tree = root
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name != "src");
        walk_source_dir(
            ws,
            member,
            root,
            is_test_tree,
            generated_prefixes,
            diagnostics,
            &mut discovered_paths,
        )?;
    }

    let src_dir = member.root_dir.join("src");
    let test_only_src_modules = classify_cfg_test_src_modules(member, &discovered_paths);
    let member_start = out_files.len();

    for (abs_path, is_non_src_tree) in discovered_paths {
        let rel_path = rel_to_root(&ws.workspace_root, &abs_path);
        let target_root = target_root_kind_for_file(member, &abs_path);
        let is_test_tree = is_non_src_tree || test_only_src_modules.contains(&abs_path);
        out_files.push(SourceFileEntry {
            abs_path,
            rel_path,
            crate_name: member.name.clone(),
            is_test_tree,
            target_root,
            is_single_file_crate: false,
        });
    }

    let prod_src_rs_count = out_files[member_start..]
        .iter()
        .filter(|entry| !entry.is_test_tree && entry.abs_path.starts_with(&src_dir))
        .count();
    let is_single_file_crate = prod_src_rs_count <= 1;
    for entry in &mut out_files[member_start..] {
        entry.is_single_file_crate = is_single_file_crate;
    }

    Ok(())
}

struct ModEdge {
    target: PathBuf,
    is_test: bool,
    via_path_attr: bool,
}

#[derive(Default)]
struct FileMods {
    /// True when the file itself starts with a test-only `#![cfg(...)]`.
    is_cfg_test: bool,
    edges: Vec<ModEdge>,
}

/// Return `src/` files that only test builds can reach through `mod` declarations.
fn classify_cfg_test_src_modules(
    member: &MemberCrate,
    discovered_paths: &BTreeSet<(PathBuf, bool)>,
) -> HashSet<PathBuf> {
    let src_files: HashSet<PathBuf> = discovered_paths
        .iter()
        .filter(|(_, is_non_src)| !*is_non_src)
        .map(|(path, _)| path.clone())
        .collect();
    if src_files.is_empty() {
        return HashSet::new();
    }

    let mut prod_reachable = HashSet::new();
    let mut test_reachable = HashSet::new();
    let mut queue: VecDeque<(PathBuf, bool, bool)> = VecDeque::new();
    for path in &src_files {
        match target_root_kind_for_file(member, path) {
            TargetRootKind::Lib | TargetRootKind::ProcMacro | TargetRootKind::Bin => {
                queue.push_back((path.clone(), false, false));
            }
            TargetRootKind::TestBenchExample => queue.push_back((path.clone(), true, false)),
            TargetRootKind::None | TargetRootKind::Other => {}
        }
    }

    let mut visited: HashSet<(PathBuf, bool, bool)> = HashSet::new();
    let mut file_cache: HashMap<(PathBuf, bool), FileMods> = HashMap::new();
    while let Some(state) = queue.pop_front() {
        if !visited.insert(state.clone()) {
            continue;
        }
        let (file_path, in_test_context, loaded_via_path) = state;
        let file = file_cache
            .entry((file_path.clone(), loaded_via_path))
            .or_insert_with(|| extract_file_mods(member, &file_path, loaded_via_path, &src_files));

        let is_test = in_test_context || file.is_cfg_test;
        for edge in &file.edges {
            queue.push_back((
                edge.target.clone(),
                is_test || edge.is_test,
                edge.via_path_attr,
            ));
        }
        if is_test {
            test_reachable.insert(file_path);
        } else {
            prod_reachable.insert(file_path);
        }
    }

    test_reachable
        .difference(&prod_reachable)
        .cloned()
        .collect()
}

fn extract_file_mods(
    member: &MemberCrate,
    file_path: &Path,
    loaded_via_path: bool,
    src_files: &HashSet<PathBuf>,
) -> FileMods {
    let Ok(content) = fs::read_to_string(file_path) else {
        return FileMods::default();
    };
    let Ok(syntax) = syn::parse_file(&content) else {
        return FileMods::default();
    };
    let Some(file_dir) = file_path.parent() else {
        return FileMods::default();
    };

    let behaves_like_mod_rs = loaded_via_path
        || target_root_kind_for_file(member, file_path).is_crate_root()
        || file_path.file_name().and_then(|name| name.to_str()) == Some("mod.rs");
    let mod_base_dir = if behaves_like_mod_rs {
        file_dir.to_path_buf()
    } else if let Some(stem) = file_path.file_stem() {
        file_dir.join(stem)
    } else {
        file_dir.to_path_buf()
    };

    let mut edges = Vec::new();
    collect_mod_edges(
        &syntax.items,
        file_dir,
        &mod_base_dir,
        false,
        false,
        src_files,
        &mut edges,
    );
    FileMods {
        is_cfg_test: attrs_have_cfg_test(&syntax.attrs),
        edges,
    }
}

fn collect_mod_edges(
    items: &[Item],
    file_dir: &Path,
    mod_base_dir: &Path,
    in_inline_mod: bool,
    in_cfg_test: bool,
    src_files: &HashSet<PathBuf>,
    out_edges: &mut Vec<ModEdge>,
) {
    let path_base_dir = if in_inline_mod {
        mod_base_dir
    } else {
        file_dir
    };

    for item in items {
        let Item::Mod(item_mod) = item else {
            continue;
        };
        let mod_is_test = in_cfg_test || attrs_have_cfg_test(&item_mod.attrs);
        let path_attr = extract_path_attr(&item_mod.attrs);

        if let Some((_, inner_items)) = &item_mod.content {
            let next_dir = match path_attr {
                Some(rel) => path_base_dir.join(rel),
                None => mod_base_dir.join(item_mod.ident.unraw().to_string()),
            };
            collect_mod_edges(
                inner_items,
                file_dir,
                &next_dir,
                true,
                mod_is_test,
                src_files,
                out_edges,
            );
        } else if let Some(target) = resolve_out_of_line_mod(
            path_base_dir,
            mod_base_dir,
            &item_mod.ident.unraw().to_string(),
            path_attr.as_deref(),
            src_files,
        ) {
            out_edges.push(ModEdge {
                target,
                is_test: mod_is_test,
                via_path_attr: path_attr.is_some(),
            });
        }
    }
}

fn resolve_out_of_line_mod(
    path_base_dir: &Path,
    mod_base_dir: &Path,
    ident: &str,
    path_attr: Option<&str>,
    src_files: &HashSet<PathBuf>,
) -> Option<PathBuf> {
    if let Some(rel) = path_attr {
        return match_src_file(&path_base_dir.join(rel), src_files);
    }
    match_src_file(&mod_base_dir.join(format!("{ident}.rs")), src_files)
        .or_else(|| match_src_file(&mod_base_dir.join(ident).join("mod.rs"), src_files))
}

fn match_src_file(candidate: &Path, src_files: &HashSet<PathBuf>) -> Option<PathBuf> {
    if src_files.contains(candidate) {
        return Some(candidate.to_path_buf());
    }
    let canonical = fs::canonicalize(candidate).ok()?;
    src_files.contains(&canonical).then_some(canonical)
}

fn extract_path_attr(attrs: &[Attribute]) -> Option<String> {
    attrs.iter().find_map(|attr| {
        if !attr.path().is_ident("path") {
            return None;
        }
        let Meta::NameValue(nv) = &attr.meta else {
            return None;
        };
        let Expr::Lit(ExprLit {
            lit: Lit::Str(lit_str),
            ..
        }) = &nv.value
        else {
            return None;
        };
        Some(lit_str.value())
    })
}

fn target_root_kind_for_file(member: &MemberCrate, abs_path: &Path) -> TargetRootKind {
    let mut kind = TargetRootKind::None;
    for target in &member.targets {
        if target.src_path == abs_path {
            if kind == TargetRootKind::None {
                kind = TargetRootKind::Other;
            }
            for target_kind in &target.kinds {
                match target_kind.as_str() {
                    "proc-macro" => return TargetRootKind::ProcMacro,
                    "lib" | "rlib" | "dylib" | "cdylib" | "staticlib" => kind = TargetRootKind::Lib,
                    "bin" if kind != TargetRootKind::Lib => kind = TargetRootKind::Bin,
                    "test" | "bench" | "example"
                        if matches!(kind, TargetRootKind::None | TargetRootKind::Other) =>
                    {
                        kind = TargetRootKind::TestBenchExample;
                    }
                    _ => {}
                }
            }
        }
    }
    kind
}

fn walk_source_dir(
    ws: &WorkspaceInfo,
    member: &MemberCrate,
    dir: &Path,
    is_test_tree: bool,
    generated_prefixes: &[PathBuf],
    diagnostics: &mut Vec<Diagnostic>,
    out_paths: &mut BTreeSet<(PathBuf, bool)>,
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
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                if name.starts_with('.') {
                    continue;
                }
                check_name(name, &rel_path, &member.name, true, diagnostics);
            }
            walk_source_dir(
                ws,
                member,
                &path,
                is_test_tree,
                generated_prefixes,
                diagnostics,
                out_paths,
            )?;
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
            if let Some(file_name) = path.file_name().and_then(|n| n.to_str()) {
                if file_name == "mod.rs" {
                    diagnostics.push(Diagnostic {
                        rule: "source.mod-rs".to_owned(),
                        severity: Severity::Error,
                        path: Some(rel_path.clone()),
                        line: None,
                        crate_name: Some(member.name.clone()),
                        message: "legacy `mod.rs` module file is forbidden".to_owned(),
                        help: Some(
                            "Replace `foo/mod.rs` with a sibling `foo.rs` file and `foo/` directory."
                                .to_owned(),
                        ),
                    });
                } else if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    check_name(stem, &rel_path, &member.name, false, diagnostics);
                }
            }
            out_paths.insert((path, is_test_tree));
        }
    }

    Ok(())
}

fn check_name(
    name: &str,
    rel_path: &Path,
    crate_name: &str,
    is_dir: bool,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let lower = name.to_ascii_lowercase();
    let kind_label = if is_dir { "directory" } else { "file" };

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

fn is_generated_path(rel_path: &Path, generated_prefixes: &[PathBuf]) -> bool {
    generated_prefixes
        .iter()
        .any(|prefix| rel_path == prefix || rel_path.starts_with(prefix))
}

/// Collect non-generated `.rs` files under exempt workspace members without emitting Stage 1 diagnostics.
pub(crate) fn collect_exempt_sources(
    ws: &WorkspaceInfo,
) -> Result<Vec<SourceFileEntry>, CheckError> {
    collect_sources(ws, true, &mut Vec::new())
}
