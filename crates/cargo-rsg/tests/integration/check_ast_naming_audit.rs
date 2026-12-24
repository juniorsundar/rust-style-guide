//! Offline integration tests for `cargo rsg check` AST, naming, suppression audit, and diff-base guardrails.

use std::fmt::Write as _;
use std::path::Path;

use serde_json::Value;
use tempfile::TempDir;

use crate::support::{git_commit_all, git_init_and_commit, run_rsg, write_file};

fn init_clean_single_crate(dir: &Path, name: &str) {
    write_file(
        dir,
        "Cargo.toml",
        &format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"),
    );
    write_file(dir, "src/lib.rs", "pub fn answer() -> u32 {\n    42\n}\n");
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

fn diagnostic_rules(json: &Value) -> Vec<String> {
    json["diagnostics"]
        .as_array()
        .expect("diagnostics array")
        .iter()
        .map(|diag| diag["rule"].as_str().expect("rule string").to_owned())
        .collect()
}

#[test]
fn source_tree_rejects_grab_bag_ticket_names_and_mod_rs_while_honoring_generated_paths() {
    let tmp = TempDir::new().expect("tempdir");
    init_clean_single_crate(tmp.path(), "naming_demo");

    // Multi-file lib.rs kept logic-free so only source-tree violations trigger.
    write_file(
        tmp.path(),
        "src/lib.rs",
        "mod utils;\nmod issue_123;\nmod nested;\nmod gen;\n",
    );
    write_file(tmp.path(), "src/utils.rs", "pub fn one() -> u32 { 1 }\n");
    write_file(
        tmp.path(),
        "src/issue_123.rs",
        "pub fn two() -> u32 { 2 }\n",
    );
    write_file(
        tmp.path(),
        "src/nested/mod.rs",
        "pub fn three() -> u32 { 3 }\n",
    );
    write_file(
        tmp.path(),
        "src/helpers/PROJ-42.rs",
        "pub fn four() -> u32 { 4 }\n",
    );
    // Generated path with otherwise-banned names should be skipped.
    write_file(tmp.path(), "src/gen/mod.rs", "pub fn generated() {}\n");
    write_file(
        tmp.path(),
        "src/gen/utils.rs",
        "pub fn generated_two() {}\n",
    );

    // Configure generated-paths in Cargo.toml.
    let manifest = std::fs::read_to_string(tmp.path().join("Cargo.toml")).expect("read Cargo.toml");
    let updated = manifest.replace(
        "[package.metadata.rust-style-guide]",
        "[package.metadata.rust-style-guide]\ngenerated-paths = [\"src/gen\"]",
    );
    write_file(tmp.path(), "Cargo.toml", &updated);

    let (passed, json) = check_json(tmp.path(), &[]);
    assert!(!passed, "expected source-tree violations to fail");
    let rules = diagnostic_rules(&json);
    assert!(
        rules.contains(&"source.grab-bag-name".to_owned()),
        "rules: {rules:?}"
    );
    assert!(
        rules.contains(&"source.ticket-numbered-name".to_owned()),
        "rules: {rules:?}"
    );
    assert!(
        rules.contains(&"source.mod-rs".to_owned()),
        "rules: {rules:?}"
    );

    // Ensure no diagnostic points to `src/gen`.
    let diags = json["diagnostics"].as_array().expect("diagnostics array");
    for diag in diags {
        if let Some(path) = diag["path"].as_str() {
            assert!(
                !path.starts_with("src/gen"),
                "generated path should be exempt: {diag:?}"
            );
        }
    }
}

#[test]
fn ast_rejects_logic_in_parents_unapproved_ignore_and_banned_suppressions() {
    let tmp = TempDir::new().expect("tempdir");
    init_clean_single_crate(tmp.path(), "ast_demo");

    // Multi-file crate: lib.rs has executable logic AND a crate-root suppression.
    write_file(
        tmp.path(),
        "src/lib.rs",
        "// @generated\n#![allow(dead_code)]\nmod worker;\npub fn logic_in_root() -> u32 { 1 }\n",
    );
    write_file(
        tmp.path(),
        "src/worker.rs",
        "#[allow(clippy::all)]\npub fn bad_group() {}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    #[ignore = \"slow\"]\n    fn unapproved_test() {}\n}\n",
    );

    let (passed, json) = check_json(tmp.path(), &[]);
    assert!(!passed, "expected AST violations to fail");
    let rules = diagnostic_rules(&json);
    assert!(
        rules.contains(&"ast.logic-free-parent".to_owned()),
        "inline @generated comment must not bypass logic-free-parent: {rules:?}"
    );
    assert!(
        rules.contains(&"ast.crate-root-suppression".to_owned()),
        "expected crate-root suppression error: {rules:?}"
    );
    assert!(
        rules.contains(&"ast.lint-group-suppression".to_owned()),
        "expected lint-group suppression error: {rules:?}"
    );
    assert!(
        rules.contains(&"ast.unapproved-ignore".to_owned()),
        "expected unapproved ignore error: {rules:?}"
    );
}

fn seed_positive_edge_case_workspace(root: &Path) {
    write_file(
        root,
        "Cargo.toml",
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/core_lib\", \"crates/macro_crate\", \"crates/legacy_exempt\"]\n",
    );
    write_file(
        root,
        "crates/core_lib/Cargo.toml",
        "[package]\nname = \"core_lib\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[features]\nslow-tests = []\n",
    );
    write_file(
        root,
        "crates/core_lib/src/lib.rs",
        "mod engine;\nmod generated_out;\n\npub use engine::sample;\n",
    );
    write_file(
        root,
        "crates/core_lib/src/generated_out.rs",
        "#![allow(warnings, clippy::allow_attributes, reason = \"generated code\")]\ninclude!(concat!(env!(\"OUT_DIR\"), \"/generated.rs\"));\n",
    );
    write_file(
        root,
        "crates/core_lib/src/engine.rs",
        r##"// #[ignore] #[allow(warnings)]
pub fn sample() -> &'static str {
    r"#![allow(clippy::all)] #[ignore]"
}

#[cfg(test)]
mod tests {
    #[test]
    #[cfg(feature = "slow-tests")]
    #[ignore = "requires slow-tests feature"]
    fn feature_gated_ignore() {}

    #[test]
    #[ignore = "allowlisted in workspace metadata"]
    fn allowlisted_ignore() {}
}
"##,
    );
    write_file(
        root,
        "crates/core_lib/build.rs",
        "use std::fs;\nuse std::path::PathBuf;\n\nfn main() -> std::io::Result<()> {\n    let out_dir = PathBuf::from(std::env::var_os(\"OUT_DIR\").unwrap_or_default());\n    fs::write(out_dir.join(\"generated.rs\"), \"\")\n}\n",
    );
    write_file(
        root,
        "crates/macro_crate/Cargo.toml",
        "[package]\nname = \"macro_crate\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[lib]\nproc-macro = true\n",
    );
    write_file(
        root,
        "crates/macro_crate/src/lib.rs",
        "extern crate proc_macro;\nmod expand;\n\n#[proc_macro]\npub fn helper_in_proc_macro_root(input: proc_macro::TokenStream) -> proc_macro::TokenStream {\n    expand::expand_tokens();\n    input\n}\n",
    );
    write_file(
        root,
        "crates/macro_crate/src/expand.rs",
        "pub(crate) fn expand_tokens() {}\n",
    );
    write_file(
        root,
        "crates/legacy_exempt/Cargo.toml",
        "[package]\nname = \"legacy_exempt\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[lints]\n",
    );
    write_file(
        root,
        "crates/legacy_exempt/src/lib.rs",
        "#![allow(warnings)]\nmod utils;\npub fn legacy() {}\n",
    );
    write_file(
        root,
        "crates/legacy_exempt/src/utils.rs",
        "pub fn legacy_helper() {}\n",
    );
}

#[test]
fn ast_honors_positive_edge_cases_raw_strings_proc_macro_feature_ignores_and_out_dir() {
    let tmp = TempDir::new().expect("tempdir");
    seed_positive_edge_case_workspace(tmp.path());

    let init = run_rsg(tmp.path(), &["init"]);
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    let manifest = std::fs::read_to_string(tmp.path().join("Cargo.toml")).expect("read Cargo.toml");
    let updated = manifest.replace(
        "[workspace.metadata.rust-style-guide]",
        "[workspace.metadata.rust-style-guide]\nallow-ignored-tests = [\"allowlisted_ignore\"]\nexempt-crates = [{ name = \"legacy_exempt\", reason = \"scheduled migration\" }]",
    );
    write_file(tmp.path(), "Cargo.toml", &updated);
    write_file(
        tmp.path(),
        "crates/legacy_exempt/Cargo.toml",
        "[package]\nname = \"legacy_exempt\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[lints]\n",
    );

    let (passed, json) = check_json(tmp.path(), &[]);
    assert!(passed, "expected clean check, got: {json:#}");
    assert_eq!(json["exempt_crates"].as_array().expect("exempt").len(), 1);
}

#[test]
fn emits_deterministic_suppression_audit_large_file_hints_and_diff_base_summary() {
    let tmp = TempDir::new().expect("tempdir");
    init_clean_single_crate(tmp.path(), "audit_demo");

    // Build a >500-line file with one production suppression and one test suppression.
    let mut big_file = String::from(
        "#[expect(clippy::cast_possible_truncation, reason = \"bounded by protocol\")]\npub fn prod_fn(val: usize) -> u32 {\n    val as u32\n}\n\n#[cfg(test)]\nmod tests {\n    #[expect(dead_code, reason = \"test fixture helper\")]\n    fn test_helper() {}\n}\n",
    );
    for idx in 0..505 {
        writeln!(big_file, "// filler line {idx}").expect("write filler line");
    }
    write_file(tmp.path(), "src/lib.rs", &big_file);

    git_init_and_commit(tmp.path(), "initial commit");
    // Modify src/lib.rs after commit so `--diff-base HEAD` reports the crate as touched.
    big_file.push_str("// touched line\n");
    write_file(tmp.path(), "src/lib.rs", &big_file);
    git_commit_all(tmp.path(), "touch lib");

    let (passed, json) = check_json(tmp.path(), &["--diff-base", "HEAD~1"]);
    assert!(passed, "hints and diff-base must be non-blocking: {json:#}");

    let prod = json["suppressions"]["production"]
        .as_array()
        .expect("production suppressions");
    let test = json["suppressions"]["test"]
        .as_array()
        .expect("test suppressions");
    assert_eq!(prod.len(), 1, "expected 1 production suppression: {prod:?}");
    assert_eq!(prod[0]["reason"].as_str(), Some("bounded by protocol"));
    assert_eq!(test.len(), 1, "expected 1 test suppression: {test:?}");
    assert_eq!(test[0]["reason"].as_str(), Some("test fixture helper"));

    let large_files = json["large_files"].as_array().expect("large_files");
    assert_eq!(large_files.len(), 1);
    assert!(large_files[0]["lines"].as_u64().expect("lines") > 500);

    assert_eq!(json["diff_summary"]["base_ref"].as_str(), Some("HEAD~1"));
    assert_eq!(
        json["diff_summary"]["touched_crates"],
        serde_json::json!(["audit_demo"])
    );

    // Also verify human output contains the audit summary, large-file hint, and diff base.
    let human = run_rsg(tmp.path(), &["check", "--diff-base", "HEAD~1"]);
    assert!(human.status.success());
    let stdout = String::from_utf8_lossy(&human.stdout);
    assert!(stdout.contains("suppression audit: 1 production, 1 test"));
    assert!(stdout.contains("reason: bounded by protocol"));
    assert!(stdout.contains("reason: test fixture helper"));
    assert!(stdout.contains("large file hints (1):"));
    assert!(stdout.contains("diff base HEAD~1: 1 file(s), 1 crate(s) touched (audit_demo)"));
}
