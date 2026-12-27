//! Resolved Cargo manifest invariant checks for `cargo rsg check`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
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

/// Resolved manifest facts shared with downstream Stage 1 checks.
#[derive(Debug, Default)]
pub(crate) struct ManifestFacts {
    /// Non-publishable, binary-free workspace crates depended on solely via dev-dependencies.
    pub(crate) test_support_crates: HashSet<String>,
    /// Non-exempt workspace crates subject to `ast.no-dyn-trait` (`publish = false` or no library target).
    pub(crate) no_dyn_trait_crates: HashSet<String>,
}

#[derive(Debug, Deserialize)]
struct ResolvedPackage {
    id: String,
    name: String,
    #[serde(default)]
    publish: Option<Vec<String>>,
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
) -> Result<ManifestFacts, CheckError> {
    check_integration_test_targets(ws, diagnostics);
    check_explicit_publish(ws, diagnostics)?;

    let resolved = load_resolved_metadata(manifest_or_dir)?;
    check_default_features(ws, &resolved, diagnostics)?;
    check_workspace_dependency_depth(ws, &resolved, diagnostics);
    let test_support_crates = collect_test_support_crates(ws, &resolved);
    let no_dyn_trait_crates = collect_no_dyn_trait_crates(ws, &resolved);
    Ok(ManifestFacts {
        test_support_crates,
        no_dyn_trait_crates,
    })
}

fn load_resolved_metadata(manifest_or_dir: &Path) -> Result<ResolvedMetadata, CheckError> {
    let mut cmd = Command::new("cargo");
    // Without `--all-features` the resolve graph leaves out optional dependencies that no
    // default feature enables, and the rules that read it would skip them.
    cmd.args(["metadata", "--format-version", "1", "--all-features"]);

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

fn check_explicit_publish(
    ws: &WorkspaceInfo,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), CheckError> {
    for member in &ws.members {
        if member.is_exempt || !member.has_lib_target() {
            continue;
        }

        let raw = fs::read_to_string(&member.manifest_path).map_err(|source| CheckError::Io {
            path: member.manifest_path.clone(),
            source,
        })?;
        let Ok(parsed) = toml::from_str::<toml::Value>(&raw) else {
            continue;
        };

        let has_explicit_publish = parsed
            .get("package")
            .and_then(toml::Value::as_table)
            .and_then(|package| package.get("publish"))
            .is_some_and(|val| match val {
                toml::Value::Boolean(_) | toml::Value::Array(_) => true,
                toml::Value::Table(table) => {
                    table.get("workspace").and_then(toml::Value::as_bool) == Some(true)
                }
                toml::Value::String(_)
                | toml::Value::Integer(_)
                | toml::Value::Float(_)
                | toml::Value::Datetime(_) => false,
            });

        if !has_explicit_publish {
            diagnostics.push(Diagnostic {
                rule: "manifest.explicit-publish".to_owned(),
                severity: Severity::Error,
                path: Some(rel_to_root(&ws.workspace_root, &member.manifest_path)),
                line: None,
                crate_name: Some(member.name.clone()),
                message: format!(
                    "library crate `{}` omits an explicit `publish` setting in Cargo.toml",
                    member.name
                ),
                help: Some(
                    "set `publish = false` for internal libraries or `publish = true` for published crates"
                        .to_owned(),
                ),
            });
        }
    }

    Ok(())
}

#[derive(Debug, Clone, Copy, Default)]
struct DepInheritance {
    from_workspace: bool,
    has_direct: bool,
    overrides_default_true: bool,
}

impl DepInheritance {
    fn is_workspace_only(self) -> bool {
        self.from_workspace && !self.has_direct && !self.overrides_default_true
    }
}

fn load_member_dep_inheritance(
    manifest_path: &Path,
) -> Result<HashMap<String, DepInheritance>, CheckError> {
    let raw = fs::read_to_string(manifest_path).map_err(|source| CheckError::Io {
        path: manifest_path.to_path_buf(),
        source,
    })?;
    let Ok(parsed) = toml::from_str::<toml::Value>(&raw) else {
        return Ok(HashMap::new());
    };

    let mut result: HashMap<String, DepInheritance> = HashMap::new();
    let mut collect_table = |deps_table: &toml::map::Map<String, toml::Value>| {
        for (key, value) in deps_table {
            let entry = result.entry(key.clone()).or_default();
            let Some(table) = value.as_table() else {
                entry.has_direct = true;
                continue;
            };
            let from_workspace = table
                .get("workspace")
                .and_then(toml::Value::as_bool)
                .unwrap_or(false);
            let overrides_default_true = table
                .get("default-features")
                .or_else(|| table.get("default_features"))
                .and_then(toml::Value::as_bool)
                .unwrap_or(false);
            if from_workspace {
                entry.from_workspace = true;
            } else {
                entry.has_direct = true;
            }
            entry.overrides_default_true |= overrides_default_true;
        }
    };

    if let Some(deps) = parsed.get("dependencies").and_then(toml::Value::as_table) {
        collect_table(deps);
    }
    if let Some(targets) = parsed.get("target").and_then(toml::Value::as_table) {
        for target_cfg in targets.values() {
            if let Some(deps) = target_cfg
                .get("dependencies")
                .and_then(toml::Value::as_table)
            {
                collect_table(deps);
            }
        }
    }

    Ok(result)
}

fn check_default_features(
    ws: &WorkspaceInfo,
    resolved: &ResolvedMetadata,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), CheckError> {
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

    let mut workspace_violations: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    for member in &ws.members {
        if member.is_exempt {
            continue;
        }
        let Some(pkg) = pkg_by_name.get(member.name.as_str()) else {
            continue;
        };
        let node = node_by_id.get(pkg.id.as_str()).copied();
        let rel = rel_to_root(&ws.workspace_root, &member.manifest_path);
        let inheritance = if ws.is_single_crate {
            HashMap::new()
        } else {
            load_member_dep_inheritance(&member.manifest_path)?
        };

        for dep in &pkg.dependencies {
            if dep.kind.is_some()
                || !dep.uses_default_features
                || is_allowlisted_dep(dep, &allowlist)
                || !resolved_dep_has_default_feature(dep, node, &pkg_by_id)
            {
                continue;
            }

            let display_name = dep.rename.as_deref().unwrap_or(&dep.name);
            let dep_inherit = inheritance.get(display_name).copied().unwrap_or_default();

            if !ws.is_single_crate && dep_inherit.is_workspace_only() {
                workspace_violations
                    .entry(display_name.to_owned())
                    .or_default()
                    .insert(member.name.clone());
            } else {
                push_member_default_feature_diagnostic(
                    &rel,
                    &member.name,
                    display_name,
                    diagnostics,
                );
            }
        }
    }

    emit_workspace_default_feature_diagnostics(workspace_violations, diagnostics);
    Ok(())
}

fn is_allowlisted_dep(dep: &DeclaredDependency, allowlist: &HashSet<&str>) -> bool {
    allowlist.contains(dep.name.as_str())
        || dep
            .rename
            .as_deref()
            .is_some_and(|alias| allowlist.contains(alias))
}

fn push_member_default_feature_diagnostic(
    rel: &Path,
    crate_name: &str,
    display_name: &str,
    diagnostics: &mut Vec<Diagnostic>,
) {
    diagnostics.push(Diagnostic {
        rule: "manifest.default-features-enabled".to_owned(),
        severity: Severity::Error,
        path: Some(rel.to_path_buf()),
        line: None,
        crate_name: Some(crate_name.to_owned()),
        message: format!(
            "runtime dependency `{display_name}` in crate `{crate_name}` enables default features. Set `default-features = false`"
        ),
        help: Some(
            "set `default-features = false` and opt into required features explicitly, or add to `allow-default-features`"
                .to_owned(),
        ),
    });
}

fn emit_workspace_default_feature_diagnostics(
    workspace_violations: BTreeMap<String, BTreeSet<String>>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for (dep_name, affected_crates) in workspace_violations {
        let crate_list: Vec<&str> = affected_crates.iter().map(String::as_str).collect();
        diagnostics.push(Diagnostic {
            rule: "manifest.default-features-enabled".to_owned(),
            severity: Severity::Error,
            path: Some(PathBuf::from("Cargo.toml")),
            line: None,
            crate_name: None,
            message: format!(
                "workspace dependency `{dep_name}` enables default features (affected crates: {}). Set `default-features = false` in `[workspace.dependencies]`",
                crate_list.join(", ")
            ),
            help: Some(
                "set `default-features = false` in `[workspace.dependencies]` and opt into required features explicitly, or add to `allow-default-features`"
                    .to_owned(),
            ),
        });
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
            return target_pkg
                .features
                .get("default")
                .is_some_and(|items| !items.is_empty());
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
                    "remove a layer so that no chain of workspace dependencies is longer than 3 hops"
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

fn collect_test_support_crates(ws: &WorkspaceInfo, resolved: &ResolvedMetadata) -> HashSet<String> {
    let Some(graph) = resolved.resolve.as_ref() else {
        return HashSet::new();
    };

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

    let mut dev_dependents: HashMap<&str, usize> = HashMap::new();
    let mut non_dev_dependents: HashMap<&str, usize> = HashMap::new();

    for node in &graph.nodes {
        if !member_id_set.contains(node.id.as_str()) {
            continue;
        }
        for dep in &node.deps {
            if dep.pkg == node.id || !member_id_set.contains(dep.pkg.as_str()) {
                continue;
            }
            let dev_only = !dep.dep_kinds.is_empty()
                && dep
                    .dep_kinds
                    .iter()
                    .all(|entry| entry.kind.as_deref() == Some("dev"));
            if dev_only {
                *dev_dependents.entry(dep.pkg.as_str()).or_insert(0) += 1;
            } else {
                *non_dev_dependents.entry(dep.pkg.as_str()).or_insert(0) += 1;
            }
        }
    }

    let mut exempt = HashSet::new();
    for member in &ws.members {
        let Some(pkg) = pkg_by_name.get(member.name.as_str()) else {
            continue;
        };
        let publish_disabled = pkg.publish.as_ref().is_some_and(Vec::is_empty);
        let has_bin_target = member
            .targets
            .iter()
            .any(|target| target.kinds.iter().any(|kind| kind == "bin"));
        let has_dev_dependents = dev_dependents.get(pkg.id.as_str()).copied().unwrap_or(0) > 0;
        let has_non_dev_dependents = non_dev_dependents
            .get(pkg.id.as_str())
            .copied()
            .unwrap_or(0)
            > 0;

        if publish_disabled && !has_bin_target && has_dev_dependents && !has_non_dev_dependents {
            exempt.insert(member.name.clone());
        }
    }

    exempt
}

fn collect_no_dyn_trait_crates(ws: &WorkspaceInfo, resolved: &ResolvedMetadata) -> HashSet<String> {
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

    let mut restricted = HashSet::new();
    for member in &ws.members {
        if member.is_exempt {
            continue;
        }
        if !member.has_lib_target() {
            restricted.insert(member.name.clone());
            continue;
        }
        if let Some(pkg) = pkg_by_name.get(member.name.as_str())
            && pkg.publish.as_ref().is_some_and(Vec::is_empty)
        {
            restricted.insert(member.name.clone());
        }
    }

    restricted
}
