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
        "[package]\nname = \"core_lib\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n[features]\nslow-tests = []\n",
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
        "[package]\nname = \"macro_crate\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n[lib]\nproc-macro = true\n",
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
        "[package]\nname = \"legacy_exempt\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n[lints]\n",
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
        "[package]\nname = \"legacy_exempt\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n[lints]\n",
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

#[test]
fn logic_free_parent_exempts_test_bench_example_trees_but_rejects_prod_src() {
    let tmp = TempDir::new().expect("tempdir");
    init_clean_single_crate(tmp.path(), "parent_scope_demo");

    // Clean production parent + child.
    write_file(
        tmp.path(),
        "src/lib.rs",
        "mod domain;\n\npub use domain::answer;\n",
    );
    write_file(
        tmp.path(),
        "src/domain.rs",
        "pub fn answer() -> u32 {\n    42\n}\n",
    );

    // Integration test, bench, and example parents with private helper submodules AND logic.
    write_file(
        tmp.path(),
        "tests/integration/main.rs",
        "#![cfg(test)]\nmod harness;\n\n#[test]\nfn runs_with_helper() {\n    assert_eq!(harness::expected(), parent_scope_demo::answer());\n}\n",
    );
    write_file(
        tmp.path(),
        "tests/integration/harness.rs",
        "pub(crate) fn expected() -> u32 {\n    42\n}\n",
    );
    write_file(
        tmp.path(),
        "benches/throughput/main.rs",
        "mod fixtures;\n\nfn main() {\n    let _ = fixtures::seed();\n}\n",
    );
    write_file(
        tmp.path(),
        "benches/throughput/fixtures.rs",
        "pub(crate) fn seed() -> u32 {\n    parent_scope_demo::answer()\n}\n",
    );
    write_file(
        tmp.path(),
        "examples/demo/main.rs",
        "mod setup;\n\nfn main() {\n    let _ = setup::value();\n}\n",
    );
    write_file(
        tmp.path(),
        "examples/demo/setup.rs",
        "pub(crate) fn value() -> u32 {\n    parent_scope_demo::answer()\n}\n",
    );

    let (passed, json) = check_json(tmp.path(), &["--quick"]);
    assert!(
        passed,
        "test/bench/example parent modules with helpers should pass: {json:#}"
    );

    // Adding logic to a production parent module must still fail.
    write_file(
        tmp.path(),
        "src/domain.rs",
        "mod leaf;\n\npub fn answer() -> u32 {\n    leaf::value()\n}\n",
    );
    write_file(
        tmp.path(),
        "src/domain/leaf.rs",
        "pub(crate) fn value() -> u32 {\n    42\n}\n",
    );

    let (passed, json) = check_json(tmp.path(), &["--quick"]);
    assert!(!passed, "production parent module with logic must fail");
    let rules = diagnostic_rules(&json);
    assert!(
        rules.contains(&"ast.logic-free-parent".to_owned()),
        "expected ast.logic-free-parent in {rules:?}"
    );
}

#[test]
fn large_file_hints_count_only_production_lines_in_src() {
    let tmp = TempDir::new().expect("tempdir");
    init_clean_single_crate(tmp.path(), "large_hint_demo");

    write_file(
        tmp.path(),
        "src/lib.rs",
        "mod big_prod;\nmod small_with_big_tests;\n\npub use big_prod::{Probe, Prod, prod_value};\npub use small_with_big_tests::small_value;\n",
    );

    // Small production file with a huge inline #[cfg(test)] block (>500 total, <20 prod lines).
    let mut small_src =
        String::from("pub fn small_value() -> u32 {\n    1\n}\n\n#[cfg(test)]\nmod tests {\n");
    for idx in 0..520 {
        writeln!(small_src, "    // test filler {idx}").expect("write test filler");
    }
    small_src.push_str(
        "    #[test]\n    fn ok() {\n        assert_eq!(super::small_value(), 1);\n    }\n}\n",
    );
    write_file(tmp.path(), "src/small_with_big_tests.rs", &small_src);

    // Large production file (>500 prod lines) plus a #[cfg(test)] block whose lines must be excluded.
    let mut big_src = String::from(
        "pub fn prod_value() -> u32 {\n    2\n}\n\npub struct Prod;\n\nimpl Prod {\n    #[cfg(test)]\n    fn impl_helper() -> u32 {\n        3\n    }\n}\n\npub trait Probe {\n    #[cfg(test)]\n    fn trait_helper(&self) -> u32 {\n        4\n    }\n}\n\nimpl Probe for Prod {}\n",
    );
    for idx in 0..505 {
        writeln!(big_src, "// prod filler {idx}").expect("write prod filler");
    }
    // The two `#[cfg(test)]` helpers above span four lines each.
    let expected_prod_lines = big_src.lines().count() as u64 + 1 - 8;
    big_src.push_str("\n#[cfg(test)]\nmod tests {\n    use super::{Probe, Prod};\n\n");
    for idx in 0..50 {
        writeln!(big_src, "    // excluded test line {idx}").expect("write excluded test line");
    }
    big_src.push_str(
        "    #[test]\n    fn ok() {\n        assert_eq!(super::prod_value(), 2);\n        assert_eq!(Prod::impl_helper() + Prod.trait_helper(), 7);\n    }\n}\n",
    );
    write_file(tmp.path(), "src/big_prod.rs", &big_src);

    // Large files in tests/, benches/, and examples/ must all be ignored.
    let mut big_test = String::from("#![cfg(test)]\n#[test]\nfn integration_ok() {}\n");
    for idx in 0..520 {
        writeln!(big_test, "// integration filler {idx}").expect("write filler");
    }
    write_file(tmp.path(), "tests/integration.rs", &big_test);

    let mut big_bench = String::from("fn main() {}\n");
    for idx in 0..520 {
        writeln!(big_bench, "// bench filler {idx}").expect("write filler");
    }
    write_file(tmp.path(), "benches/throughput.rs", &big_bench);

    let mut big_example = String::from("fn main() {}\n");
    for idx in 0..520 {
        writeln!(big_example, "// example filler {idx}").expect("write filler");
    }
    write_file(tmp.path(), "examples/demo.rs", &big_example);

    let (passed, json) = check_json(tmp.path(), &["--quick"]);
    assert!(passed, "large-file hints are non-blocking: {json:#}");

    let large_files = json["large_files"].as_array().expect("large_files");
    assert_eq!(
        large_files.len(),
        1,
        "only src/big_prod.rs should be reported: {large_files:?}"
    );
    assert_eq!(large_files[0]["path"].as_str(), Some("src/big_prod.rs"));
    assert_eq!(large_files[0]["lines"].as_u64(), Some(expected_prod_lines));
}

fn seed_async_required_passing_crates(root: &Path) {
    write_file(
        root,
        "crates/sync-adapter/Cargo.toml",
        r#"[package]
name = "sync-adapter"
version = "0.1.0"
edition = "2024"
publish = false

[dependencies]
normal-dep-helper = { path = "../normal-dep-helper" }
mixed-dep-helper = { path = "../mixed-dep-helper" }

[dev-dependencies]
test-support = { path = "../test-support" }
publishable-helper = { path = "../publishable-helper" }
bin-helper = { path = "../bin-helper" }
"#,
    );
    write_file(
        root,
        "crates/sync-adapter/src/lib.rs",
        "use std::task::Poll;\n\npub fn ready_value() -> impl Future<Output = u32> {\n    std::future::poll_fn(|_cx| Poll::Ready(42))\n}\n",
    );

    write_file(
        root,
        "crates/async-declared/Cargo.toml",
        "[package]\nname = \"async-declared\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n[package.metadata.rust-style-guide]\nprofiles = [\"async\"]\n\n[dev-dependencies]\nmixed-dep-helper = { path = \"../mixed-dep-helper\" }\n",
    );
    write_file(
        root,
        "crates/async-declared/src/lib.rs",
        "pub async fn work() -> u32 {\n    async { 1 }.await\n}\n",
    );

    write_file(
        root,
        "crates/test-support/Cargo.toml",
        "[package]\nname = \"test-support\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    write_file(
        root,
        "crates/test-support/src/lib.rs",
        "pub async fn helper() -> u32 {\n    async { 7 }.await\n}\n",
    );

    write_file(
        root,
        "crates/async-in-tests-only/Cargo.toml",
        "[package]\nname = \"async-in-tests-only\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    write_file(
        root,
        "crates/async-in-tests-only/src/lib.rs",
        "pub fn sync_fn() -> u32 {\n    1\n}\n\n#[cfg(test)]\nmod tests {\n    async fn unit_async_helper() -> u32 {\n        super::sync_fn()\n    }\n\n    #[test]\n    fn check_helper_compiles() {\n        let _fut = unit_async_helper();\n    }\n}\n",
    );
    write_file(
        root,
        "crates/async-in-tests-only/tests/integration.rs",
        "#![cfg(test)]\nasync fn int_helper() -> u32 {\n    1\n}\n\n#[test]\nfn ok() {\n    let _fut = int_helper();\n}\n",
    );
}

fn seed_async_required_failing_crates(root: &Path) {
    let simple_async_crates = [
        (
            "missing-async-fn",
            true,
            "pub async fn oops() -> u32 {\n    1\n}\n",
        ),
        (
            "missing-async-impl-fn",
            true,
            "pub struct Oops;\n\nimpl Oops {\n    pub async fn oops() -> u32 {\n        1\n    }\n}\n",
        ),
        (
            "missing-async-trait-fn",
            true,
            "pub trait Oops {\n    async fn oops() -> u32;\n}\n",
        ),
        (
            "mixed-dep-helper",
            true,
            "pub async fn helper() -> u32 {\n    1\n}\n",
        ),
        (
            "exempt-async",
            true,
            "pub async fn helper() -> u32 {\n    1\n}\n",
        ),
        (
            "missing-async-block",
            true,
            "pub fn oops() -> impl Future<Output = u32> {\n    async { 1 }\n}\n",
        ),
        (
            "publishable-helper",
            false,
            "pub async fn helper() -> u32 {\n    async { 1 }.await\n}\n",
        ),
        (
            "normal-dep-helper",
            true,
            "pub async fn helper() -> u32 {\n    async { 1 }.await\n}\n",
        ),
        (
            "unused-helper",
            true,
            "pub async fn helper() -> u32 {\n    async { 1 }.await\n}\n",
        ),
    ];
    for (name, publish_false, src) in simple_async_crates {
        let publish_line = if publish_false {
            "publish = false\n"
        } else {
            "publish = true\n"
        };
        write_file(
            root,
            &format!("crates/{name}/Cargo.toml"),
            &format!(
                "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n{publish_line}"
            ),
        );
        write_file(root, &format!("crates/{name}/src/lib.rs"), src);
    }

    write_file(
        root,
        "crates/bin-helper/Cargo.toml",
        "[package]\nname = \"bin-helper\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    write_file(
        root,
        "crates/bin-helper/src/lib.rs",
        "mod runner;\n\npub use runner::helper;\n",
    );
    write_file(
        root,
        "crates/bin-helper/src/runner.rs",
        "pub async fn helper() -> u32 {\n    async { 1 }.await\n}\n",
    );
    write_file(root, "crates/bin-helper/src/main.rs", "fn main() {}\n");
}

#[test]
fn profile_async_required_enforces_binary_boundary_and_test_support_exemption() {
    let tmp = TempDir::new().expect("tempdir");

    write_file(
        tmp.path(),
        "Cargo.toml",
        r#"[workspace]
resolver = "3"
members = [
    "crates/sync-adapter",
    "crates/async-declared",
    "crates/missing-async-fn",
    "crates/missing-async-block",
    "crates/test-support",
    "crates/async-in-tests-only",
    "crates/publishable-helper",
    "crates/bin-helper",
    "crates/normal-dep-helper",
    "crates/unused-helper",
    "crates/missing-async-impl-fn",
    "crates/missing-async-trait-fn",
    "crates/mixed-dep-helper",
    "crates/exempt-async",
]

[workspace.metadata.rust-style-guide]
exempt-crates = [{ name = "exempt-async", reason = "migration" }]
"#,
    );
    seed_async_required_passing_crates(tmp.path());
    seed_async_required_failing_crates(tmp.path());

    let init = run_rsg(tmp.path(), &["init"]);
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    let (passed, json) = check_json(tmp.path(), &["--quick"]);
    assert!(!passed, "expected profile.async-required failures");

    let mut flagged_crates: Vec<String> = json["diagnostics"]
        .as_array()
        .expect("diagnostics")
        .iter()
        .filter(|diag| diag["rule"] == "profile.async-required")
        .map(|diag| diag["crate_name"].as_str().expect("crate_name").to_owned())
        .collect();
    flagged_crates.sort();

    assert_eq!(
        flagged_crates,
        vec![
            "bin-helper",
            "missing-async-block",
            "missing-async-fn",
            "missing-async-impl-fn",
            "missing-async-trait-fn",
            "mixed-dep-helper",
            "normal-dep-helper",
            "publishable-helper",
            "unused-helper",
        ],
        "unexpected profile.async-required set; full diagnostics: {:#}",
        json["diagnostics"]
    );
}

fn assert_crate_root_suppression_rejected(dir: &Path, rel_path: &str, content: &str) {
    write_file(dir, rel_path, content);
    let (passed, json) = check_json(dir, &["--quick", "--fail-fast"]);
    assert!(!passed, "expected `{rel_path}` suppression to be rejected");
    assert!(
        diagnostic_rules(&json).contains(&"ast.crate-root-suppression".to_owned()),
        "expected ast.crate-root-suppression for `{rel_path}`: {json:#}"
    );
}

#[test]
fn an_integration_test_root_needs_a_plain_cfg_test_and_other_roots_do_not() {
    let tmp = TempDir::new().expect("tempdir");
    init_clean_single_crate(tmp.path(), "test_root_demo");
    // An example is not compiled as a test, so the attribute would leave it empty.
    write_file(tmp.path(), "benches/speed.rs", "fn main() {}\n");
    write_file(tmp.path(), "examples/demo.rs", "fn main() {}\n");
    let test_body = "\n#[test]\nfn runs() {}\n";

    for (attributes, accepted) in [
        ("", false),
        ("#![cfg(unix)]\n", false),
        // Clippy does not take a predicate that contains `test` for test code.
        ("#![cfg(all(test, unix))]\n", false),
        ("#![cfg(test)]\n", true),
        ("#![cfg(test)]\n#![cfg(unix)]\n", true),
    ] {
        write_file(
            tmp.path(),
            "tests/integration/main.rs",
            &format!("//! Tests.\n{attributes}{test_body}"),
        );

        let (passed, json) = check_json(tmp.path(), &["--quick"]);

        assert_eq!(passed, accepted, "`{attributes}`: {json:#}");
        let rules = diagnostic_rules(&json);
        let expected: &[&str] = if accepted {
            &[]
        } else {
            &["ast.ungated-test-root"]
        };
        assert_eq!(rules, expected, "`{attributes}`");
    }
}

#[test]
fn crate_root_suppression_allows_reasoned_disallowed_methods_expect_on_test_bench_example_roots() {
    let tmp = TempDir::new().expect("tempdir");
    write_file(
        tmp.path(),
        "Cargo.toml",
        "[package]\nname = \"async_carveout_demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    write_file(
        tmp.path(),
        "src/lib.rs",
        "pub async fn work() -> u32 {\n    async { 1 }.await\n}\n",
    );
    let init = run_rsg(tmp.path(), &["init", "--profile", "async"]);
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    let valid_test_root = "#![cfg(test)]\n#![expect(clippy::disallowed_methods, reason = \"test harness uses blocking fs\")]\n\n#[test]\nfn reads_manifest() {\n    let _ = std::fs::metadata(\"Cargo.toml\");\n}\n";
    write_file(tmp.path(), "tests/integration.rs", valid_test_root);
    write_file(
        tmp.path(),
        "benches/throughput.rs",
        "#![expect(clippy::disallowed_methods, reason = \"bench setup uses blocking fs\")]\n\nfn main() {\n    let _ = std::fs::metadata(\"Cargo.toml\");\n}\n",
    );
    write_file(
        tmp.path(),
        "examples/demo.rs",
        "#![expect(clippy::disallowed_methods, reason = \"example setup uses blocking fs\")]\n\nfn main() {\n    let _ = std::fs::metadata(\"Cargo.toml\");\n}\n",
    );

    let (passed, json) = check_json(tmp.path(), &["--quick"]);
    assert!(
        passed,
        "reasoned disallowed_methods expect on test/bench/example roots must pass: {json:#}"
    );
    assert_eq!(json["suppressions"]["production"], serde_json::json!([]));
    let test_sups = json["suppressions"]["test"]
        .as_array()
        .expect("test suppressions");
    assert_eq!(
        test_sups.len(),
        3,
        "expected all 3 test/bench/example root suppressions in Stage 6 audit: {test_sups:#?}"
    );
    for sup in test_sups {
        assert_eq!(sup["kind"].as_str(), Some("expect"));
        assert_eq!(
            sup["lints"],
            serde_json::json!(["clippy::disallowed_methods"])
        );
    }

    for bad_test_root in [
        "#![expect(clippy::disallowed_methods)]\n\n#[test]\nfn reads_manifest() {\n    let _ = std::fs::metadata(\"Cargo.toml\");\n}\n",
        "#![allow(clippy::disallowed_methods, reason = \"allow is forbidden\")]\n\n#[test]\nfn reads_manifest() {\n    let _ = std::fs::metadata(\"Cargo.toml\");\n}\n",
        "#![expect(clippy::disallowed_methods, dead_code, reason = \"mixed lints\")]\n\n#[test]\nfn reads_manifest() {\n    let _ = std::fs::metadata(\"Cargo.toml\");\n}\n",
    ] {
        assert_crate_root_suppression_rejected(tmp.path(), "tests/integration.rs", bad_test_root);
    }

    write_file(tmp.path(), "tests/integration.rs", valid_test_root);
    let lib_src = std::fs::read_to_string(tmp.path().join("src/lib.rs")).expect("read lib.rs");
    assert_crate_root_suppression_rejected(
        tmp.path(),
        "src/lib.rs",
        &format!(
            "#![expect(clippy::disallowed_methods, reason = \"prod root must still be rejected\")]\n{lib_src}"
        ),
    );
}

fn seed_out_of_line_test_fixture(root: &Path) {
    write_file(
        root,
        "src/lib.rs",
        "mod prod;\n\n#[cfg(test)]\nmod checks;\n\n#[cfg(test)]\n#[path = \"alt_harness.rs\"]\nmod harness;\n\npub use prod::answer;\n",
    );
    write_file(
        root,
        "src/prod.rs",
        "mod impl_mod;\n\n#[cfg(test)]\n#[path = \"prod_tests.rs\"]\nmod tests;\n\npub use impl_mod::answer;\n",
    );
    write_file(
        root,
        "src/prod/impl_mod.rs",
        "pub fn answer() -> u32 {\n    42\n}\n\nmod inline_box {\n    #[cfg(test)]\n    #[path = \"inline_test.rs\"]\n    mod tests;\n}\n",
    );
    write_file(
        root,
        "src/prod_tests.rs",
        "#[expect(dead_code, reason = \"sibling path-attr test helper\")]\nasync fn prod_test_helper() -> u32 {\n    async { 3 }.await\n}\n",
    );
    write_file(
        root,
        "src/prod/impl_mod/inline_box/inline_test.rs",
        "#[expect(dead_code, reason = \"inline-mod path-attr test helper\")]\nasync fn inline_test_helper() -> u32 {\n    async { 4 }.await\n}\n",
    );

    let mut checks_src = String::from(
        "mod nested;\n\n#[expect(dead_code, reason = \"out-of-line test helper\")]\nasync fn check_helper() -> u32 {\n    nested::deep_helper().await\n}\n",
    );
    for idx in 0..510 {
        writeln!(checks_src, "// test filler {idx}").expect("write filler");
    }
    write_file(root, "src/checks.rs", &checks_src);
    write_file(
        root,
        "src/checks/nested.rs",
        "#[expect(dead_code, reason = \"nested out-of-line test helper\")]\npub(super) async fn deep_helper() -> u32 {\n    async { 1 }.await\n}\n",
    );
    write_file(
        root,
        "src/alt_harness.rs",
        "mod alt_nested;\n\n#[expect(dead_code, reason = \"path-attr test helper\")]\nasync fn harness_helper() -> u32 {\n    alt_nested::sibling_helper().await\n}\n",
    );
    write_file(
        root,
        "src/alt_nested.rs",
        "#[expect(dead_code, reason = \"child of path-attr test helper\")]\npub(super) async fn sibling_helper() -> u32 {\n    async { 2 }.await\n}\n",
    );
}

#[test]
fn out_of_line_cfg_test_modules_and_nested_children_are_treated_as_test_code() {
    let tmp = TempDir::new().expect("tempdir");
    init_clean_single_crate(tmp.path(), "out_of_line_test_demo");
    seed_out_of_line_test_fixture(tmp.path());

    let (passed, json) = check_json(tmp.path(), &["--quick"]);
    assert!(
        passed,
        "out-of-line cfg(test) modules with async/suppressions/>500 lines must pass: {json:#}"
    );
    assert_eq!(json["suppressions"]["production"], serde_json::json!([]));
    assert_eq!(
        json["suppressions"]["test"]
            .as_array()
            .expect("test suppressions")
            .len(),
        6,
        "all 6 out-of-line test suppressions must be audited as test: {json:#}"
    );
    assert_eq!(json["large_files"], serde_json::json!([]));

    // Negative: normal out-of-line production module with `async fn` must still fail.
    write_file(
        tmp.path(),
        "src/prod/impl_mod.rs",
        "pub async fn answer() -> u32 {\n    async { 42 }.await\n}\n",
    );
    let (passed, json) = check_json(tmp.path(), &["--quick", "--fail-fast"]);
    assert!(!passed, "production out-of-line async module must fail");
    assert!(
        diagnostic_rules(&json).contains(&"profile.async-required".to_owned()),
        "expected profile.async-required for src/prod/impl_mod.rs: {json:#}"
    );
}

#[test]
fn cfg_test_handles_not_and_test_in_either_order_while_keeping_not_test_production() {
    let tmp = TempDir::new().expect("tempdir");
    init_clean_single_crate(tmp.path(), "cfg_order_demo");

    write_file(
        tmp.path(),
        "src/lib.rs",
        r#"pub fn sync_ok() -> u32 {
    1
}

#[cfg(all(not(windows), test))]
mod not_first {
    #[expect(dead_code, reason = "test helper")]
    async fn helper_a() -> u32 {
        async { super::sync_ok() }.await
    }
}

#[cfg(all(test, not(windows)))]
mod test_first {
    #[expect(dead_code, reason = "test helper")]
    async fn helper_b() -> u32 {
        async { super::sync_ok() }.await
    }
}
"#,
    );

    let (passed, json) = check_json(tmp.path(), &["--quick"]);
    assert!(
        passed,
        "both all(not(windows), test) and all(test, not(windows)) must be treated as test: {json:#}"
    );
    assert_eq!(json["suppressions"]["production"], serde_json::json!([]));
    assert_eq!(
        json["suppressions"]["test"]
            .as_array()
            .expect("test suppressions")
            .len(),
        2
    );

    // Negative: #[cfg(not(test))] must remain production and trigger profile.async-required.
    write_file(
        tmp.path(),
        "src/lib.rs",
        "#[cfg(not(test))]\npub async fn prod_only() -> u32 {\n    async { 1 }.await\n}\n",
    );
    let (passed, json) = check_json(tmp.path(), &["--quick", "--fail-fast"]);
    assert!(!passed, "#[cfg(not(test))] async fn must fail");
    assert!(
        diagnostic_rules(&json).contains(&"profile.async-required".to_owned()),
        "expected profile.async-required for #[cfg(not(test))]: {json:#}"
    );
}

#[test]
fn test_only_classification_follows_cfg_semantics_and_module_file_rules() {
    let tmp = TempDir::new().expect("tempdir");
    write_file(
        tmp.path(),
        "Cargo.toml",
        "[package]\nname = \"cfg_semantics_demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n[features]\nextra = []\n\n[[test]]\nname = \"custom_it\"\npath = \"src/custom_it.rs\"\n",
    );
    write_file(
        tmp.path(),
        "src/lib.rs",
        r#"#[cfg(any(test, feature = "extra"))]
mod maybe_prod;
#[cfg(not(not(test)))]
mod double_not;
mod file_level;
#[cfg(test)]
mod r#type;
mod r#match {
    mod raw_prod;
}
#[cfg(test)]
#[path = "match/raw_prod.rs"]
mod raw_alias;
#[cfg_attr(version("1.70"), expect(dead_code, reason = "unknown predicate"))]
mod unknown_predicate {}
"#,
    );
    let async_src = "async fn helper() -> u32 {\n    1\n}\n";
    for path in [
        "src/maybe_prod.rs",
        "src/double_not.rs",
        "src/type.rs",
        "src/match/raw_prod.rs",
        "src/custom_it.rs",
    ] {
        write_file(tmp.path(), path, async_src);
    }
    write_file(
        tmp.path(),
        "src/file_level.rs",
        &format!("#![cfg(test)]\n\n{async_src}"),
    );
    assert!(run_rsg(tmp.path(), &["init"]).status.success());

    // Only the first async site per crate is reported, so remove each production site in turn.
    let async_site = || {
        let (_, json) = check_json(tmp.path(), &["--quick", "--fail-fast"]);
        assert_eq!(
            json["suppressions"]["production"].as_array().map(Vec::len),
            Some(1),
            "suppression behind an unknown predicate stays audited: {json:#}"
        );
        json["diagnostics"]
            .as_array()
            .expect("diagnostics")
            .iter()
            .find(|diag| diag["rule"] == "profile.async-required")
            .map(|diag| diag["path"].as_str().expect("path").to_owned())
    };
    for production_file in ["src/match/raw_prod.rs", "src/maybe_prod.rs"] {
        assert_eq!(async_site().as_deref(), Some(production_file));
        write_file(tmp.path(), production_file, "");
    }
    assert_eq!(async_site(), None, "remaining async files are test-only");
}
