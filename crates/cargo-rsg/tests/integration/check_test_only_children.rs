//! Offline integration tests for ignoring test-only child modules in `ast.logic-free-parent`.

use std::path::Path;

use serde_json::Value;
use tempfile::TempDir;

use crate::support::{run_rsg, write_file};

fn init_clean_single_crate(dir: &Path, name: &str) {
    write_file(
        dir,
        "Cargo.toml",
        &format!(
            "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n"
        ),
    );
    write_file(dir, "src/lib.rs", "pub fn answer() -> u32 {\n    42\n}\n");
    let init = run_rsg(dir, &["init"]);
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );
}

fn check_json(dir: &Path) -> (bool, Value) {
    let output = run_rsg(dir, &["check", "--format", "json"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: Value = serde_json::from_str(&stdout).expect("valid JSON from cargo rsg check");
    (output.status.success(), parsed)
}

fn logic_free_parent_paths(json: &Value) -> Vec<String> {
    json["diagnostics"]
        .as_array()
        .expect("diagnostics array")
        .iter()
        .filter(|diag| diag["rule"].as_str() == Some("ast.logic-free-parent"))
        .filter_map(|diag| diag["path"].as_str().map(str::to_owned))
        .collect()
}

#[test]
fn production_module_with_only_test_only_child_modules_passes_with_and_without_path() {
    let tmp = TempDir::new().expect("tempdir");
    init_clean_single_crate(tmp.path(), "test_child_leaf");

    write_file(
        tmp.path(),
        "src/lib.rs",
        "pub mod direct;\npub mod via_path;\n",
    );
    write_file(
        tmp.path(),
        "src/direct.rs",
        "#[cfg(test)]\nmod tests;\n\npub fn value() -> u32 {\n    1\n}\n",
    );
    write_file(
        tmp.path(),
        "src/direct/tests.rs",
        "use super::value;\n\n#[test]\nfn checks_value() {\n    assert_eq!(value(), 1);\n}\n",
    );
    write_file(
        tmp.path(),
        "src/via_path.rs",
        "#[cfg(test)]\n#[path = \"via_path_tests.rs\"]\nmod tests;\n\npub fn other() -> u32 {\n    2\n}\n",
    );
    write_file(
        tmp.path(),
        "src/via_path_tests.rs",
        "use super::other;\n\n#[test]\nfn checks_other() {\n    assert_eq!(other(), 2);\n}\n",
    );

    let (passed, json) = check_json(tmp.path());
    let lfp_paths = logic_free_parent_paths(&json);
    assert!(
        passed && lfp_paths.is_empty(),
        "expected production files with only test-only children to pass, got lfp_paths={lfp_paths:?}, json={json}"
    );
}

#[test]
fn lib_root_with_code_passes_when_every_other_src_file_is_test_only() {
    let tmp = TempDir::new().expect("tempdir");
    init_clean_single_crate(tmp.path(), "single_prod_lib");

    write_file(
        tmp.path(),
        "src/lib.rs",
        "#[cfg(test)]\n#[path = \"extra_tests.rs\"]\nmod extra;\n#[cfg(test)]\nmod tests;\n\npub fn answer() -> u32 {\n    42\n}\n",
    );
    write_file(
        tmp.path(),
        "src/tests.rs",
        "mod fixtures;\n\nuse super::answer;\n\n#[test]\nfn checks_answer() {\n    assert_eq!(answer(), fixtures::expected());\n}\n",
    );
    write_file(
        tmp.path(),
        "src/tests/fixtures.rs",
        "pub(super) fn expected() -> u32 {\n    42\n}\n",
    );
    write_file(
        tmp.path(),
        "src/extra_tests.rs",
        "use super::answer;\n\n#[test]\nfn checks_extra() {\n    assert_eq!(answer(), 42);\n}\n",
    );

    let (passed, json) = check_json(tmp.path());
    let lfp_paths = logic_free_parent_paths(&json);
    assert!(
        passed && lfp_paths.is_empty(),
        "expected lib.rs with only test-only other src files to pass, got lfp_paths={lfp_paths:?}, json={json}"
    );
}

#[test]
fn file_with_code_fails_when_it_has_production_or_cfg_any_child_module() {
    let tmp = TempDir::new().expect("tempdir");
    init_clean_single_crate(tmp.path(), "prod_child_fail");

    // Declare feature `x` so rustc/clippy check-cfg accepts `feature = "x"`.
    let manifest = std::fs::read_to_string(tmp.path().join("Cargo.toml")).expect("read Cargo.toml");
    write_file(
        tmp.path(),
        "Cargo.toml",
        &format!("{manifest}\n[features]\nx = []\n"),
    );

    write_file(tmp.path(), "src/lib.rs", "pub mod gated;\npub mod mixed;\n");
    write_file(
        tmp.path(),
        "src/gated.rs",
        "#[cfg(any(test, feature = \"x\"))]\nmod feature_child;\n\npub fn logic() -> u32 {\n    1\n}\n",
    );
    write_file(
        tmp.path(),
        "src/gated/feature_child.rs",
        "#[allow(dead_code)]\npub(super) fn helper_value() -> u32 {\n    10\n}\n",
    );
    write_file(
        tmp.path(),
        "src/mixed.rs",
        "mod prod_child;\n#[cfg(test)]\nmod tests;\n\npub fn combined() -> u32 {\n    prod_child::base()\n}\n",
    );
    write_file(
        tmp.path(),
        "src/mixed/prod_child.rs",
        "pub(super) fn base() -> u32 {\n    2\n}\n",
    );
    write_file(
        tmp.path(),
        "src/mixed/tests.rs",
        "use super::combined;\n\n#[test]\nfn checks_combined() {\n    assert_eq!(combined(), 2);\n}\n",
    );

    let (passed, json) = check_json(tmp.path());
    assert!(!passed, "expected production child modules to fail check");
    let lfp_paths = logic_free_parent_paths(&json);
    assert!(
        lfp_paths.contains(&"src/gated.rs".to_owned()),
        "expected cfg(any(test, feature = \"x\")) child to trigger ast.logic-free-parent, got {lfp_paths:?}"
    );
    assert!(
        lfp_paths.contains(&"src/mixed.rs".to_owned()),
        "expected production child alongside test-only child to trigger ast.logic-free-parent, got {lfp_paths:?}"
    );
    assert!(
        !lfp_paths.contains(&"src/lib.rs".to_owned()),
        "logic-free lib.rs should not trigger ast.logic-free-parent, got {lfp_paths:?}"
    );
    let prod_suppressions: Vec<&str> = json["suppressions"]["production"]
        .as_array()
        .expect("production suppressions array")
        .iter()
        .filter_map(|sup| sup["path"].as_str())
        .collect();
    assert!(
        prod_suppressions.contains(&"src/gated/feature_child.rs"),
        "suppression inside cfg(any(test, feature = \"x\")) child must remain in production audit, got {prod_suppressions:?}"
    );
}

#[test]
fn multi_file_lib_root_with_production_modules_still_fails_when_containing_code() {
    let tmp = TempDir::new().expect("tempdir");
    init_clean_single_crate(tmp.path(), "multi_file_lib_fail");

    write_file(
        tmp.path(),
        "src/lib.rs",
        "pub mod domain;\n#[cfg(test)]\nmod tests;\n\npub fn leaked_logic() -> u32 {\n    domain::value()\n}\n",
    );
    write_file(
        tmp.path(),
        "src/domain.rs",
        "pub fn value() -> u32 {\n    7\n}\n",
    );
    write_file(
        tmp.path(),
        "src/tests.rs",
        "use super::leaked_logic;\n\n#[test]\nfn checks_leaked() {\n    assert_eq!(leaked_logic(), 7);\n}\n",
    );

    let (passed, json) = check_json(tmp.path());
    assert!(!passed, "expected multi-file lib.rs with code to fail");
    let lfp_paths = logic_free_parent_paths(&json);
    assert_eq!(
        lfp_paths,
        vec!["src/lib.rs".to_owned()],
        "expected ast.logic-free-parent on src/lib.rs, got {lfp_paths:?}"
    );
}

#[test]
fn lib_root_with_code_fails_when_another_production_src_file_exists_without_mod_decl() {
    let tmp = TempDir::new().expect("tempdir");
    init_clean_single_crate(tmp.path(), "lib_and_bin_fail");

    write_file(
        tmp.path(),
        "src/lib.rs",
        "#[cfg(test)]\nmod tests;\n\npub fn answer() -> u32 {\n    42\n}\n",
    );
    write_file(
        tmp.path(),
        "src/tests.rs",
        "use super::answer;\n\n#[test]\nfn checks_answer() {\n    assert_eq!(answer(), 42);\n}\n",
    );
    write_file(
        tmp.path(),
        "src/main.rs",
        "fn main() {\n    let _ = lib_and_bin_fail::answer();\n}\n",
    );

    let (passed, json) = check_json(tmp.path());
    assert!(
        !passed,
        "expected lib.rs with code to fail when src/main.rs makes it a multi-file crate"
    );
    let lfp_paths = logic_free_parent_paths(&json);
    assert_eq!(
        lfp_paths,
        vec!["src/lib.rs".to_owned()],
        "expected ast.logic-free-parent on src/lib.rs, got {lfp_paths:?}"
    );
}
