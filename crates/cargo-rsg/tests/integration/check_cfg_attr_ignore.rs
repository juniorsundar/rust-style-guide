//! Offline CLI integration tests for `ast.unapproved-ignore` inside `cfg_attr` attributes.

use std::fmt::Write as _;
use std::path::Path;

use serde_json::Value;
use tempfile::TempDir;

use crate::support::{run_rsg, write_file};

fn init_crate(dir: &Path, name: &str, extra_manifest: &str, lib_rs: &str) {
    write_file(
        dir,
        "Cargo.toml",
        &format!(
            "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n{extra_manifest}"
        ),
    );
    write_file(dir, "src/lib.rs", lib_rs);
    let init = run_rsg(dir, &["init"]);
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );
}

fn check_json(dir: &Path) -> (bool, Value) {
    let output = run_rsg(
        dir,
        &["check", "--format", "json", "--quick", "--fail-fast"],
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: Value = serde_json::from_str(&stdout).expect("valid JSON from cargo rsg check");
    (output.status.success(), parsed)
}

fn unapproved_ignore_sites(json: &Value) -> Vec<(String, u64)> {
    json["diagnostics"]
        .as_array()
        .expect("diagnostics array")
        .iter()
        .filter(|diag| diag["rule"] == "ast.unapproved-ignore")
        .map(|diag| {
            (
                diag["path"].as_str().expect("path").to_owned(),
                diag["line"].as_u64().expect("line"),
            )
        })
        .collect()
}

#[test]
fn cfg_attr_unconditional_test_and_platform_ignores_are_reported_at_attribute_line() {
    let tmp = TempDir::new().expect("tempdir");
    init_crate(
        tmp.path(),
        "cfg_attr_ignore_basic",
        "",
        r#"#[cfg(test)]
mod tests {
    #[test]
    #[cfg_attr(all(), ignore)]
    fn always_ignored() {}

    #[test]
    #[cfg_attr(test, ignore)]
    fn test_ignored() {}

    #[test]
    #[cfg_attr(windows, ignore = "reason")]
    fn windows_ignored() {}
}
"#,
    );

    let (passed, json) = check_json(tmp.path());
    assert!(
        !passed,
        "expected ast.unapproved-ignore diagnostics: {json:#}"
    );
    assert_eq!(
        unapproved_ignore_sites(&json),
        vec![
            ("src/lib.rs".to_owned(), 4),
            ("src/lib.rs".to_owned(), 8),
            ("src/lib.rs".to_owned(), 12),
        ],
        "unexpected ast.unapproved-ignore sites: {json:#}"
    );
}

#[test]
fn cfg_attr_finds_ignore_after_other_attrs_in_nested_cfg_attr_and_raw_spelling() {
    let tmp = TempDir::new().expect("tempdir");
    init_crate(
        tmp.path(),
        "cfg_attr_ignore_nested_raw",
        "",
        r#"#[cfg(test)]
mod tests {
    #[test]
    #[cfg_attr(all(), doc = "note", ignore)]
    fn after_doc() {}

    #[test]
    #[cfg_attr(all(), cfg_attr(test, ignore = "nested"))]
    fn inside_nested_cfg_attr() {}

    #[test]
    #[cfg_attr(all(), r#ignore)]
    fn raw_ignore() {}

    #[test]
    #[r#cfg_attr(all(), doc = "x", r#cfg_attr(r#test, r#ignore))]
    fn raw_cfg_attr_nested_raw_ignore() {}
}
"#,
    );

    let (passed, json) = check_json(tmp.path());
    assert!(
        !passed,
        "expected ast.unapproved-ignore diagnostics: {json:#}"
    );
    assert_eq!(
        unapproved_ignore_sites(&json),
        vec![
            ("src/lib.rs".to_owned(), 4),
            ("src/lib.rs".to_owned(), 8),
            ("src/lib.rs".to_owned(), 12),
            ("src/lib.rs".to_owned(), 16),
        ],
        "unexpected ast.unapproved-ignore sites: {json:#}"
    );
}

#[test]
fn cfg_attr_feature_only_falsifiable_ignore_passes() {
    let pass_tmp = TempDir::new().expect("tempdir");
    let mut many_features = String::new();
    for idx in 1..=17 {
        let _ = writeln!(many_features, "f{idx} = []");
    }
    init_crate(
        pass_tmp.path(),
        "cfg_attr_ignore_feature_pass",
        &format!("\n[features]\nslow = []\n{many_features}"),
        r#"#[cfg(test)]
mod tests {
    #[test]
    #[cfg_attr(not(feature = "slow"), ignore = "requires slow feature")]
    fn gated_by_not_feature() {}

    #[test]
    #[cfg_attr(feature = "slow", ignore = "only ignored when slow is set")]
    fn gated_by_feature() {}

    #[test]
    #[cfg_attr(all(test, not(feature = "slow")), ignore = "test counts as true")]
    fn gated_by_test_and_feature() {}

    #[test]
    #[cfg_attr(
        test,
        cfg_attr(not(feature = "slow"), ignore = "nested test and feature")
    )]
    fn gated_by_nested_test_and_feature() {}

    #[test]
    #[cfg_attr(r#not(r#feature = "slow"), r#ignore = "raw feature predicate")]
    fn gated_by_raw_feature_predicate() {}

    #[test]
    #[cfg_attr(
        any(
            not(feature = "f1"),
            feature = "f2",
            feature = "f3",
            feature = "f4",
            feature = "f5",
            feature = "f6",
            feature = "f7",
            feature = "f8",
            feature = "f9",
            feature = "f10",
            feature = "f11",
            feature = "f12",
            feature = "f13",
            feature = "f14",
            feature = "f15",
            feature = "f16",
            feature = "f17",
        ),
        ignore = "falsifiable only on mixed feature assignment"
    )]
    fn gated_by_many_features_mixed_assignment() {}
}
"#,
    );

    let (passed, json) = check_json(pass_tmp.path());
    assert!(
        passed,
        "feature-only falsifiable cfg_attr ignores should pass: {json:#}"
    );
    assert!(
        unapproved_ignore_sites(&json).is_empty(),
        "expected no ast.unapproved-ignore diagnostics: {json:#}"
    );
}

#[test]
fn cfg_attr_tautological_and_platform_mixed_ignores_fail() {
    let fail_tmp = TempDir::new().expect("tempdir");
    init_crate(
        fail_tmp.path(),
        "cfg_attr_ignore_feature_fail",
        "\n[features]\nslow = []\n",
        r#"#[cfg(test)]
mod tests {
    #[test]
    #[cfg_attr(any(feature = "slow", not(feature = "slow")), ignore = "tautology")]
    fn feature_tautology() {}

    #[test]
    #[cfg_attr(any(feature = "slow", all()), ignore = "always true via all")]
    fn feature_or_all() {}

    #[test]
    #[cfg_attr(any(feature = "slow", test), ignore = "always true via test")]
    fn feature_or_test() {}

    #[test]
    #[cfg_attr(all(windows, not(feature = "slow")), ignore = "platform and feature")]
    fn platform_and_feature() {}

    #[test]
    #[cfg_attr(not(feature = "slow"), cfg_attr(windows, ignore = "nested platform"))]
    fn feature_outer_platform_inner() {}

    #[test]
    #[cfg_attr(windows, cfg_attr(not(feature = "slow"), ignore = "outer platform"))]
    fn platform_outer_feature_inner() {}
}
"#,
    );

    let (passed, json) = check_json(fail_tmp.path());
    assert!(
        !passed,
        "tautological and platform-mixed cfg_attr ignores must fail: {json:#}"
    );
    assert_eq!(
        unapproved_ignore_sites(&json),
        vec![
            ("src/lib.rs".to_owned(), 4),
            ("src/lib.rs".to_owned(), 8),
            ("src/lib.rs".to_owned(), 12),
            ("src/lib.rs".to_owned(), 16),
            ("src/lib.rs".to_owned(), 20),
            ("src/lib.rs".to_owned(), 24),
        ],
        "unexpected ast.unapproved-ignore sites: {json:#}"
    );
}

#[test]
fn allowlisted_and_feature_gated_tests_pass_for_every_cfg_attr_ignore_form() {
    let tmp = TempDir::new().expect("tempdir");
    init_crate(
        tmp.path(),
        "cfg_attr_ignore_exceptions",
        "\n[features]\nslow = []\n",
        r#"#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "listed plain"]
    fn listed_plain() {}

    #[test]
    #[cfg_attr(all(), ignore = "listed all")]
    fn listed_all() {}

    #[test]
    #[cfg_attr(windows, ignore = "listed windows")]
    fn listed_windows() {}

    #[test]
    #[cfg_attr(all(), cfg_attr(test, r#ignore = "listed nested raw"))]
    fn listed_nested_raw() {}

    #[test]
    #[cfg(feature = "slow")]
    #[cfg_attr(all(), ignore = "item feature gated")]
    fn item_feature_gated() {}
}

#[cfg(all(test, feature = "slow"))]
mod gated_tests {
    #[test]
    #[cfg_attr(windows, ignore = "mod feature gated")]
    fn mod_feature_gated() {}
}
"#,
    );

    let manifest_path = tmp.path().join("Cargo.toml");
    let manifest = std::fs::read_to_string(&manifest_path).expect("read Cargo.toml");
    let header = "[package.metadata.rust-style-guide]\n";
    let updated = manifest.replacen(
        header,
        &format!(
            "{header}allow-ignored-tests = [\"listed_plain\", \"tests::listed_all\", \"cfg_attr_ignore_exceptions::listed_windows\", \"cfg_attr_ignore_exceptions::tests::listed_nested_raw\"]\n"
        ),
        1,
    );
    std::fs::write(&manifest_path, updated).expect("write Cargo.toml");

    let (passed, json) = check_json(tmp.path());
    assert!(
        passed,
        "allowlisted and feature-gated tests should pass: {json:#}"
    );
    assert!(
        unapproved_ignore_sites(&json).is_empty(),
        "expected no ast.unapproved-ignore diagnostics: {json:#}"
    );
}

#[test]
fn multiple_ignore_attributes_report_once_and_plain_ignore_behaviour_is_unchanged() {
    let tmp = TempDir::new().expect("tempdir");
    init_crate(
        tmp.path(),
        "cfg_attr_ignore_multi",
        "\n[features]\nslow = []\n",
        r#"#[cfg(test)]
mod tests {
    #[test]
    #[ignore]
    fn plain_ignore() {}

    #[test]
    #[ignore = "plain reason"]
    fn plain_ignore_reason() {}

    #[test]
    #[ignore]
    #[cfg_attr(all(), ignore)]
    fn plain_and_cfg_attr() {}

    #[test]
    #[cfg_attr(all(), ignore, ignore = "second")]
    fn duplicate_in_same_cfg_attr() {}

    #[test]
    #[cfg_attr(all(), ignore)]
    #[cfg_attr(windows, ignore = "second attr")]
    fn two_unapproved_cfg_attrs() {}

    #[test]
    #[cfg_attr(not(feature = "slow"), ignore = "allowed conditional")]
    #[cfg_attr(windows, ignore = "unapproved platform")]
    fn allowed_then_unapproved() {}
}
"#,
    );

    let (passed, json) = check_json(tmp.path());
    assert!(
        !passed,
        "expected ast.unapproved-ignore diagnostics: {json:#}"
    );
    assert_eq!(
        unapproved_ignore_sites(&json),
        vec![
            ("src/lib.rs".to_owned(), 4),
            ("src/lib.rs".to_owned(), 8),
            ("src/lib.rs".to_owned(), 12),
            ("src/lib.rs".to_owned(), 17),
            ("src/lib.rs".to_owned(), 21),
            ("src/lib.rs".to_owned(), 27),
        ],
        "expected exactly one diagnostic per test at the first unapproved attribute: {json:#}"
    );
}
