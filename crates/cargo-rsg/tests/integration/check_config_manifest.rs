//! Offline CLI integration tests for `cargo rsg check` config, profile, and manifest guardrails.

use std::path::Path;

use serde_json::Value;
use tempfile::tempdir;

use crate::support::{read_file, run_rsg, write_file};

fn check_json(dir: &Path) -> (bool, Value) {
    let output = run_rsg(dir, &["check", "--format", "json"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let json: Value = serde_json::from_str(&stdout).expect("valid JSON from cargo rsg check");
    (output.status.success(), json)
}

fn rule_ids(report: &Value) -> Vec<String> {
    report["diagnostics"]
        .as_array()
        .expect("diagnostics array")
        .iter()
        .filter_map(|diag| diag["rule"].as_str().map(str::to_owned))
        .collect()
}

fn setup_vendor_deps(root: &Path) {
    write_file(
        root,
        "vendor/dep-with-default/Cargo.toml",
        r#"[package]
name = "dep-with-default"
version = "0.1.0"
edition = "2024"
publish = false

[features]
default = ["std"]
std = []
"#,
    );
    write_file(root, "vendor/dep-with-default/src/lib.rs", "//! Fixture.\n");

    write_file(
        root,
        "vendor/dep-no-default/Cargo.toml",
        r#"[package]
name = "dep-no-default"
version = "0.1.0"
edition = "2024"
publish = false
"#,
    );
    write_file(root, "vendor/dep-no-default/src/lib.rs", "//! Fixture.\n");

    write_file(
        root,
        "vendor/dep-allowlisted/Cargo.toml",
        r#"[package]
name = "dep-allowlisted"
version = "0.1.0"
edition = "2024"
publish = false

[features]
default = ["std"]
std = []
"#,
    );
    write_file(root, "vendor/dep-allowlisted/src/lib.rs", "//! Fixture.\n");
}

fn setup_workspace_members(root: &Path) {
    write_file(
        root,
        "crates/core-lib/Cargo.toml",
        r#"[package]
name = "core-lib"
version = "0.1.0"
edition = "2024"
publish = false

[dependencies]
dep-with-default = { path = "../../vendor/dep-with-default", default-features = false }
dep-no-default = { path = "../../vendor/dep-no-default" }
dep-allowlisted = { path = "../../vendor/dep-allowlisted" }

[dev-dependencies]
dep-with-default = { path = "../../vendor/dep-with-default" }

[package.metadata.rust-style-guide]
profiles = ["library"]
"#,
    );
    write_file(
        root,
        "crates/core-lib/src/lib.rs",
        "//! Core library.\n\n/// Return the answer.\npub fn answer() -> u32 {\n    42\n}\n",
    );
    write_file(
        root,
        "crates/core-lib/tests/integration.rs",
        "#![cfg(test)]\n#[test]\nfn smoke() {\n    assert_eq!(core_lib::answer(), 42);\n}\n",
    );

    write_file(
        root,
        "crates/svc-async/Cargo.toml",
        r#"[package]
name = "svc-async"
version = "0.1.0"
edition = "2024"
publish = false

[dependencies]
core-lib = { path = "../core-lib" }

[package.metadata.rust-style-guide]
profiles = ["async"]
"#,
    );
    write_file(
        root,
        "crates/svc-async/src/lib.rs",
        "//! Async service.\n\npub fn run() -> u32 {\n    core_lib::answer()\n}\n",
    );

    write_file(
        root,
        "crates/legacy-exempt/Cargo.toml",
        r#"[package]
name = "legacy-exempt"
version = "0.1.0"
edition = "2024"
publish = false

[dependencies]
dep-with-default = { path = "../../vendor/dep-with-default" }

[lints]
"#,
    );
    write_file(root, "crates/legacy-exempt/src/lib.rs", "//! Legacy.\n");
    write_file(root, "crates/legacy-exempt/tests/one.rs", "//! Test.\n");
    write_file(root, "crates/legacy-exempt/tests/two.rs", "//! Test.\n");
}

/// Create a clean multi-crate workspace with `init` + `sync` already applied.
fn setup_clean_workspace(root: &Path) {
    setup_vendor_deps(root);
    setup_workspace_members(root);
    write_file(
        root,
        "Cargo.toml",
        r#"[workspace]
members = ["crates/core-lib", "crates/svc-async", "crates/legacy-exempt"]
resolver = "2"

[workspace.metadata.rust-style-guide]
allow-default-features = ["dep-allowlisted"]

[[workspace.metadata.rust-style-guide.exempt-crates]]
name = "legacy-exempt"
reason = "legacy crate scheduled for Q3 migration"

[workspace.metadata.rust-style-guide.clippy]
disallowed-names = ["temp_val"]
"#,
    );

    let version = env!("CARGO_PKG_VERSION");
    write_file(
        root,
        ".github/workflows/ci.yml",
        &format!(
            "jobs:\n  check:\n    uses: juniorsundar/rust-style-guide/.github/workflows/check.yml@v{version}\n"
        ),
    );

    let init = run_rsg(root, &["init"]);
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );
}

#[test]
fn clean_workspace_passes_human_and_json_and_reports_exempt_crates() {
    let dir = tempdir().expect("tempdir");
    setup_clean_workspace(dir.path());

    let human = run_rsg(dir.path(), &["check"]);
    assert!(
        human.status.success(),
        "expected clean workspace to pass:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&human.stdout),
        String::from_utf8_lossy(&human.stderr)
    );
    let human_stdout = String::from_utf8_lossy(&human.stdout);
    assert!(human_stdout.contains("exempt crates (1):"));
    assert!(human_stdout.contains("legacy-exempt: legacy crate scheduled for Q3 migration"));
    assert!(human_stdout.contains("cargo-rsg check: passed (0 errors)"));

    let (passed, json) = check_json(dir.path());
    assert!(passed);
    assert_eq!(json["passed"], Value::Bool(true));
    assert_eq!(json["diagnostics"].as_array().expect("array").len(), 0);
    assert_eq!(json["exempt_crates"][0]["name"], "legacy-exempt");
}

#[test]
fn detects_version_workflow_toolchain_and_managed_config_drift() {
    let dir = tempdir().expect("tempdir");
    setup_clean_workspace(dir.path());

    // 1. Mismatched version + drifted workspace lint.
    let root_toml = read_file(dir.path(), "Cargo.toml")
        .replace(
            &format!("version = \"{}\"", env!("CARGO_PKG_VERSION")),
            "version = \"0.0.1\"",
        )
        .replace("unwrap_used = \"deny\"", "unwrap_used = \"allow\"");
    write_file(dir.path(), "Cargo.toml", &root_toml);

    // 2. Mismatched reusable workflow tag.
    write_file(
        dir.path(),
        ".github/workflows/ci.yml",
        "jobs:\n  check:\n    uses: juniorsundar/rust-style-guide/.github/workflows/check.yml@v0.0.1\n",
    );

    // 3. Floating toolchain channel + missing clippy component.
    write_file(
        dir.path(),
        "rust-toolchain.toml",
        "[toolchain]\nchannel = \"stable\"\ncomponents = [\"rustfmt\"]\n",
    );

    // 4. Member missing workspace lint inheritance.
    let member_toml = read_file(dir.path(), "crates/core-lib/Cargo.toml")
        .replace("[lints]\nworkspace = true\n", "");
    write_file(dir.path(), "crates/core-lib/Cargo.toml", &member_toml);

    // 5. Drifted rustfmt.toml and root clippy.toml.
    write_file(
        dir.path(),
        "rustfmt.toml",
        "style_edition = \"2021\"\nnewline_style = \"Windows\"\nuse_field_init_shorthand = false\n",
    );
    let root_clippy = read_file(dir.path(), "clippy.toml").replace("\"temp_val\"", "\"other\"");
    write_file(dir.path(), "clippy.toml", &root_clippy);

    let (passed, json) = check_json(dir.path());
    assert!(!passed);
    let rules = rule_ids(&json);
    for expected in [
        "config.version-mismatch",
        "config.workflow-tag-mismatch",
        "config.toolchain-floating-channel",
        "config.toolchain-missing-component",
        "config.workspace-lints-drift",
        "config.member-lints-not-inherited",
        "config.rustfmt-drift",
        "config.clippy-drift",
    ] {
        assert!(
            rules.iter().any(|rule| rule == expected),
            "expected rule `{expected}` in {rules:?}"
        );
    }

    // Also verify below-baseline toolchain channel specifically.
    write_file(
        dir.path(),
        "rust-toolchain.toml",
        "[toolchain]\nchannel = \"1.80.0\"\ncomponents = [\"rustfmt\", \"clippy\"]\n",
    );
    let (_, json_below) = check_json(dir.path());
    let rules_below = rule_ids(&json_below);
    assert!(
        rules_below
            .iter()
            .any(|rule| rule == "config.toolchain-below-baseline"),
        "expected `config.toolchain-below-baseline` in {rules_below:?}"
    );
}

#[test]
fn detects_profile_block_and_crate_local_clippy_drift() {
    let dir = tempdir().expect("tempdir");
    setup_clean_workspace(dir.path());

    // Drift crate-root profile block in core-lib.
    let drifted_lib =
        read_file(dir.path(), "crates/core-lib/src/lib.rs").replace("missing_docs,\n", "");
    write_file(dir.path(), "crates/core-lib/src/lib.rs", &drifted_lib);

    // Drop a Universal Core disallowed name from async crate-local clippy.toml.
    let drifted_local_clippy =
        read_file(dir.path(), "crates/svc-async/clippy.toml").replace("\"temp_val\"", "\"other\"");
    write_file(
        dir.path(),
        "crates/svc-async/clippy.toml",
        &drifted_local_clippy,
    );

    let (passed, json) = check_json(dir.path());
    assert!(!passed);
    let rules = rule_ids(&json);
    assert!(rules.iter().any(|rule| rule == "profile.block-drift"));
    assert!(rules.iter().any(|rule| rule == "profile.clippy-drift"));
}

#[test]
fn detects_manifest_invariants_test_targets_default_features_and_dep_depth() {
    let dir = tempdir().expect("tempdir");
    setup_clean_workspace(dir.path());

    // 1. Second integration test target in core-lib.
    write_file(
        dir.path(),
        "crates/core-lib/tests/second.rs",
        "#[test]\nfn second() {}\n",
    );

    // 2. Runtime dependency with `default` feature omitting `default-features = false`.
    let bad_member = read_file(dir.path(), "crates/core-lib/Cargo.toml").replace(
        "dep-with-default = { path = \"../../vendor/dep-with-default\", default-features = false }",
        "dep-with-default = { path = \"../../vendor/dep-with-default\" }",
    );
    write_file(dir.path(), "crates/core-lib/Cargo.toml", &bad_member);

    let (passed, json) = check_json(dir.path());
    assert!(!passed);
    let rules = rule_ids(&json);
    assert!(
        rules
            .iter()
            .any(|rule| rule == "manifest.multiple-integration-tests"),
        "expected `manifest.multiple-integration-tests` in {rules:?}"
    );
    assert!(
        rules
            .iter()
            .any(|rule| rule == "manifest.default-features-enabled"),
        "expected `manifest.default-features-enabled` in {rules:?}"
    );
}

#[test]
fn default_features_check_covers_optional_dependencies() {
    let dir = tempdir().expect("tempdir");
    setup_clean_workspace(dir.path());

    // No default feature of `core-lib` enables the dependency.
    let optional_member = read_file(dir.path(), "crates/core-lib/Cargo.toml").replace(
        "dep-with-default = { path = \"../../vendor/dep-with-default\", default-features = false }",
        "dep-with-default = { path = \"../../vendor/dep-with-default\", optional = true }",
    );
    write_file(dir.path(), "crates/core-lib/Cargo.toml", &optional_member);

    let (passed, json) = check_json(dir.path());
    assert!(!passed);
    let rules = rule_ids(&json);
    assert!(
        rules
            .iter()
            .any(|rule| rule == "manifest.default-features-enabled"),
        "expected `manifest.default-features-enabled` in {rules:?}"
    );
}

#[test]
fn enforces_max_three_workspace_dependency_hops() {
    let dir = tempdir().expect("tempdir");

    // 5 crates: a -> b -> c -> d -> e (4 hops from `a`, 3 hops from `b`).
    write_file(
        dir.path(),
        "Cargo.toml",
        r#"[workspace]
members = ["crates/a", "crates/b", "crates/c", "crates/d", "crates/e"]
resolver = "2"
"#,
    );

    let chain = [
        ("a", Some("b")),
        ("b", Some("c")),
        ("c", Some("d")),
        ("d", Some("e")),
        ("e", None),
    ];
    for (name, dep) in chain {
        let deps = dep.map_or_else(String::new, |target| {
            format!("\n[dependencies]\n{target} = {{ path = \"../{target}\" }}\n")
        });
        write_file(
            dir.path(),
            &format!("crates/{name}/Cargo.toml"),
            &format!(
                "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n{deps}"
            ),
        );
        write_file(dir.path(), &format!("crates/{name}/src/lib.rs"), "");
    }

    let init = run_rsg(dir.path(), &["init"]);
    assert!(init.status.success());

    let (passed, json) = check_json(dir.path());
    assert!(!passed);
    let depth_diags: Vec<&Value> = json["diagnostics"]
        .as_array()
        .expect("diagnostics")
        .iter()
        .filter(|diag| diag["rule"] == "manifest.workspace-dependency-depth")
        .collect();
    assert_eq!(
        depth_diags.len(),
        1,
        "only `a` (4 hops) should exceed the 3-hop limit; `b` (3 hops) must pass: {depth_diags:?}"
    );
    assert_eq!(depth_diags[0]["crate_name"], "a");
}

fn seed_workspace_default_features_fixture(root: &Path) {
    let vendors = [
        ("empty-default", "default = []\nextra = []\n"),
        ("real-default", "default = [\"std\"]\nstd = []\n"),
        ("local-override", "default = [\"std\"]\nstd = []\n"),
    ];
    for (name, features) in vendors {
        write_file(
            root,
            &format!("vendor/{name}/Cargo.toml"),
            &format!(
                "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[features]\n{features}"
            ),
        );
        write_file(root, &format!("vendor/{name}/src/lib.rs"), "");
    }

    write_file(
        root,
        "Cargo.toml",
        r#"[workspace]
members = ["crates/alpha", "crates/beta", "crates/legacy"]
resolver = "3"

[workspace.dependencies]
empty-default = { path = "vendor/empty-default" }
real-default = { path = "vendor/real-default" }
local-override = { path = "vendor/local-override", default-features = false }
"#,
    );

    let members = [
        (
            "alpha",
            "empty-default = { workspace = true }\nreal-default = { workspace = true }\nlocal-override = { workspace = true }\n",
        ),
        (
            "beta",
            "empty-default = { workspace = true }\nreal-default = { workspace = true }\nlocal-override = { workspace = true, default-features = true }\n",
        ),
        ("legacy", "real-default = { workspace = true }\n"),
    ];
    for (name, deps) in members {
        write_file(
            root,
            &format!("crates/{name}/Cargo.toml"),
            &format!(
                "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\n{deps}"
            ),
        );
        write_file(root, &format!("crates/{name}/src/lib.rs"), "");
    }
}

#[test]
fn default_features_ignores_empty_default_and_deduplicates_workspace_deps() {
    let dir = tempdir().expect("tempdir");
    seed_workspace_default_features_fixture(dir.path());

    let init = run_rsg(dir.path(), &["init"]);
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    let root_toml = read_file(dir.path(), "Cargo.toml").replace(
        "[workspace.metadata.rust-style-guide]",
        "[workspace.metadata.rust-style-guide]\nexempt-crates = [{ name = \"legacy\", reason = \"migration\" }]",
    );
    write_file(dir.path(), "Cargo.toml", &root_toml);

    let output = run_rsg(dir.path(), &["check", "--quick", "--format", "json"]);
    assert!(!output.status.success());
    let json: Value = serde_json::from_slice(&output.stdout).expect("valid JSON");
    let df_diags: Vec<&Value> = json["diagnostics"]
        .as_array()
        .expect("diagnostics")
        .iter()
        .filter(|diag| diag["rule"] == "manifest.default-features-enabled")
        .collect();

    assert_eq!(
        df_diags.len(),
        2,
        "expected exactly 1 root diagnostic for `real-default` and 1 member diagnostic for `local-override`: {df_diags:#?}"
    );

    let root_diag = df_diags
        .iter()
        .find(|diag| diag["path"] == "Cargo.toml")
        .expect("expected deduplicated root Cargo.toml diagnostic");
    assert!(root_diag["crate_name"].is_null());
    let root_msg = root_diag["message"].as_str().expect("message");
    assert!(
        root_msg.contains("real-default")
            && root_msg.contains("alpha")
            && root_msg.contains("beta")
            && !root_msg.contains("legacy"),
        "unexpected root diagnostic message: {root_msg}"
    );

    let member_diag = df_diags
        .iter()
        .find(|diag| diag["path"] == "crates/beta/Cargo.toml")
        .expect("expected member diagnostic for local override");
    assert_eq!(member_diag["crate_name"], "beta");
    let member_msg = member_diag["message"].as_str().expect("message");
    assert!(
        member_msg.contains("local-override"),
        "unexpected member diagnostic message: {member_msg}"
    );
}
