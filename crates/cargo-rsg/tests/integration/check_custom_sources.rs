//! Offline CLI integration tests for discovering and checking crate sources outside standard directories.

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

fn check_json(dir: &Path, extra_args: &[&str]) -> (bool, Value) {
    let mut args = vec!["check", "--quick", "--fail-fast", "--format", "json"];
    args.extend_from_slice(extra_args);
    let output = run_rsg(dir, &args);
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

fn suppression_paths(json: &Value, bucket: &str) -> Vec<String> {
    json["suppressions"][bucket]
        .as_array()
        .expect("suppression bucket array")
        .iter()
        .map(|entry| entry["path"].as_str().expect("suppression path").to_owned())
        .collect()
}

fn write_custom_lib_and_bin_fixture(root: &Path) {
    write_file(
        root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/custom_lib\", \"crates/custom_bin\"]\nresolver = \"3\"\n",
    );

    // Library at custom path outside `src/`, with crate-root suppression, async child, and grab-bag child.
    write_file(
        root,
        "crates/custom_lib/Cargo.toml",
        "[package]\nname = \"custom_lib\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n[lib]\npath = \"lib/root.rs\"\n",
    );
    write_file(
        root,
        "crates/custom_lib/lib/root.rs",
        "#![allow(dead_code, reason = \"test fixture\")]\n\npub mod child;\npub mod utils;\n",
    );
    write_file(
        root,
        "crates/custom_lib/lib/child.rs",
        "pub async fn fetch() -> u32 {\n    core::future::ready(1).await\n}\n",
    );
    write_file(
        root,
        "crates/custom_lib/lib/utils.rs",
        "pub fn helper() -> u32 {\n    2\n}\n",
    );

    // Binary at custom path outside `src/`, with crate-root suppression and async child module.
    write_file(
        root,
        "crates/custom_bin/Cargo.toml",
        "[package]\nname = \"custom_bin\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n[[bin]]\nname = \"custom_bin\"\npath = \"app/entry.rs\"\n",
    );
    write_file(
        root,
        "crates/custom_bin/app/entry.rs",
        "#![allow(unused, reason = \"test fixture\")]\n\nmod worker;\n\nfn main() {\n    let _ = worker::run;\n}\n",
    );
    write_file(
        root,
        "crates/custom_bin/app/worker.rs",
        "pub(crate) async fn run() {\n    core::future::ready(()).await;\n}\n",
    );
}

#[test]
fn custom_lib_and_bin_roots_and_children_are_checked() {
    let tmp = TempDir::new().expect("tempdir");
    write_custom_lib_and_bin_fixture(tmp.path());
    init_workspace(tmp.path());

    let (passed, json) = check_json(tmp.path(), &[]);
    assert!(!passed, "expected custom lib/bin violations to fail check");

    for (rule, path) in [
        (
            "ast.crate-root-suppression",
            "crates/custom_lib/lib/root.rs",
        ),
        ("profile.async-required", "crates/custom_lib/lib/child.rs"),
        ("source.grab-bag-name", "crates/custom_lib/lib/utils.rs"),
        (
            "ast.crate-root-suppression",
            "crates/custom_bin/app/entry.rs",
        ),
        ("profile.async-required", "crates/custom_bin/app/worker.rs"),
    ] {
        assert!(
            has_diag(&json, rule, path),
            "expected `{rule}` at `{path}`; diagnostics: {:?}",
            diagnostics(&json)
        );
    }

    let prod_suppressions = suppression_paths(&json, "production");
    assert!(
        prod_suppressions.contains(&"crates/custom_lib/lib/root.rs".to_owned()),
        "expected custom lib root suppression in production bucket: {prod_suppressions:?}"
    );
    assert!(
        prod_suppressions.contains(&"crates/custom_bin/app/entry.rs".to_owned()),
        "expected custom bin root suppression in production bucket: {prod_suppressions:?}"
    );
}

fn write_path_attr_fixture(root: &Path) {
    write_file(
        root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/prod_path\", \"crates/test_path\"]\nresolver = \"3\"\n",
    );

    // Crate 1: `#[path]` loads a production file outside `src/` (and a child of it) AND also includes it in tests.
    write_file(
        root,
        "crates/prod_path/Cargo.toml",
        "[package]\nname = \"prod_path\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    write_file(
        root,
        "crates/prod_path/src/lib.rs",
        "#[path = \"../extra/prod_mod.rs\"]\npub mod prod_mod;\n",
    );
    write_file(
        root,
        "crates/prod_path/extra/prod_mod.rs",
        "pub mod nested;\n\n#[expect(dead_code, reason = \"test fixture\")]\nfn internal_prod() {}\n",
    );
    write_file(
        root,
        "crates/prod_path/extra/nested.rs",
        "pub async fn nested_async() {\n    core::future::ready(()).await;\n}\n",
    );
    write_file(
        root,
        "crates/prod_path/tests/integration.rs",
        "#![cfg(test)]\n#[path = \"../extra/prod_mod.rs\"]\nmod prod_mod_reused;\n\n#[test]\nfn smoke() {}\n",
    );

    // Crate 2: `#[path]` loads a file outside `src/` ONLY under `#[cfg(test)]`.
    write_file(
        root,
        "crates/test_path/Cargo.toml",
        "[package]\nname = \"test_path\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    write_file(
        root,
        "crates/test_path/src/lib.rs",
        "pub mod core_logic;\n\n#[cfg(test)]\n#[path = \"../extra/test_only.rs\"]\nmod test_only;\n",
    );
    write_file(
        root,
        "crates/test_path/src/core_logic.rs",
        "pub fn ok() -> u32 {\n    42\n}\n",
    );
    write_file(
        root,
        "crates/test_path/extra/test_only.rs",
        "#[expect(dead_code, reason = \"test fixture\")]\nasync fn test_async_helper() {\n    core::future::ready(()).await;\n}\n",
    );
}

#[test]
fn path_attr_modules_outside_standard_dirs_are_checked_and_classified() {
    let tmp = TempDir::new().expect("tempdir");
    write_path_attr_fixture(tmp.path());
    init_workspace(tmp.path());

    let (passed, json) = check_json(tmp.path(), &[]);
    assert!(!passed, "expected prod_path async violation to fail check");

    // `prod_path` must report `profile.async-required` on the child of the `#[path]` module.
    assert!(
        has_diag(
            &json,
            "profile.async-required",
            "crates/prod_path/extra/nested.rs"
        ),
        "expected async-required on nested child of #[path] module; diagnostics: {:?}",
        diagnostics(&json)
    );

    // `test_path` must NOT report `profile.async-required` because `extra/test_only.rs` is only reached in tests.
    assert!(
        !diagnostics(&json).iter().any(|d| {
            d["rule"].as_str() == Some("profile.async-required")
                && d["crate_name"].as_str() == Some("test_path")
        }),
        "test-only #[path] module should not trigger profile.async-required; diagnostics: {:?}",
        diagnostics(&json)
    );

    let prod_suppressions = suppression_paths(&json, "production");
    let test_suppressions = suppression_paths(&json, "test");

    // `extra/prod_mod.rs` is reachable in production (even though also included from `tests/`), so it is production.
    assert!(
        prod_suppressions.contains(&"crates/prod_path/extra/prod_mod.rs".to_owned()),
        "expected prod_mod.rs in production suppressions: {prod_suppressions:?}"
    );
    assert!(
        !test_suppressions.contains(&"crates/prod_path/extra/prod_mod.rs".to_owned()),
        "prod_mod.rs should not be classified as test-only: {test_suppressions:?}"
    );

    // `extra/test_only.rs` is only reachable under `#[cfg(test)]`, so it is test code.
    assert!(
        test_suppressions.contains(&"crates/test_path/extra/test_only.rs".to_owned()),
        "expected test_only.rs in test suppressions: {test_suppressions:?}"
    );
    assert!(
        !prod_suppressions.contains(&"crates/test_path/extra/test_only.rs".to_owned()),
        "test_only.rs should not be in production suppressions: {prod_suppressions:?}"
    );
}

#[test]
fn custom_test_bench_and_example_roots_are_treated_as_test_code() {
    let tmp = TempDir::new().expect("tempdir");
    write_file(
        tmp.path(),
        "Cargo.toml",
        r#"[package]
name = "custom_targets"
version = "0.1.0"
edition = "2024"
publish = false

[[test]]
name = "custom_suite"
path = "custom_tests/suite.rs"

[[bench]]
name = "custom_bench"
path = "custom_benches/bench.rs"
harness = false

[[example]]
name = "custom_demo"
path = "custom_examples/demo.rs"
"#,
    );
    write_file(
        tmp.path(),
        "src/lib.rs",
        "pub fn answer() -> u32 {\n    42\n}\n",
    );
    write_file(
        tmp.path(),
        "custom_tests/suite.rs",
        "#![cfg(test)]\nmod harness;\n\n#[expect(dead_code, reason = \"test fixture\")]\nasync fn suite_async() {\n    core::future::ready(()).await;\n}\n\n#[test]\nfn runs() {\n    let _ = harness::value;\n}\n",
    );
    write_file(
        tmp.path(),
        "custom_tests/harness.rs",
        "#[expect(dead_code, reason = \"test fixture\")]\nasync fn unused_helper() {\n    core::future::ready(()).await;\n}\n\npub(crate) async fn value() -> u32 {\n    core::future::ready(1).await\n}\n",
    );
    write_file(
        tmp.path(),
        "custom_benches/bench.rs",
        "#[expect(dead_code, reason = \"bench fixture\")]\nasync fn bench_async() {\n    core::future::ready(()).await;\n}\n\nfn main() {}\n",
    );
    write_file(
        tmp.path(),
        "custom_examples/demo.rs",
        "#[expect(dead_code, reason = \"example fixture\")]\nasync fn example_async() {\n    core::future::ready(()).await;\n}\n\nfn main() {}\n",
    );

    init_workspace(tmp.path());

    let (passed, json) = check_json(tmp.path(), &[]);
    assert!(
        passed,
        "custom test/bench/example roots should pass as test code; diagnostics: {:?}",
        diagnostics(&json)
    );

    let prod_suppressions = suppression_paths(&json, "production");
    assert!(
        prod_suppressions.is_empty(),
        "no production suppressions expected: {prod_suppressions:?}"
    );

    let test_suppressions = suppression_paths(&json, "test");
    for expected in [
        "custom_tests/suite.rs",
        "custom_tests/harness.rs",
        "custom_benches/bench.rs",
        "custom_examples/demo.rs",
    ] {
        assert!(
            test_suppressions.contains(&expected.to_owned()),
            "expected `{expected}` in test suppressions: {test_suppressions:?}"
        );
    }
}

#[test]
fn package_root_target_does_not_walk_target_nested_members_or_unrelated_dirs() {
    let tmp = TempDir::new().expect("tempdir");
    write_file(
        tmp.path(),
        "Cargo.toml",
        r#"[workspace]
members = [".", "crates/nested"]
resolver = "3"

[package]
name = "root_pkg"
version = "0.1.0"
edition = "2024"
publish = false

[lib]
path = "lib.rs"
"#,
    );
    write_file(
        tmp.path(),
        "lib.rs",
        "#[expect(dead_code, reason = \"root lib fixture\")]\nfn root_internal() {}\n\npub fn root_value() -> u32 {\n    1\n}\n",
    );

    // Build script at package root stays out of scope.
    write_file(
        tmp.path(),
        "build.rs",
        "#[expect(dead_code, reason = \"build script fixture\")]\nasync fn build_script_async() {\n    core::future::ready(()).await;\n}\n\nfn main() {}\n",
    );

    // Files in `target/` and unrelated directories must not be scanned.
    write_file(
        tmp.path(),
        "target/utils.rs",
        "#[expect(dead_code, reason = \"target fixture\")]\npub async fn in_target() {}\n",
    );
    write_file(
        tmp.path(),
        "unrelated/utils.rs",
        "#[expect(dead_code, reason = \"unrelated fixture\")]\npub async fn in_unrelated() {}\n",
    );

    // Nested workspace member: should only be scanned once under its own crate name.
    write_file(
        tmp.path(),
        "crates/nested/Cargo.toml",
        "[package]\nname = \"nested\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    write_file(
        tmp.path(),
        "crates/nested/src/lib.rs",
        "#[expect(dead_code, reason = \"nested fixture\")]\nfn nested_internal() {}\n\npub fn nested_value() -> u32 {\n    2\n}\n",
    );

    init_workspace(tmp.path());

    let (passed, json) = check_json(tmp.path(), &[]);
    assert!(
        passed,
        "target/, unrelated/, and build.rs should not trigger diagnostics; diagnostics: {:?}",
        diagnostics(&json)
    );

    let prod_suppressions = json["suppressions"]["production"]
        .as_array()
        .expect("production suppressions");
    assert!(
        prod_suppressions
            .iter()
            .any(|entry| entry["path"].as_str() == Some("lib.rs")),
        "expected package-root lib.rs itself to be scanned: {prod_suppressions:?}"
    );
    for entry in prod_suppressions {
        let path = entry["path"].as_str().expect("path");
        assert!(
            !path.starts_with("target/") && !path.starts_with("unrelated/") && path != "build.rs",
            "unexpected suppression scanned from excluded path: {entry:?}"
        );
    }

    // `crates/nested/src/lib.rs` must appear exactly once, owned by `nested` (not `root_pkg`).
    let nested_entries: Vec<&Value> = prod_suppressions
        .iter()
        .filter(|entry| entry["path"].as_str() == Some("crates/nested/src/lib.rs"))
        .collect();
    assert_eq!(
        nested_entries.len(),
        1,
        "nested member file should be scanned exactly once: {nested_entries:?}"
    );
    assert_eq!(nested_entries[0]["crate_name"].as_str(), Some("nested"));
}

fn write_generated_and_exempt_fixture(root: &Path) {
    write_file(
        root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/active\", \"crates/legacy\"]\nresolver = \"3\"\n",
    );

    // Active crate with custom lib root, a generated child, a `#[path]` pointing into `src/`,
    // and a reused child also referenced from a custom test root.
    write_file(
        root,
        "crates/active/Cargo.toml",
        r#"[package]
name = "active"
version = "0.1.0"
edition = "2024"
publish = false

[lib]
path = "lib/root.rs"

[[test]]
name = "active_suite"
path = "custom_tests/suite.rs"
"#,
    );
    write_file(
        root,
        "crates/active/lib/root.rs",
        "pub mod generated;\n#[path = \"../src/in_src.rs\"]\npub mod in_src;\npub mod reused;\n",
    );
    write_file(
        root,
        "crates/active/lib/generated.rs",
        "#[expect(dead_code, reason = \"generated fixture\")]\nfn generated_internal() {}\n\npub async fn generated_async() {\n    core::future::ready(()).await;\n}\n",
    );
    write_file(
        root,
        "crates/active/src/in_src.rs",
        "#[expect(dead_code, reason = \"src fixture\")]\nfn in_src_helper() {}\n\npub fn ok() -> u32 {\n    1\n}\n",
    );
    write_file(
        root,
        "crates/active/lib/reused.rs",
        "#[expect(dead_code, reason = \"reused fixture\")]\nfn reused_helper() {}\n\npub fn reused_val() -> u32 {\n    2\n}\n",
    );
    write_file(
        root,
        "crates/active/custom_tests/suite.rs",
        "#![cfg(test)]\n#[expect(unreachable_pub, reason = \"reused module re-included in test\")]\n#[path = \"../lib/reused.rs\"]\nmod reused_again;\n\n#[test]\nfn checks_reused() {\n    assert_eq!(reused_again::reused_val(), 2);\n}\n",
    );

    // Exempt crate with custom lib root, banned naming, async fn, and test-only `#[path]`.
    write_file(
        root,
        "crates/legacy/Cargo.toml",
        "[package]\nname = \"legacy\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n[lib]\npath = \"lib/root.rs\"\n",
    );
    write_file(
        root,
        "crates/legacy/lib/root.rs",
        "#![allow(dead_code, reason = \"legacy fixture\")]\n\npub mod utils;\n\n#[cfg(test)]\n#[path = \"../extra/legacy_test.rs\"]\nmod legacy_test;\n",
    );
    write_file(
        root,
        "crates/legacy/lib/utils.rs",
        "pub async fn legacy_async() {}\n",
    );
    write_file(
        root,
        "crates/legacy/extra/legacy_test.rs",
        "#[allow(unused, reason = \"legacy test fixture\")]\nfn legacy_test_helper() {}\n",
    );
}

#[test]
fn generated_paths_deduplication_and_exempt_stage6_audit() {
    let tmp = TempDir::new().expect("tempdir");
    write_generated_and_exempt_fixture(tmp.path());
    init_workspace(tmp.path());

    // Add `generated-paths` and mark `legacy` as exempt in root `Cargo.toml`.
    let root_toml = read_file(tmp.path(), "Cargo.toml");
    let mut updated = root_toml.replace(
        "[workspace.metadata.rust-style-guide]",
        "[workspace.metadata.rust-style-guide]\ngenerated-paths = [\"crates/active/lib/generated.rs\"]",
    );
    updated.push_str(
        "\n[[workspace.metadata.rust-style-guide.exempt-crates]]\nname = \"legacy\"\nreason = \"legacy crate migration\"\n",
    );
    write_file(tmp.path(), "Cargo.toml", &updated);
    // Remove `[lints] workspace = true` from exempt crate so it doesn't emit unrelated compile issues.
    let legacy_toml = read_file(tmp.path(), "crates/legacy/Cargo.toml")
        .replace("\n[lints]\nworkspace = true\n", "\n");
    write_file(tmp.path(), "crates/legacy/Cargo.toml", &legacy_toml);

    let (passed, json) = check_json(tmp.path(), &[]);
    assert!(
        passed,
        "generated-paths and exempt crate should produce no Stage 1 errors; diagnostics: {:?}",
        diagnostics(&json)
    );

    let prod_paths = suppression_paths(&json, "production");
    assert!(
        !prod_paths.contains(&"crates/active/lib/generated.rs".to_owned()),
        "generated file must not be audited: {prod_paths:?}"
    );
    assert_eq!(
        prod_paths
            .iter()
            .filter(|p| p.as_str() == "crates/active/src/in_src.rs")
            .count(),
        1,
        "file in src/ also reached via #[path] must be reported exactly once: {prod_paths:?}"
    );
    assert_eq!(
        prod_paths
            .iter()
            .filter(|p| p.as_str() == "crates/active/lib/reused.rs")
            .count(),
        1,
        "custom file reached by both lib and test must be reported once in production: {prod_paths:?}"
    );

    let test_paths = suppression_paths(&json, "test");
    assert!(
        !test_paths.contains(&"crates/active/lib/reused.rs".to_owned()),
        "reused production file must not also be reported in test bucket: {test_paths:?}"
    );

    let exempt_prod = suppression_paths(&json, "exempt_production");
    assert!(
        exempt_prod.contains(&"crates/legacy/lib/root.rs".to_owned()),
        "exempt crate custom lib root must appear in Stage 6 exempt_production: {exempt_prod:?}"
    );

    let exempt_test = suppression_paths(&json, "exempt_test");
    assert!(
        exempt_test.contains(&"crates/legacy/extra/legacy_test.rs".to_owned()),
        "exempt crate test-only #[path] module must appear in Stage 6 exempt_test: {exempt_test:?}"
    );
}

fn write_prod_in_test_dirs_fixture(root: &Path) {
    write_file(
        root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/lib_loads_tests\", \"crates/bin_in_examples\", \"crates/reused_in_tests\"]\nresolver = \"3\"\n",
    );

    // Crate 1: library loads a file from `tests/` via `#[path]`.
    write_file(
        root,
        "crates/lib_loads_tests/Cargo.toml",
        "[package]\nname = \"lib_loads_tests\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    write_file(
        root,
        "crates/lib_loads_tests/src/lib.rs",
        "#[path = \"../tests/helper.rs\"]\npub mod helper;\n",
    );
    write_file(
        root,
        "crates/lib_loads_tests/tests/helper.rs",
        "pub async fn lib_async() {\n    core::future::ready(()).await;\n}\n",
    );

    // Crate 2: `[[bin]]` root under `examples/` with a child module.
    write_file(
        root,
        "crates/bin_in_examples/Cargo.toml",
        "[package]\nname = \"bin_in_examples\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\nautoexamples = false\n\n[[bin]]\nname = \"tool\"\npath = \"examples/tool.rs\"\n",
    );
    write_file(
        root,
        "crates/bin_in_examples/examples/tool.rs",
        "#![allow(unused, reason = \"test fixture\")]\n\nmod worker;\n\nfn main() {\n    let _ = worker::run;\n}\n",
    );
    write_file(
        root,
        "crates/bin_in_examples/examples/worker.rs",
        "pub(crate) async fn run() {\n    core::future::ready(()).await;\n}\n",
    );

    // Crate 3: file in `tests/` used by both the library and an integration test.
    write_file(
        root,
        "crates/reused_in_tests/Cargo.toml",
        "[package]\nname = \"reused_in_tests\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    write_file(
        root,
        "crates/reused_in_tests/src/lib.rs",
        "#[path = \"../tests/reused.rs\"]\npub mod reused;\n",
    );
    write_file(
        root,
        "crates/reused_in_tests/tests/reused.rs",
        "#[expect(dead_code, reason = \"reused fixture\")]\nfn internal() {}\n\npub async fn reused_async() {\n    core::future::ready(()).await;\n}\n",
    );
    write_file(
        root,
        "crates/reused_in_tests/tests/suite.rs",
        "#![cfg(test)]\nmod reused;\n\n#[test]\nfn checks() {\n    let _ = reused::reused_async;\n}\n",
    );
}

#[test]
fn production_code_in_test_or_example_dirs_is_classified_as_production() {
    let tmp = TempDir::new().expect("tempdir");
    write_prod_in_test_dirs_fixture(tmp.path());
    init_workspace(tmp.path());

    let (passed, json) = check_json(tmp.path(), &[]);
    assert!(
        !passed,
        "expected production code in tests/ and examples/ to fail check"
    );

    for (rule, path) in [
        (
            "profile.async-required",
            "crates/lib_loads_tests/tests/helper.rs",
        ),
        (
            "ast.crate-root-suppression",
            "crates/bin_in_examples/examples/tool.rs",
        ),
        (
            "profile.async-required",
            "crates/bin_in_examples/examples/worker.rs",
        ),
        (
            "profile.async-required",
            "crates/reused_in_tests/tests/reused.rs",
        ),
    ] {
        assert!(
            has_diag(&json, rule, path),
            "expected `{rule}` at `{path}`; diagnostics: {:?}",
            diagnostics(&json)
        );
    }

    let prod_suppressions = suppression_paths(&json, "production");
    let test_suppressions = suppression_paths(&json, "test");
    assert!(
        prod_suppressions.contains(&"crates/bin_in_examples/examples/tool.rs".to_owned()),
        "expected examples/tool.rs in production suppressions: {prod_suppressions:?}"
    );
    assert_eq!(
        prod_suppressions
            .iter()
            .filter(|p| p.as_str() == "crates/reused_in_tests/tests/reused.rs")
            .count(),
        1,
        "expected tests/reused.rs once in production suppressions: {prod_suppressions:?}"
    );
    assert!(
        !test_suppressions.contains(&"crates/reused_in_tests/tests/reused.rs".to_owned()),
        "tests/reused.rs must not be classified as test code: {test_suppressions:?}"
    );
}

#[test]
fn ordinary_integration_test_tree_remains_test_code() {
    let tmp = TempDir::new().expect("tempdir");
    write_file(
        tmp.path(),
        "Cargo.toml",
        "[package]\nname = \"std_integration_tests\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    write_file(
        tmp.path(),
        "src/lib.rs",
        "pub fn answer() -> u32 {\n    42\n}\n",
    );
    write_file(
        tmp.path(),
        "tests/integration/main.rs",
        "#![cfg(test)]\nmod support_mod;\n\n#[expect(dead_code, reason = \"test fixture\")]\nasync fn main_async() {\n    core::future::ready(()).await;\n}\n\n#[test]\nfn runs() {\n    let _ = support_mod::helper;\n}\n",
    );
    write_file(
        tmp.path(),
        "tests/integration/support_mod.rs",
        "#[expect(dead_code, reason = \"test fixture\")]\nasync fn helper_unused() {\n    core::future::ready(()).await;\n}\n\npub(crate) async fn helper() {\n    core::future::ready(()).await;\n}\n",
    );

    init_workspace(tmp.path());

    let (passed, json) = check_json(tmp.path(), &[]);
    assert!(
        passed,
        "ordinary tests/integration/ tree should remain test code; diagnostics: {:?}",
        diagnostics(&json)
    );
    assert!(
        suppression_paths(&json, "production").is_empty(),
        "no production suppressions expected"
    );
    let test_suppressions = suppression_paths(&json, "test");
    for expected in [
        "tests/integration/main.rs",
        "tests/integration/support_mod.rs",
    ] {
        assert!(
            test_suppressions.contains(&expected.to_owned()),
            "expected `{expected}` in test suppressions: {test_suppressions:?}"
        );
    }
}

#[test]
fn custom_lib_root_counts_production_files_outside_src_for_logic_free_parent() {
    let tmp = TempDir::new().expect("tempdir");
    let manifest = "[package]\nname = \"custom_root_logic\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n[lib]\npath = \"lib/root.rs\"\n";
    write_file(tmp.path(), "Cargo.toml", manifest);
    write_file(
        tmp.path(),
        "lib/root.rs",
        "#[cfg(test)]\nmod tests;\n\npub fn answer() -> u32 {\n    42\n}\n",
    );
    write_file(tmp.path(), "lib/tests.rs", "#[test]\nfn runs() {}\n");
    init_workspace(tmp.path());

    let (_, json) = check_json(tmp.path(), &[]);
    assert!(
        !has_diag(&json, "ast.logic-free-parent", "lib/root.rs"),
        "a lone production file may contain code: {:?}",
        diagnostics(&json)
    );

    let updated = read_file(tmp.path(), "Cargo.toml")
        + "\n[[bin]]\nname = \"tool\"\npath = \"app/entry.rs\"\n";
    write_file(tmp.path(), "Cargo.toml", &updated);
    write_file(tmp.path(), "app/entry.rs", "fn main() {}\n");
    let (_, json) = check_json(tmp.path(), &[]);
    assert!(
        has_diag(&json, "ast.logic-free-parent", "lib/root.rs"),
        "a second production file outside src/ makes the crate multi-file: {:?}",
        diagnostics(&json)
    );
}

#[test]
fn raw_path_attribute_and_production_use_of_a_test_root_do_not_escape() {
    let tmp = TempDir::new().expect("tempdir");
    write_file(
        tmp.path(),
        "Cargo.toml",
        "[package]\nname = \"shared_root\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    write_file(
        tmp.path(),
        "src/lib.rs",
        "#[r#path = \"../extra/work.rs\"]\npub mod work;\n#[path = \"../tests/integration.rs\"]\nmod shared;\n",
    );
    write_file(
        tmp.path(),
        "extra/work.rs",
        "pub async fn work() {\n    core::future::ready(()).await;\n}\n",
    );
    write_file(
        tmp.path(),
        "tests/integration.rs",
        "#![expect(clippy::disallowed_methods, reason = \"only allowed in test builds\")]\n\n#[test]\nfn runs() {}\n",
    );
    init_workspace(tmp.path());

    let (_, json) = check_json(tmp.path(), &[]);
    for (rule, path) in [
        ("profile.async-required", "extra/work.rs"),
        ("ast.crate-root-suppression", "tests/integration.rs"),
    ] {
        assert!(
            has_diag(&json, rule, path),
            "expected `{rule}` at `{path}`; diagnostics: {:?}",
            diagnostics(&json)
        );
    }
    // The attribute would take the file away from the production build.
    assert!(
        !has_diag(&json, "ast.ungated-test-root", "tests/integration.rs"),
        "diagnostics: {:?}",
        diagnostics(&json)
    );
}
