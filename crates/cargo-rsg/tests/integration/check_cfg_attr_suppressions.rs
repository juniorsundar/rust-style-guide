//! Offline CLI integration tests for recording suppressions inside `cfg_attr` attributes.

use std::path::Path;

use serde_json::Value;
use tempfile::TempDir;

use crate::support::{read_file, run_rsg, write_file};

type AuditRow = (String, u64, String, Vec<String>, Option<String>);

fn row(path: &str, line: u64, kind: &str, lints: &[&str], reason: Option<&str>) -> AuditRow {
    (
        path.to_owned(),
        line,
        kind.to_owned(),
        lints.iter().map(|lint| (*lint).to_owned()).collect(),
        reason.map(str::to_owned),
    )
}

fn init_single_crate(dir: &Path, name: &str, lib_rs: &str) {
    write_file(
        dir,
        "Cargo.toml",
        &format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"),
    );
    write_file(dir, "src/lib.rs", lib_rs);
    let init = run_rsg(dir, &["init"]);
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );
}

fn check_json(dir: &Path, extra_args: &[&str]) -> (bool, Value) {
    let mut args = vec!["check", "--format", "json"];
    args.extend_from_slice(extra_args);
    let output = run_rsg(dir, &args);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: Value = serde_json::from_str(&stdout).expect("valid JSON from cargo rsg check");
    (output.status.success(), parsed)
}

fn bucket_entries(json: &Value, bucket: &str) -> Vec<AuditRow> {
    json["suppressions"][bucket]
        .as_array()
        .expect("suppression bucket array")
        .iter()
        .map(|entry| {
            let path = entry["path"].as_str().expect("path").to_owned();
            let line = entry["line"].as_u64().expect("line number");
            let kind = entry["kind"].as_str().expect("kind").to_owned();
            let lints = entry["lints"]
                .as_array()
                .expect("lints array")
                .iter()
                .map(|lint| lint.as_str().expect("lint string").to_owned())
                .collect();
            let reason = entry["reason"].as_str().map(str::to_owned);
            (path, line, kind, lints, reason)
        })
        .collect()
}

fn diagnostics_by_rule(json: &Value, rule: &str) -> Vec<(String, u64)> {
    json["diagnostics"]
        .as_array()
        .expect("diagnostics array")
        .iter()
        .filter(|diag| diag["rule"] == rule)
        .map(|diag| {
            (
                diag["path"].as_str().expect("path").to_owned(),
                diag["line"].as_u64().expect("line"),
            )
        })
        .collect()
}

#[test]
fn cfg_attr_records_allow_and_expect_after_other_attributes_and_preserves_existing_forms() {
    let tmp = TempDir::new().expect("tempdir");
    init_single_crate(
        tmp.path(),
        "cfg_attr_after_attrs",
        "#[cfg_attr(all(), path = \"alt_mod.rs\", expect(dead_code, reason = \"after path\"))]\nmod after_path;\nmod sample;\n",
    );
    write_file(tmp.path(), "src/alt_mod.rs", "pub fn loaded() {}\n");
    write_file(
        tmp.path(),
        "src/sample.rs",
        r#"#[cfg_attr(all(), doc = "note", allow(dead_code))]
fn after_doc() {}

#[cfg_attr(all(), derive(Debug, Clone), expect(dead_code, reason = "after derive"))]
struct AfterDerive;

#[cfg_attr(all(), cfg(all()), allow(dead_code, unused_variables))]
fn after_cfg() {}

#[cfg_attr(all(), unsafe(no_mangle), allow(dead_code))]
pub extern "C" fn after_unsafe() {}

#[cfg_attr(test, doc = "test note", allow(dead_code), expect(unused_variables, reason = "test gated"))]
fn test_multiple_after_doc() {}

#[expect(dead_code, reason = "direct form")]
fn direct_expect() {}

#[cfg_attr(test, allow(dead_code))]
fn existing_cfg_attr_test() {}
"#,
    );

    let (_, json) = check_json(tmp.path(), &["--quick", "--fail-fast"]);

    assert_eq!(
        bucket_entries(&json, "production"),
        vec![
            row(
                "src/lib.rs",
                1,
                "expect",
                &["dead_code"],
                Some("after path")
            ),
            row("src/sample.rs", 1, "allow", &["dead_code"], None),
            row(
                "src/sample.rs",
                4,
                "expect",
                &["dead_code"],
                Some("after derive")
            ),
            row(
                "src/sample.rs",
                7,
                "allow",
                &["dead_code", "unused_variables"],
                None,
            ),
            row("src/sample.rs", 10, "allow", &["dead_code"], None),
            row(
                "src/sample.rs",
                16,
                "expect",
                &["dead_code"],
                Some("direct form")
            ),
        ],
        "production suppressions mismatch: {json:#}"
    );
    assert_eq!(
        bucket_entries(&json, "test"),
        vec![
            row(
                "src/sample.rs",
                13,
                "expect",
                &["unused_variables"],
                Some("test gated"),
            ),
            row("src/sample.rs", 13, "allow", &["dead_code"], None),
            row("src/sample.rs", 19, "allow", &["dead_code"], None),
        ],
        "test suppressions mismatch: {json:#}"
    );
}

#[test]
fn cfg_attr_reports_banned_lint_group_and_crate_root_suppression_after_other_attributes() {
    let tmp = TempDir::new().expect("tempdir");
    init_single_crate(
        tmp.path(),
        "cfg_attr_banned_groups",
        "#![cfg_attr(all(), doc = \"crate note\", allow(clippy::all))]\nmod worker;\n",
    );
    write_file(
        tmp.path(),
        "src/worker.rs",
        r#"#[cfg_attr(test, doc = "note", allow(clippy::all))]
fn item_after_doc() {}

#[cfg_attr(all(), derive(Debug), expect(warnings, reason = "banned group"))]
struct ItemAfterDerive;
"#,
    );

    let (passed, json) = check_json(tmp.path(), &["--quick", "--fail-fast"]);
    assert!(!passed, "expected banned lint group and crate-root errors");

    assert_eq!(
        diagnostics_by_rule(&json, "ast.crate-root-suppression"),
        vec![("src/lib.rs".to_owned(), 1)],
        "crate-root suppression diagnostic mismatch: {json:#}"
    );
    assert_eq!(
        diagnostics_by_rule(&json, "ast.lint-group-suppression"),
        vec![
            ("src/lib.rs".to_owned(), 1),
            ("src/worker.rs".to_owned(), 1),
            ("src/worker.rs".to_owned(), 4),
        ],
        "lint-group suppression diagnostics mismatch: {json:#}"
    );
}

#[test]
fn nested_cfg_attr_records_suppressions_and_classifies_test_when_any_predicate_requires_test() {
    let tmp = TempDir::new().expect("tempdir");
    init_single_crate(
        tmp.path(),
        "cfg_attr_nested",
        "#![cfg_attr(all(), doc = \"root\", cfg_attr(unix, allow(clippy::pedantic)))]\nmod nested;\n",
    );
    write_file(
        tmp.path(),
        "src/nested.rs",
        r#"#[cfg_attr(all(), cfg_attr(test, allow(dead_code)))]
fn inner_requires_test() {}

#[cfg_attr(test, cfg_attr(all(), expect(dead_code, reason = "outer test")))]
fn outer_requires_test() {}

#[cfg_attr(all(), doc = "a", cfg_attr(all(test, unix), derive(Debug), cfg_attr(all(), allow(unused_variables))))]
struct DeeplyNestedTest;

#[cfg_attr(any(test, unix), cfg_attr(all(), expect(dead_code, reason = "maybe prod")))]
fn neither_requires_test() {}

#[cfg_attr(all(), cfg_attr(test, allow(clippy::restriction)))]
fn nested_banned_group() {}
"#,
    );

    let (passed, json) = check_json(tmp.path(), &["--quick", "--fail-fast"]);
    assert!(
        !passed,
        "expected nested banned group and crate-root errors"
    );

    assert_eq!(
        diagnostics_by_rule(&json, "ast.crate-root-suppression"),
        vec![("src/lib.rs".to_owned(), 1)],
        "nested crate-root diagnostic mismatch: {json:#}"
    );
    assert_eq!(
        diagnostics_by_rule(&json, "ast.lint-group-suppression"),
        vec![
            ("src/lib.rs".to_owned(), 1),
            ("src/nested.rs".to_owned(), 13),
        ],
        "nested lint-group diagnostic mismatch: {json:#}"
    );
    assert_eq!(
        bucket_entries(&json, "production"),
        vec![
            row("src/lib.rs", 1, "allow", &["clippy::pedantic"], None),
            row(
                "src/nested.rs",
                10,
                "expect",
                &["dead_code"],
                Some("maybe prod")
            ),
        ],
        "nested production suppressions mismatch: {json:#}"
    );
    assert_eq!(
        bucket_entries(&json, "test"),
        vec![
            row("src/nested.rs", 1, "allow", &["dead_code"], None),
            row(
                "src/nested.rs",
                4,
                "expect",
                &["dead_code"],
                Some("outer test")
            ),
            row("src/nested.rs", 7, "allow", &["unused_variables"], None),
            row("src/nested.rs", 13, "allow", &["clippy::restriction"], None),
        ],
        "nested test suppressions mismatch: {json:#}"
    );
}

fn init_exempt_workspace(root: &Path, legacy_lib_rs: &str) {
    write_file(
        root,
        "Cargo.toml",
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/active\", \"crates/legacy\"]\n",
    );
    write_file(
        root,
        "crates/active/Cargo.toml",
        "[package]\nname = \"active\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    write_file(
        root,
        "crates/active/src/lib.rs",
        "pub fn active_value() -> u32 {\n    1\n}\n",
    );
    write_file(
        root,
        "crates/legacy/Cargo.toml",
        "[package]\nname = \"legacy\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    write_file(root, "crates/legacy/src/lib.rs", legacy_lib_rs);

    let init = run_rsg(root, &["init"]);
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );
    let updated = read_file(root, "Cargo.toml").replace(
        "[workspace.metadata.rust-style-guide]",
        "[workspace.metadata.rust-style-guide]\nexempt-crates = [{ name = \"legacy\", reason = \"scheduled migration\" }]",
    );
    write_file(root, "Cargo.toml", &updated);
    let sync = run_rsg(root, &["sync"]);
    assert!(
        sync.status.success(),
        "sync failed: {}",
        String::from_utf8_lossy(&sync.stderr)
    );
}

#[test]
fn exempt_crate_records_cfg_attr_suppressions_without_stage_1_diagnostics() {
    let tmp = TempDir::new().expect("tempdir");
    init_exempt_workspace(
        tmp.path(),
        r#"#![cfg_attr(all(), doc = "legacy root", allow(warnings))]

#[cfg_attr(all(), doc = "note", allow(clippy::all))]
pub fn legacy_after_doc() {}

#[cfg_attr(all(), derive(Debug), cfg_attr(test, expect(dead_code, reason = "exempt nested")))]
pub struct LegacyNested;
"#,
    );

    let (_, json) = check_json(tmp.path(), &["--quick", "--fail-fast"]);

    assert!(
        diagnostics_by_rule(&json, "ast.crate-root-suppression").is_empty(),
        "exempt crate must not emit crate-root diagnostic: {json:#}"
    );
    assert!(
        diagnostics_by_rule(&json, "ast.lint-group-suppression").is_empty(),
        "exempt crate must not emit lint-group diagnostic: {json:#}"
    );
    assert_eq!(bucket_entries(&json, "production"), Vec::new());
    assert_eq!(bucket_entries(&json, "test"), Vec::new());
    assert_eq!(
        bucket_entries(&json, "exempt_production"),
        vec![
            row("crates/legacy/src/lib.rs", 1, "allow", &["warnings"], None),
            row(
                "crates/legacy/src/lib.rs",
                3,
                "allow",
                &["clippy::all"],
                None
            ),
        ],
        "exempt production suppressions mismatch: {json:#}"
    );
    assert_eq!(
        bucket_entries(&json, "exempt_test"),
        vec![row(
            "crates/legacy/src/lib.rs",
            6,
            "expect",
            &["dead_code"],
            Some("exempt nested"),
        )],
        "exempt test suppressions mismatch: {json:#}"
    );
}
