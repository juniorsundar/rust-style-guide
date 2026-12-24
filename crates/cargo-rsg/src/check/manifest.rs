//! Resolved Cargo manifest invariant checks for `cargo rsg check`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::process::Command;

use serde::Deserialize;

use crate::check::types::{CheckError, Diagnostic, Severity};
use crate::reconcile::rel_to_root;
use crate::workspace::WorkspaceInfo;

/// Maximum permitted directed dependency hops between workspace members.
const MAX_WORKSPACE_DEP_HOPS: usize = 3;

#[derive(Debug, Deserialize)]
struct ResolvedMetadata {
    workspace_members: Vec<String>,
    packages: Vec<ResolvedPackage>,
    resolve: Option<ResolveGraph>,
}

#[derive(Debug, Deserialize)]
struct ResolvedPackage {
    id: String,
    name: String,
    #[serde(default)]
    features: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    dependencies: Vec<DeclaredDependency>,
}

#[derive(Debug, Deserialize)]
struct DeclaredDependency {
    name: String,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default = "default_true")]
    uses_default_features: bool,
    #[serde(default)]
    rename: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ResolveGraph {
    nodes: Vec<ResolveNode>,
}

#[derive(Debug, Deserialize)]
struct ResolveNode {
    id: String,
    #[serde(default)]
    deps: Vec<ResolveNodeDep>,
}

#[derive(Debug, Deserialize)]
struct ResolveNodeDep {
    pkg: String,
    #[serde(default)]
    dep_kinds: Vec<ResolveDepKind>,
}

#[derive(Debug, Deserialize)]
struct ResolveDepKind {
    #[serde(default)]
    kind: Option<String>,
}

const fn default_true() -> bool {
    true
}

/// Run all Cargo manifest invariant checks using resolved Cargo metadata.
pub(crate) fn check_manifests(
    manifest_or_dir: &Path,
    ws: &WorkspaceInfo,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), CheckError> {
    check_integration_test_targets(ws, diagnostics);

    let resolved = load_resolved_metadata(manifest_or_dir)?;
    check_default_features(ws, &resolved, diagnostics);
    check_workspace_dependency_depth(ws, &resolved, diagnostics);
    Ok(())
}

fn load_resolved_metadata(manifest_or_dir: &Path) -> Result<ResolvedMetadata, CheckError> {
    let mut cmd = Command::new("cargo");
    cmd.args(["metadata", "--format-version", "1"]);

    if manifest_or_dir.is_file() {
        cmd.arg("--manifest-path").arg(manifest_or_dir);
    } else {
        cmd.current_dir(manifest_or_dir);
    }

    let output = cmd.output().map_err(CheckError::CargoSpawn)?;
    if !output.status.success() {
        return Err(CheckError::CargoFailed {
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        });
    }

    let parsed: ResolvedMetadata = serde_json::from_slice(&output.stdout)?;
    Ok(parsed)
}

fn check_integration_test_targets(ws: &WorkspaceInfo, diagnostics: &mut Vec<Diagnostic>) {
    for member in &ws.members {
        if member.is_exempt {
            continue;
        }

        let test_targets: Vec<&str> = member
            .targets
            .iter()
            .filter(|target| target.kinds.iter().any(|kind| kind == "test"))
            .map(|target| target.name.as_str())
            .collect();

        if test_targets.len() > 1 {
            diagnostics.push(Diagnostic {
                rule: "manifest.multiple-integration-tests".to_owned(),
                severity: Severity::Error,
                path: Some(rel_to_root(&ws.workspace_root, &member.manifest_path)),
                line: None,
                crate_name: Some(member.name.clone()),
                message: format!(
                    "crate `{}` has {} integration test targets ({}). At most 1 is permitted",
                    member.name,
                    test_targets.len(),
                    test_targets.join(", ")
                ),
                help: Some(
                    "consolidate integration tests into a single target (`tests/integration/main.rs`)"
                        .to_owned(),
                ),
            });
        }
    }
}

fn check_default_features(
    ws: &WorkspaceInfo,
    resolved: &ResolvedMetadata,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let pkg_by_id: HashMap<&str, &ResolvedPackage> = resolved
        .packages
        .iter()
        .map(|pkg| (pkg.id.as_str(), pkg))
        .collect();
    let member_id_set: HashSet<&str> = resolved
        .workspace_members
        .iter()
        .map(String::as_str)
        .collect();
    let pkg_by_name: HashMap<&str, &ResolvedPackage> = resolved
        .packages
        .iter()
        .filter(|pkg| member_id_set.contains(pkg.id.as_str()))
        .map(|pkg| (pkg.name.as_str(), pkg))
        .collect();
    let node_by_id: HashMap<&str, &ResolveNode> =
        resolved.resolve.as_ref().map_or_default(|graph| {
            graph
                .nodes
                .iter()
                .map(|node| (node.id.as_str(), node))
                .collect()
        });

    let allowlist: HashSet<&str> = ws
        .metadata
        .allow_default_features
        .iter()
        .map(String::as_str)
        .collect();

    for member in &ws.members {
        if member.is_exempt {
            continue;
        }
        let Some(pkg) = pkg_by_name.get(member.name.as_str()) else {
            continue;
        };
        let node = node_by_id.get(pkg.id.as_str()).copied();
        let rel = rel_to_root(&ws.workspace_root, &member.manifest_path);

        for dep in &pkg.dependencies {
            if dep.kind.is_some() || !dep.uses_default_features {
                continue;
            }
            if allowlist.contains(dep.name.as_str())
                || dep
                    .rename
                    .as_deref()
                    .is_some_and(|alias| allowlist.contains(alias))
            {
                continue;
            }

            let dep_has_default = resolved_dep_has_default_feature(dep, node, &pkg_by_id);
            if dep_has_default {
                let display_name = dep.rename.as_deref().unwrap_or(&dep.name);
                diagnostics.push(Diagnostic {
                    rule: "manifest.default-features-enabled".to_owned(),
                    severity: Severity::Error,
                    path: Some(rel.clone()),
                    line: None,
                    crate_name: Some(member.name.clone()),
                    message: format!(
                        "runtime dependency `{display_name}` in crate `{}` enables default features. Set `default-features = false`",
                        member.name
                    ),
                    help: Some(
                        "set `default-features = false` and opt into required features explicitly, or add to `allow-default-features`"
                            .to_owned(),
                    ),
                });
            }
        }
    }
}

fn resolved_dep_has_default_feature(
    dep: &DeclaredDependency,
    node: Option<&ResolveNode>,
    pkg_by_id: &HashMap<&str, &ResolvedPackage>,
) -> bool {
    let Some(node) = node else {
        return false;
    };

    for resolved_dep in &node.deps {
        if !is_normal_dep(&resolved_dep.dep_kinds) {
            continue;
        }
        if let Some(target_pkg) = pkg_by_id.get(resolved_dep.pkg.as_str())
            && target_pkg.name == dep.name
        {
            return target_pkg.features.contains_key("default");
        }
    }

    false
}

fn check_workspace_dependency_depth(
    ws: &WorkspaceInfo,
    resolved: &ResolvedMetadata,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let Some(graph) = resolved.resolve.as_ref() else {
        return;
    };

    let member_id_set: HashSet<&str> = resolved
        .workspace_members
        .iter()
        .map(String::as_str)
        .collect();
    let name_by_id: HashMap<&str, &str> = resolved
        .packages
        .iter()
        .filter(|pkg| member_id_set.contains(pkg.id.as_str()))
        .map(|pkg| (pkg.id.as_str(), pkg.name.as_str()))
        .collect();
    let id_by_name: HashMap<&str, &str> =
        name_by_id.iter().map(|(&id, &name)| (name, id)).collect();

    let mut adj: HashMap<&str, Vec<&str>> = HashMap::new();
    for node in &graph.nodes {
        if !member_id_set.contains(node.id.as_str()) {
            continue;
        }
        let mut neighbors: Vec<&str> = node
            .deps
            .iter()
            .filter(|dep| member_id_set.contains(dep.pkg.as_str()) && is_normal_dep(&dep.dep_kinds))
            .map(|dep| dep.pkg.as_str())
            .collect();
        neighbors.sort_unstable();
        neighbors.dedup();
        adj.insert(node.id.as_str(), neighbors);
    }

    let mut memo: HashMap<&str, Vec<&str>> = HashMap::new();
    for member in &ws.members {
        if member.is_exempt {
            continue;
        }
        let Some(&start_id) = id_by_name.get(member.name.as_str()) else {
            continue;
        };
        let mut visiting = HashSet::new();
        let chain = longest_chain(start_id, &adj, &mut visiting, &mut memo);
        let hops = chain.len().saturating_sub(1);
        if hops > MAX_WORKSPACE_DEP_HOPS {
            let names: Vec<&str> = chain
                .iter()
                .filter_map(|id| name_by_id.get(id).copied())
                .collect();
            diagnostics.push(Diagnostic {
                rule: "manifest.workspace-dependency-depth".to_owned(),
                severity: Severity::Error,
                path: Some(rel_to_root(&ws.workspace_root, &member.manifest_path)),
                line: None,
                crate_name: Some(member.name.clone()),
                message: format!(
                    "workspace dependency chain from `{}` has {hops} hops (max {MAX_WORKSPACE_DEP_HOPS}): {}",
                    member.name,
                    names.join(" -> ")
                ),
                help: Some(
                    "flatten workspace crate layers so directed internal dependency chains stay at most 3 hops"
                        .to_owned(),
                ),
            });
        }
    }
}

fn longest_chain<'a>(
    node: &'a str,
    adj: &HashMap<&'a str, Vec<&'a str>>,
    visiting: &mut HashSet<&'a str>,
    memo: &mut HashMap<&'a str, Vec<&'a str>>,
) -> Vec<&'a str> {
    if let Some(cached) = memo.get(node) {
        return cached.clone();
    }

    if !visiting.insert(node) {
        return vec![node];
    }

    let mut best_tail: Vec<&'a str> = Vec::new();
    if let Some(neighbors) = adj.get(node) {
        for &next in neighbors {
            let candidate = longest_chain(next, adj, visiting, memo);
            if candidate.len() > best_tail.len() {
                best_tail = candidate;
            }
        }
    }

    visiting.remove(node);
    let mut result = Vec::with_capacity(1 + best_tail.len());
    result.push(node);
    result.extend(best_tail);
    memo.insert(node, result.clone());
    result
}

fn is_normal_dep(dep_kinds: &[ResolveDepKind]) -> bool {
    dep_kinds.is_empty() || dep_kinds.iter().any(|entry| entry.kind.is_none())
}
