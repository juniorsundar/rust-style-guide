//! Offline CLI integration tests for how `mod` paths and shared files map to production crates.

use std::path::Path;

use serde_json::Value;
use tempfile::TempDir;

use crate::support::{read_file, run_rsg, write_file};

fn init_workspace(dir: &Path) {
    let init = run_rsg(dir, &["init"]);
    assert!(
        init.status.success(),
        "cargo rsg init failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&init.stdout),
        String::from_utf8_lossy(&init.stderr)
    );
}

fn check_json(dir: &Path) -> (bool, Value) {
    let output = run_rsg(
        dir,
        &["check", "--quick", "--fail-fast", "--format", "json"],
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: Value = serde_json::from_str(&stdout).expect("valid JSON from cargo rsg check");
    (output.status.success(), parsed)
}

fn diagnostics(json: &Value) -> &[Value] {
    json["diagnostics"]
        .as_array()
        .expect("diagnostics array")
        .as_slice()
}

fn has_diag(json: &Value, rule: &str, path: &str) -> bool {
    diagnostics(json)
        .iter()
        .any(|d| d["rule"].as_str() == Some(rule) && d["path"].as_str() == Some(path))
}

fn has_crate_diag(json: &Value, rule: &str, crate_name: &str, path: &str) -> bool {
    diagnostics(json).iter().any(|d| {
        d["rule"].as_str() == Some(rule)
            && d["crate_name"].as_str() == Some(crate_name)
            && d["path"].as_str() == Some(path)
    })
}

fn suppression_paths(json: &Value, bucket: &str) -> Vec<String> {
    json["suppressions"][bucket]
        .as_array()
        .expect("suppression bucket array")
        .iter()
        .map(|entry| entry["path"].as_str().expect("suppression path").to_owned())
        .collect()
}

fn write_cfg_attr_path_fixture(root: &Path) {
    write_file(
        root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/prod_cfg_path\", \"crates/test_cfg_path\"]\nresolver = \"3\"\n",
    );

    // Crate 1: nested `r#cfg_attr` + `r#path` with a non-test predicate, plus default fallback file.
    write_file(
        root,
        "crates/prod_cfg_path/Cargo.toml",
        "[package]\nname = \"prod_cfg_path\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    write_file(
        root,
        "crates/prod_cfg_path/src/lib.rs",
        "#[r#cfg_attr(all(), cfg_attr(not(windows), r#path = \"../alt/unix_mod.rs\"))]\npub mod target;\n",
    );
    write_file(
        root,
        "crates/prod_cfg_path/src/target.rs",
        "#[expect(dead_code, reason = \"default fallback\")]\nfn default_helper() {}\n\npub fn fallback() -> u32 {\n    1\n}\n",
    );
    write_file(
        root,
        "crates/prod_cfg_path/alt/unix_mod.rs",
        "#[expect(dead_code, reason = \"unix path\")]\nfn unix_helper() {}\n\npub async fn unix_async() {\n    core::future::ready(()).await;\n}\n",
    );

    // Crate 2: `cfg_attr(test, path = ...)` loads test-only file while default remains production.
    write_file(
        root,
        "crates/test_cfg_path/Cargo.toml",
        "[package]\nname = \"test_cfg_path\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    write_file(
        root,
        "crates/test_cfg_path/src/lib.rs",
        "#[cfg_attr(test, path = \"../alt/test_impl.rs\")]\npub mod backend;\n",
    );
    write_file(
        root,
        "crates/test_cfg_path/src/backend.rs",
        "#[expect(dead_code, reason = \"prod default\")]\nfn prod_helper() {}\n\npub fn ok() -> u32 {\n    1\n}\n",
    );
    write_file(
        root,
        "crates/test_cfg_path/alt/test_impl.rs",
        "#[expect(dead_code, reason = \"test cfg_attr path\")]\nasync fn mock_async() {\n    core::future::ready(()).await;\n}\n",
    );
}

#[test]
fn cfg_attr_path_follows_nested_raw_default_and_test_only_targets() {
    let tmp = TempDir::new().expect("tempdir");
    write_cfg_attr_path_fixture(tmp.path());
    init_workspace(tmp.path());

    let (passed, json) = check_json(tmp.path());
    assert!(!passed, "expected prod_cfg_path async violation to fail");

    assert!(
        has_diag(
            &json,
            "profile.async-required",
            "crates/prod_cfg_path/alt/unix_mod.rs"
        ),
        "expected async-required on cfg_attr path file; diagnostics: {:?}",
        diagnostics(&json)
    );
    assert!(
        !diagnostics(&json).iter().any(|d| {
            d["rule"].as_str() == Some("profile.async-required")
                && d["crate_name"].as_str() == Some("test_cfg_path")
        }),
        "cfg_attr(test, path = ...) must not trigger profile.async-required; diagnostics: {:?}",
        diagnostics(&json)
    );

    let prod = suppression_paths(&json, "production");
    let test = suppression_paths(&json, "test");
    assert!(
        prod.contains(&"crates/prod_cfg_path/alt/unix_mod.rs".to_owned()),
        "expected unix_mod.rs in production suppressions: {prod:?}"
    );
    assert!(
        prod.contains(&"crates/prod_cfg_path/src/target.rs".to_owned()),
        "expected default fallback target.rs in production suppressions: {prod:?}"
    );
    assert!(
        prod.contains(&"crates/test_cfg_path/src/backend.rs".to_owned()),
        "expected default backend.rs in production suppressions: {prod:?}"
    );
    assert!(
        test.contains(&"crates/test_cfg_path/alt/test_impl.rs".to_owned()),
        "expected test_impl.rs in test suppressions: {test:?}"
    );
    assert!(
        !prod.contains(&"crates/test_cfg_path/alt/test_impl.rs".to_owned()),
        "test_impl.rs must not be in production suppressions: {prod:?}"
    );
}

fn write_cross_member_fixture(outer: &Path) -> std::path::PathBuf {
    let ws = outer.join("ws");
    write_file(
        &ws,
        "Cargo.toml",
        r#"[workspace]
members = [".", "tests/nested", "crates/alpha", "crates/beta"]
resolver = "3"

[package]
name = "root_pkg"
version = "0.1.0"
edition = "2024"
publish = false
"#,
    );
    write_file(&ws, "src/lib.rs", "pub fn root_ok() -> u32 {\n    1\n}\n");

    // Nested workspace member located inside root_pkg's `tests/` directory.
    write_file(
        &ws,
        "tests/nested/Cargo.toml",
        "[package]\nname = \"nested_member\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    write_file(&ws, "tests/nested/src/lib.rs", "pub mod utils;\n");
    write_file(
        &ws,
        "tests/nested/src/utils.rs",
        "#[expect(dead_code, reason = \"nested member\")]\nfn nested_helper() {}\n\npub fn nested_val() -> u32 {\n    2\n}\n",
    );

    // File genuinely outside every workspace member (including root_pkg), loaded by `alpha` and `beta`.
    write_file(
        outer,
        "outside/shared_async.rs",
        "#[expect(dead_code, reason = \"outside shared\")]\nfn shared_internal() {}\n\npub async fn shared_work() {\n    core::future::ready(()).await;\n}\n",
    );

    // `alpha` loads `../outside/shared_async.rs` and owns `tests/shared_mod.rs` (which `beta` loads in prod).
    write_file(
        &ws,
        "crates/alpha/Cargo.toml",
        "[package]\nname = \"alpha\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    write_file(
        &ws,
        "crates/alpha/src/lib.rs",
        "#[path = \"../../../../outside/shared_async.rs\"]\npub mod shared_async;\n",
    );
    write_file(
        &ws,
        "crates/alpha/tests/shared_mod.rs",
        "#[expect(dead_code, reason = \"alpha test file used by beta prod\")]\nfn cross_internal() {}\n\npub fn cross_val() -> u32 {\n    3\n}\n",
    );

    // `beta` loads `../outside/shared_async.rs` AND `crates/alpha/tests/shared_mod.rs` in production.
    write_file(
        &ws,
        "crates/beta/Cargo.toml",
        "[package]\nname = \"beta\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    write_file(
        &ws,
        "crates/beta/src/lib.rs",
        "#[path = \"../../../../outside/shared_async.rs\"]\npub mod shared_async;\n#[path = \"../../alpha/tests/shared_mod.rs\"]\npub mod shared_mod;\n",
    );
    ws
}

#[test]
fn cross_member_shared_files_deduplicate_preserve_owner_and_enforce_async_on_all_consumers() {
    let tmp = TempDir::new().expect("tempdir");
    let ws = write_cross_member_fixture(tmp.path());
    init_workspace(&ws);

    let (passed, json) = check_json(&ws);
    assert!(
        !passed,
        "expected grab-bag and async diagnostics to fail check"
    );

    // `tests/nested/src/utils.rs` must be reported once, owned by `nested_member` (not `root_pkg`).
    let utils_diags: Vec<&Value> = diagnostics(&json)
        .iter()
        .filter(|d| {
            d["rule"].as_str() == Some("source.grab-bag-name")
                && d["path"].as_str() == Some("tests/nested/src/utils.rs")
        })
        .collect();
    assert_eq!(
        utils_diags.len(),
        1,
        "nested member file must not be duplicated by root_pkg walk: {utils_diags:?}"
    );
    assert_eq!(utils_diags[0]["crate_name"].as_str(), Some("nested_member"));

    let outside_path = std::fs::canonicalize(tmp.path().join("outside/shared_async.rs"))
        .expect("canonical outside path");
    let outside_str = outside_path.to_string_lossy();

    // Both `alpha` and `beta` compile `outside/shared_async.rs` in production, so both need `async`.
    assert!(
        has_crate_diag(&json, "profile.async-required", "alpha", &outside_str),
        "expected async-required for alpha; diagnostics: {:?}",
        diagnostics(&json)
    );
    assert!(
        has_crate_diag(&json, "profile.async-required", "beta", &outside_str),
        "expected async-required for beta; diagnostics: {:?}",
        diagnostics(&json)
    );

    // `outside/shared_async.rs` and `crates/alpha/tests/shared_mod.rs` each appear once in production.
    let prod = json["suppressions"]["production"]
        .as_array()
        .expect("production suppressions");
    let test = suppression_paths(&json, "test");

    let shared_async_entries: Vec<&Value> = prod
        .iter()
        .filter(|e| e["path"].as_str() == Some(outside_str.as_ref()))
        .collect();
    assert_eq!(
        shared_async_entries.len(),
        1,
        "outside/shared_async.rs must appear once: {shared_async_entries:?}"
    );
    assert_eq!(
        shared_async_entries[0]["crate_name"].as_str(),
        Some("alpha")
    );

    let cross_entries: Vec<&Value> = prod
        .iter()
        .filter(|e| e["path"].as_str() == Some("crates/alpha/tests/shared_mod.rs"))
        .collect();
    assert_eq!(
        cross_entries.len(),
        1,
        "crates/alpha/tests/shared_mod.rs must appear once in production: {cross_entries:?}"
    );
    assert_eq!(cross_entries[0]["crate_name"].as_str(), Some("alpha"));
    assert!(
        !test.contains(&"crates/alpha/tests/shared_mod.rs".to_owned()),
        "production-reached file in alpha/tests/ must not also appear in test bucket: {test:?}"
    );
}

#[cfg(unix)]
#[test]
fn symlink_path_resolution_matches_rustc_and_preserves_workspace_relative_paths() {
    use std::os::unix::fs::symlink;

    let tmp = TempDir::new().expect("tempdir");
    let real_ws = tmp.path().join("real_ws");
    let ws_link = tmp.path().join("ws_link");

    write_file(
        &real_ws,
        "Cargo.toml",
        "[package]\nname = \"symlink_demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    write_file(
        &real_ws,
        "src/lib.rs",
        "#[path = \"link/../picked.rs\"]\npub mod picked;\n",
    );
    // Decoy at lexical `src/picked.rs` — rustc does NOT compile this file.
    write_file(
        &real_ws,
        "src/picked.rs",
        "pub fn decoy() -> u32 {\n    1\n}\n",
    );
    // Actual file at `real_dir/picked.rs` reached via symlink `src/link -> ../real_dir/sub`.
    write_file(
        &real_ws,
        "real_dir/picked.rs",
        "#[expect(dead_code, reason = \"real symlink target\")]\nfn real_internal() {}\n\npub async fn real_async() {\n    core::future::ready(()).await;\n}\n",
    );
    std::fs::create_dir_all(real_ws.join("real_dir/sub")).expect("create real_dir/sub");
    symlink(real_ws.join("real_dir/sub"), real_ws.join("src/link")).expect("create src/link");
    symlink(&real_ws, &ws_link).expect("create ws_link");

    init_workspace(&ws_link);

    let (passed, json) = check_json(&ws_link);
    assert!(!passed, "expected async-required on real_dir/picked.rs");
    assert!(
        has_diag(&json, "profile.async-required", "real_dir/picked.rs"),
        "expected workspace-relative real_dir/picked.rs diagnostic; diagnostics: {:?}",
        diagnostics(&json)
    );
    let prod = suppression_paths(&json, "production");
    assert!(
        prod.contains(&"real_dir/picked.rs".to_owned()),
        "expected workspace-relative real_dir/picked.rs in production suppressions: {prod:?}"
    );
}

#[test]
fn generated_file_children_are_scanned_while_generated_file_stays_unreported() {
    let tmp = TempDir::new().expect("tempdir");
    write_file(
        tmp.path(),
        "Cargo.toml",
        "[package]\nname = \"gen_parent\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n[lib]\npath = \"lib/root.rs\"\n",
    );
    write_file(tmp.path(), "lib/root.rs", "pub mod generated;\n");
    write_file(
        tmp.path(),
        "lib/generated.rs",
        "pub mod handwritten;\n\n#[expect(dead_code, reason = \"generated file\")]\nfn gen_internal() {}\n\npub async fn gen_async() {\n    core::future::ready(()).await;\n}\n",
    );
    write_file(
        tmp.path(),
        "lib/generated/handwritten.rs",
        "#[expect(dead_code, reason = \"handwritten child\")]\nfn handwritten_internal() {}\n\npub async fn handwritten_async() {\n    core::future::ready(()).await;\n}\n",
    );

    init_workspace(tmp.path());
    let updated = read_file(tmp.path(), "Cargo.toml").replace(
        "[package.metadata.rust-style-guide]",
        "[package.metadata.rust-style-guide]\ngenerated-paths = [\"lib/generated.rs\"]",
    );
    write_file(tmp.path(), "Cargo.toml", &updated);

    let (passed, json) = check_json(tmp.path());
    assert!(
        !passed,
        "expected handwritten child of generated file to trigger profile.async-required"
    );
    assert!(
        has_diag(
            &json,
            "profile.async-required",
            "lib/generated/handwritten.rs"
        ),
        "expected async-required on lib/generated/handwritten.rs; diagnostics: {:?}",
        diagnostics(&json)
    );
    assert!(
        !has_diag(&json, "profile.async-required", "lib/generated.rs"),
        "generated file itself must not be reported; diagnostics: {:?}",
        diagnostics(&json)
    );

    let prod = suppression_paths(&json, "production");
    assert!(
        prod.contains(&"lib/generated/handwritten.rs".to_owned()),
        "expected handwritten child in production suppressions: {prod:?}"
    );
    assert!(
        !prod.contains(&"lib/generated.rs".to_owned()),
        "generated file itself must not appear in suppressions: {prod:?}"
    );
}

#[test]
fn logic_free_parent_rejects_inline_mod_containing_production_external_child_mod() {
    let tmp = TempDir::new().expect("tempdir");
    write_file(
        tmp.path(),
        "Cargo.toml",
        "[package]\nname = \"inline_parent\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    write_file(
        tmp.path(),
        "src/lib.rs",
        "pub mod clean_parent;\npub mod parent;\n",
    );
    write_file(
        tmp.path(),
        "src/parent.rs",
        "pub mod inner {\n    pub mod prod_child;\n}\n\n#[cfg(test)]\nmod tests;\n\npub fn logic() -> u32 {\n    inner::prod_child::val()\n}\n",
    );
    write_file(
        tmp.path(),
        "src/parent/inner/prod_child.rs",
        "pub fn val() -> u32 {\n    1\n}\n",
    );
    write_file(
        tmp.path(),
        "src/parent/tests.rs",
        "#[test]\nfn runs() {\n    assert_eq!(super::logic(), 1);\n}\n",
    );
    write_file(
        tmp.path(),
        "src/clean_parent.rs",
        "pub mod inner {\n    #[cfg(test)]\n    mod test_child;\n}\n\npub fn ok() -> u32 {\n    2\n}\n",
    );
    write_file(
        tmp.path(),
        "src/clean_parent/inner/test_child.rs",
        "#[test]\nfn runs() {}\n",
    );

    init_workspace(tmp.path());

    let (passed, json) = check_json(tmp.path());
    assert!(
        !passed,
        "expected src/parent.rs to fail ast.logic-free-parent"
    );
    assert!(
        has_diag(&json, "ast.logic-free-parent", "src/parent.rs"),
        "expected ast.logic-free-parent on src/parent.rs; diagnostics: {:?}",
        diagnostics(&json)
    );
    assert!(
        !has_diag(&json, "ast.logic-free-parent", "src/clean_parent.rs"),
        "clean_parent.rs with only test-only inline child must pass; diagnostics: {:?}",
        diagnostics(&json)
    );
}

fn write_member(root: &Path, dir: &str, name: &str, lib_rs: &str) {
    write_file(
        root,
        &format!("{dir}/Cargo.toml"),
        &format!(
            "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n"
        ),
    );
    write_file(root, &format!("{dir}/src/lib.rs"), lib_rs);
}

#[test]
fn shared_file_compiled_by_another_member_does_not_make_its_owner_multi_file() {
    let tmp = TempDir::new().expect("tempdir");
    write_file(
        tmp.path(),
        "Cargo.toml",
        "[workspace]\nmembers = [\".\", \"crates/alpha\"]\nresolver = \"3\"\n\n[package]\nname = \"root_pkg\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    write_file(
        tmp.path(),
        "src/lib.rs",
        "pub fn root_logic() -> u32 {\n    1\n}\n",
    );
    write_file(
        tmp.path(),
        "shared/extra.rs",
        "pub async fn extra() {\n    core::future::ready(()).await;\n}\n",
    );
    write_member(
        tmp.path(),
        "crates/alpha",
        "alpha",
        "#[path = \"../../../shared/extra.rs\"]\npub mod extra;\n\npub fn alpha_logic() -> u32 {\n    2\n}\n",
    );
    init_workspace(tmp.path());

    let (_, json) = check_json(tmp.path());
    assert!(
        !has_diag(&json, "ast.logic-free-parent", "src/lib.rs"),
        "root_pkg only compiles its own lib.rs: {:?}",
        diagnostics(&json)
    );
    assert!(
        has_diag(&json, "ast.logic-free-parent", "crates/alpha/src/lib.rs"),
        "alpha compiles two production files: {:?}",
        diagnostics(&json)
    );
    assert!(has_crate_diag(
        &json,
        "profile.async-required",
        "alpha",
        "shared/extra.rs"
    ));
    assert!(!has_crate_diag(
        &json,
        "profile.async-required",
        "root_pkg",
        "shared/extra.rs"
    ));
}

#[test]
fn file_compiled_only_by_an_exempt_member_does_not_require_async_profile_of_its_owner() {
    let tmp = TempDir::new().expect("tempdir");
    write_file(
        tmp.path(),
        "Cargo.toml",
        "[workspace]\nmembers = [\"active\", \"legacy\"]\nresolver = \"3\"\n\n[workspace.metadata.rust-style-guide]\nexempt-crates = [{ name = \"legacy\", reason = \"migration\" }]\n",
    );
    write_member(
        tmp.path(),
        "active",
        "active",
        "pub fn active_logic() -> u32 {\n    1\n}\n",
    );
    write_file(
        tmp.path(),
        "active/extra/shared_async.rs",
        "#[expect(dead_code, reason = \"shared fixture\")]\nfn internal() {}\n\npub async fn shared() {\n    core::future::ready(()).await;\n}\n",
    );
    write_member(
        tmp.path(),
        "legacy",
        "legacy",
        "#[path = \"../../active/extra/shared_async.rs\"]\npub mod shared_async;\n",
    );
    init_workspace(tmp.path());

    let (_, json) = check_json(tmp.path());
    assert_eq!(
        diagnostics(&json)
            .iter()
            .filter(|diag| diag["crate_name"].as_str() == Some("active"))
            .count(),
        0,
        "active does not compile the shared file: {:?}",
        diagnostics(&json)
    );
    assert_eq!(
        suppression_paths(&json, "production"),
        vec!["active/extra/shared_async.rs".to_owned()],
        "the shipped suppression stays visible under its owner"
    );
}
