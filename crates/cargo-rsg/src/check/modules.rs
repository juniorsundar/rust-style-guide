//! Cargo target-root and `mod`/`#[path]` module graph traversal for `cargo rsg check`.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Component, Path, PathBuf};

use syn::ext::IdentExt;
use syn::{Attribute, Expr, ExprLit, Item, Lit, Meta, MetaNameValue};

use crate::check::ast::{TestGating, attrs_have_cfg_test, path_is_ident, visit_cfg_attr_items};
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

struct PathAttr {
    rel: String,
    is_test: bool,
    is_conditional: bool,
}

struct PathContext<'a> {
    workspace_root: &'a Path,
    canonical_workspace_root: Option<&'a Path>,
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
    canonical_workspace_root: Option<&Path>,
) -> TargetModuleTraversal {
    let path_ctx = PathContext {
        workspace_root: &ws.workspace_root,
        canonical_workspace_root,
    };
    let mut prod_reachable = HashSet::new();
    let mut test_reachable = HashSet::new();
    let mut queue: VecDeque<(PathBuf, bool, bool)> = VecDeque::new();

    for target in &member.targets {
        let (is_prod, is_test) = target_contexts(target);
        if !is_prod && !is_test {
            continue;
        }
        let Some(src_path) = resolve_existing_file(&target.src_path, &path_ctx) else {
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
        let file = file_cache
            .entry((file_path.clone(), loaded_via_path))
            .or_insert_with(|| {
                let load_mode = if loaded_via_path {
                    ModuleLoadMode::ViaPathAttr
                } else {
                    ModuleLoadMode::Standard
                };
                extract_file_mods(member, &file_path, load_mode, &path_ctx)
            });

        let is_test = in_test_context || file.is_cfg_test;
        for edge in &file.edges {
            queue.push_back((
                edge.target.clone(),
                is_test || edge.is_test,
                edge.via_path_attr,
            ));
        }

        // Follow children of generated files, but keep generated files themselves unreported.
        let rel_path = rel_to_root(&ws.workspace_root, &file_path);
        if is_generated_path(&rel_path, generated_prefixes) {
            continue;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModuleLoadMode {
    Standard,
    ViaPathAttr,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InlineModNesting {
    FileRoot,
    InlineMod,
}

fn extract_file_mods(
    member: &MemberCrate,
    file_path: &Path,
    load_mode: ModuleLoadMode,
    path_ctx: &PathContext<'_>,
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

    let behaves_like_mod_rs = load_mode == ModuleLoadMode::ViaPathAttr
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
        InlineModNesting::FileRoot,
        TestGating::Production,
        path_ctx,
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
    nesting: InlineModNesting,
    gating: TestGating,
    path_ctx: &PathContext<'_>,
    out_edges: &mut Vec<ModEdge>,
) {
    let path_base_dir = match nesting {
        InlineModNesting::InlineMod => mod_base_dir,
        InlineModNesting::FileRoot => file_dir,
    };

    for item in items {
        let Item::Mod(item_mod) = item else {
            continue;
        };
        let mod_is_test = gating.is_test_only() || attrs_have_cfg_test(&item_mod.attrs);
        let mod_gating = if mod_is_test {
            TestGating::TestOnly
        } else {
            TestGating::Production
        };
        let ident = item_mod.ident.unraw().to_string();
        let path_attrs = extract_path_attrs(&item_mod.attrs);
        let has_unconditional_path = path_attrs.iter().any(|attr| !attr.is_conditional);

        if let Some((_, inner_items)) = &item_mod.content {
            for attr in &path_attrs {
                let next_dir = path_base_dir.join(&attr.rel);
                let attr_gating = if mod_is_test || attr.is_test {
                    TestGating::TestOnly
                } else {
                    TestGating::Production
                };
                collect_mod_edges(
                    inner_items,
                    file_dir,
                    &next_dir,
                    InlineModNesting::InlineMod,
                    attr_gating,
                    path_ctx,
                    out_edges,
                );
            }
            if !has_unconditional_path {
                let next_dir = mod_base_dir.join(&ident);
                collect_mod_edges(
                    inner_items,
                    file_dir,
                    &next_dir,
                    InlineModNesting::InlineMod,
                    mod_gating,
                    path_ctx,
                    out_edges,
                );
            }
        } else {
            for attr in &path_attrs {
                if let Some(target) =
                    resolve_existing_file(&path_base_dir.join(&attr.rel), path_ctx)
                {
                    out_edges.push(ModEdge {
                        target,
                        is_test: mod_is_test || attr.is_test,
                        via_path_attr: true,
                    });
                }
            }
            if !has_unconditional_path
                && let Some(target) = resolve_default_mod(mod_base_dir, &ident, path_ctx)
            {
                out_edges.push(ModEdge {
                    target,
                    is_test: mod_is_test,
                    via_path_attr: false,
                });
            }
        }
    }
}

fn resolve_default_mod(
    mod_base_dir: &Path,
    ident: &str,
    path_ctx: &PathContext<'_>,
) -> Option<PathBuf> {
    resolve_existing_file(&mod_base_dir.join(format!("{ident}.rs")), path_ctx)
        .or_else(|| resolve_existing_file(&mod_base_dir.join(ident).join("mod.rs"), path_ctx))
}

fn resolve_existing_file(candidate: &Path, path_ctx: &PathContext<'_>) -> Option<PathBuf> {
    let canonical = fs::canonicalize(candidate).ok()?;
    if !canonical.is_file() {
        return None;
    }
    let normalized = normalize_abs_path(candidate);
    if fs::canonicalize(&normalized).ok().as_ref() == Some(&canonical) {
        return Some(normalized);
    }
    if let Some(canon_ws) = path_ctx.canonical_workspace_root
        && let Ok(rel) = canonical.strip_prefix(canon_ws)
    {
        return Some(path_ctx.workspace_root.join(rel));
    }
    Some(canonical)
}

pub(crate) fn normalize_abs_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other @ (Component::Prefix(_) | Component::RootDir | Component::Normal(_)) => {
                normalized.push(other.as_os_str());
            }
        }
    }
    normalized
}

fn extract_path_attrs(attrs: &[Attribute]) -> Vec<PathAttr> {
    let mut out = Vec::new();
    for attr in attrs {
        if path_is_ident(attr.path(), "path") {
            if let Meta::NameValue(nv) = &attr.meta
                && let Some(rel) = path_name_value_str(nv)
            {
                out.push(PathAttr {
                    rel,
                    is_test: false,
                    is_conditional: false,
                });
            }
        } else if path_is_ident(attr.path(), "cfg_attr")
            && let Meta::List(list) = &attr.meta
        {
            visit_cfg_attr_items(
                &list.tokens,
                TestGating::Production,
                &mut |attr_tokens, test_gating| {
                    if let Ok(nv) = syn::parse2::<MetaNameValue>(attr_tokens)
                        && path_is_ident(&nv.path, "path")
                        && let Some(rel) = path_name_value_str(&nv)
                    {
                        out.push(PathAttr {
                            rel,
                            is_test: test_gating.is_test_only(),
                            is_conditional: true,
                        });
                    }
                },
            );
        }
    }
    out
}

fn path_name_value_str(nv: &MetaNameValue) -> Option<String> {
    let Expr::Lit(ExprLit {
        lit: Lit::Str(lit_str),
        ..
    }) = &nv.value
    else {
        return None;
    };
    Some(lit_str.value())
}

/// Classify whether `abs_path` is a Cargo target root for `member`.
pub(crate) fn target_root_kind_for_file(member: &MemberCrate, abs_path: &Path) -> TargetRootKind {
    let abs_canon = fs::canonicalize(abs_path).ok();
    let mut kind = TargetRootKind::None;
    for target in &member.targets {
        let matches = target.src_path == abs_path
            || normalize_abs_path(&target.src_path) == abs_path
            || (abs_canon.is_some() && fs::canonicalize(&target.src_path).ok() == abs_canon);
        if matches {
            if kind == TargetRootKind::None {
                kind = TargetRootKind::Other;
            }
            for target_kind in &target.kinds {
                match target_kind.as_str() {
                    "proc-macro" => return TargetRootKind::ProcMacro,
                    "lib" | "rlib" | "dylib" | "cdylib" | "staticlib" => kind = TargetRootKind::Lib,
                    "bin" if kind != TargetRootKind::Lib => kind = TargetRootKind::Bin,
                    "test" if matches!(kind, TargetRootKind::None | TargetRootKind::Other) => {
                        kind = TargetRootKind::Test;
                    }
                    // Wins over `test`, because `cfg(test)` is not set for an example.
                    "bench" | "example"
                        if matches!(
                            kind,
                            TargetRootKind::None | TargetRootKind::Other | TargetRootKind::Test
                        ) =>
                    {
                        kind = TargetRootKind::BenchExample;
                    }
                    _ => {}
                }
            }
        }
    }
    kind
}
