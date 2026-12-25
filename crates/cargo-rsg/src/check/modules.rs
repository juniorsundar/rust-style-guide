//! Cargo target-root and `mod`/`#[path]` module graph traversal for `cargo rsg check`.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Component, Path, PathBuf};

use syn::ext::IdentExt;
use syn::{Attribute, Expr, ExprLit, Item, Lit, Meta};

use crate::check::ast::{attrs_have_cfg_test, path_is_ident};
use crate::check::source::{TargetRootKind, is_generated_path};
use crate::reconcile::rel_to_root;
use crate::workspace::{CrateTarget, MemberCrate, WorkspaceInfo};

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

/// Reachability sets produced by traversing a member crate's Cargo target roots.
pub(crate) struct TargetModuleTraversal {
    pub(crate) all_reachable: BTreeSet<PathBuf>,
    pub(crate) prod_reachable: HashSet<PathBuf>,
    pub(crate) test_only: HashSet<PathBuf>,
}

/// Traverse all non-build-script Cargo target roots and their `mod` declarations.
pub(crate) fn traverse_target_modules(
    ws: &WorkspaceInfo,
    member: &MemberCrate,
    generated_prefixes: &[PathBuf],
) -> TargetModuleTraversal {
    let mut prod_reachable = HashSet::new();
    let mut test_reachable = HashSet::new();
    let mut queue: VecDeque<(PathBuf, bool, bool)> = VecDeque::new();

    for target in &member.targets {
        let (is_prod, is_test) = target_contexts(target);
        if !is_prod && !is_test {
            continue;
        }
        let Some(src_path) = resolve_existing_file(&target.src_path) else {
            continue;
        };
        if is_prod {
            queue.push_back((src_path.clone(), false, false));
        }
        if is_test {
            queue.push_back((src_path, true, false));
        }
    }

    let mut visited: HashSet<(PathBuf, bool, bool)> = HashSet::new();
    let mut file_cache: HashMap<(PathBuf, bool), FileMods> = HashMap::new();
    while let Some(state) = queue.pop_front() {
        if !visited.insert(state.clone()) {
            continue;
        }
        let (file_path, in_test_context, loaded_via_path) = state;
        let rel_path = rel_to_root(&ws.workspace_root, &file_path);
        if is_generated_path(&rel_path, generated_prefixes) {
            continue;
        }

        let file = file_cache
            .entry((file_path.clone(), loaded_via_path))
            .or_insert_with(|| extract_file_mods(member, &file_path, loaded_via_path));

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

    let all_reachable: BTreeSet<PathBuf> = prod_reachable
        .iter()
        .chain(test_reachable.iter())
        .cloned()
        .collect();
    let test_only: HashSet<PathBuf> = test_reachable
        .difference(&prod_reachable)
        .cloned()
        .collect();

    TargetModuleTraversal {
        all_reachable,
        prod_reachable,
        test_only,
    }
}

fn target_contexts(target: &CrateTarget) -> (bool, bool) {
    let mut is_prod = false;
    let mut is_test = false;
    for kind in &target.kinds {
        match kind.as_str() {
            "proc-macro" | "lib" | "rlib" | "dylib" | "cdylib" | "staticlib" | "bin" => {
                is_prod = true;
            }
            "test" | "bench" | "example" => {
                is_test = true;
            }
            _ => {}
        }
    }
    (is_prod, is_test)
}

fn extract_file_mods(member: &MemberCrate, file_path: &Path, loaded_via_path: bool) -> FileMods {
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
                out_edges,
            );
        } else if let Some(target) = resolve_out_of_line_mod(
            path_base_dir,
            mod_base_dir,
            &item_mod.ident.unraw().to_string(),
            path_attr.as_deref(),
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
) -> Option<PathBuf> {
    if let Some(rel) = path_attr {
        return resolve_existing_file(&path_base_dir.join(rel));
    }
    resolve_existing_file(&mod_base_dir.join(format!("{ident}.rs")))
        .or_else(|| resolve_existing_file(&mod_base_dir.join(ident).join("mod.rs")))
}

fn resolve_existing_file(candidate: &Path) -> Option<PathBuf> {
    let normalized = normalize_abs_path(candidate);
    if normalized.is_file() {
        return Some(normalized);
    }
    if candidate.is_file() {
        return fs::canonicalize(candidate).ok();
    }
    None
}

pub(crate) fn normalize_abs_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

fn extract_path_attr(attrs: &[Attribute]) -> Option<String> {
    attrs.iter().find_map(|attr| {
        if !path_is_ident(attr.path(), "path") {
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

/// Classify whether `abs_path` is a Cargo target root for `member`.
pub(crate) fn target_root_kind_for_file(member: &MemberCrate, abs_path: &Path) -> TargetRootKind {
    let mut kind = TargetRootKind::None;
    for target in &member.targets {
        if target.src_path == abs_path || normalize_abs_path(&target.src_path) == abs_path {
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
