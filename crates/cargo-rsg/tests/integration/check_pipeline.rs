//! Offline CLI integration tests for `cargo rsg check` pipeline stages, `--quick`, `--fail-fast`, and `--ci`.

use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;
use tempfile::TempDir;

use crate::support::{cargo_rsg_bin, run_rsg, run_rsg_without_tool, write_file};

fn run_rsg_with_path(dir: &Path, args: &[&str], prepend_bin: &Path) -> Output {
    let existing = env::var_os("PATH").unwrap_or_default();
    let mut paths = vec![prepend_bin.to_path_buf()];
    paths.extend(env::split_paths(&existing));
    let joined = env::join_paths(paths).expect("join PATH");

    Command::new(cargo_rsg_bin())
        .arg("rsg")
        .args(args)
        .env("PATH", joined)
        .current_dir(dir)
        .output()
        .expect("execute cargo-rsg with custom PATH")
}

fn write_stub(bin_dir: &Path, name: &str, script: &str) {
    let path = bin_dir.join(name);
    fs::write(&path, script).expect("write stub script");
    let mut perms = fs::metadata(&path).expect("stub metadata").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&path, perms).expect("chmod stub");
}

fn init_library_fixture(root: &Path, with_deny: bool) {
    write_file(
        root,
        "Cargo.toml",
        r#"[package]
name = "demo-lib"
version = "0.1.0"
edition = "2024"
publish = true

[features]
default = ["extra"]
extra = []
"#,
    );
    write_file(
        root,
        "src/lib.rs",
        "//! Demo library.\n\n/// Return a fixed value.\npub fn value() -> u32 {\n    7\n}\n",
    );

    let mut init_args = vec!["init", "--profile", "library"];
    if with_deny {
        init_args.push("--with-deny");
    }
    let init = run_rsg(root, &init_args);
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );
}

fn stage_status<'a>(json: &'a Value, name: &str) -> &'a str {
    json["stages"]
        .as_array()
        .expect("stages array")
        .iter()
        .find(|stage| stage["name"] == name)
        .and_then(|stage| stage["status"].as_str())
        .expect("stage present")
}

#[test]
fn pipeline_default_and_quick_mode() {
    let dir = TempDir::new().expect("tempdir");
    init_library_fixture(dir.path(), false);

    // 1. Clean default run passes all 6 stages including feature-matrix compilation.
    let clean = run_rsg(dir.path(), &["check", "--format", "json"]);
    assert!(
        clean.status.success(),
        "expected clean check to pass:\n{}",
        String::from_utf8_lossy(&clean.stdout)
    );
    let clean_json: Value = serde_json::from_slice(&clean.stdout).expect("valid JSON");
    for stage in ["custom", "fmt", "clippy", "doc", "test", "audit"] {
        assert_eq!(stage_status(&clean_json, stage), "passed");
    }

    // 2. --quick skips docs and tests and warns that the run is not final.
    let quick_human = run_rsg(dir.path(), &["check", "--quick"]);
    assert!(quick_human.status.success());
    let quick_stdout = String::from_utf8_lossy(&quick_human.stdout);
    assert!(quick_stdout.lines().any(|line| {
        line.starts_with("WARNING:")
            && line.contains("--quick")
            && line.contains("`cargo rsg check`")
    }));

    let quick_json_out = run_rsg(dir.path(), &["check", "--quick", "--format", "json"]);
    assert!(quick_json_out.status.success());
    let quick_json: Value = serde_json::from_slice(&quick_json_out.stdout).expect("valid JSON");
    assert_eq!(quick_json["quick"], true);
    assert_eq!(stage_status(&quick_json, "clippy"), "passed");
    assert_eq!(stage_status(&quick_json, "doc"), "skipped");
    assert_eq!(stage_status(&quick_json, "test"), "skipped");
}

#[test]
fn pipeline_fail_fast_and_feature_matrix_skip_tests_on_compile_failure() {
    let dir = TempDir::new().expect("tempdir");
    init_library_fixture(dir.path(), false);

    // Formatting failure runs remaining stages in default mode, and stops in --fail-fast.
    let orig_lib = fs::read_to_string(dir.path().join("src/lib.rs")).expect("read lib.rs");
    let unformatted = orig_lib.replace(
        "pub fn value() -> u32 {\n    7\n}",
        "pub fn value() -> u32 { 7 }",
    );
    write_file(dir.path(), "src/lib.rs", &unformatted);

    let full_fmt_fail = run_rsg(dir.path(), &["check", "--format", "json"]);
    assert!(!full_fmt_fail.status.success());
    let full_fmt_json: Value = serde_json::from_slice(&full_fmt_fail.stdout).expect("valid JSON");
    assert_eq!(stage_status(&full_fmt_json, "fmt"), "failed");
    assert_eq!(stage_status(&full_fmt_json, "clippy"), "passed");
    assert_eq!(stage_status(&full_fmt_json, "doc"), "passed");
    assert_eq!(stage_status(&full_fmt_json, "test"), "passed");

    let fast_fmt_fail = run_rsg(dir.path(), &["check", "--fail-fast", "--format", "json"]);
    assert!(!fast_fmt_fail.status.success());
    let fast_fmt_json: Value = serde_json::from_slice(&fast_fmt_fail.stdout).expect("valid JSON");
    assert_eq!(stage_status(&fast_fmt_json, "fmt"), "failed");
    assert_eq!(stage_status(&fast_fmt_json, "clippy"), "skipped");
    assert_eq!(stage_status(&fast_fmt_json, "doc"), "skipped");
    assert_eq!(stage_status(&fast_fmt_json, "test"), "skipped");

    // Broken --no-default-features compilation fails stage 3 and skips stage 5.
    let broken_feature = format!(
        "{orig_lib}\n#[cfg(not(feature = \"extra\"))]\ncompile_error!(\"extra feature required\");\n"
    );
    write_file(dir.path(), "src/lib.rs", &broken_feature);
    let matrix_fail = run_rsg(dir.path(), &["check", "--format", "json"]);
    assert!(!matrix_fail.status.success());
    let matrix_json: Value = serde_json::from_slice(&matrix_fail.stdout).expect("valid JSON");
    assert_eq!(stage_status(&matrix_json, "clippy"), "failed");
    assert_eq!(stage_status(&matrix_json, "test"), "skipped");
    let rules: Vec<&str> = matrix_json["diagnostics"]
        .as_array()
        .expect("diagnostics")
        .iter()
        .filter_map(|diag| diag["rule"].as_str())
        .collect();
    assert!(rules.contains(&"pipeline.feature-matrix"));
}

#[test]
fn ci_mode_locked_and_optional_tools_via_path_stubs() {
    let tmp = TempDir::new().expect("tempdir");
    init_library_fixture(tmp.path(), true);

    // Generate Cargo.lock so --locked succeeds offline.
    let lock_status = Command::new("cargo")
        .args(["generate-lockfile"])
        .current_dir(tmp.path())
        .status()
        .expect("generate Cargo.lock");
    assert!(lock_status.success());

    let stubs = TempDir::new().expect("stub bin dir");
    let log_file = tmp.path().join("stub-invocations.log");
    let log_path = log_file.display().to_string();

    write_stub(
        stubs.path(),
        "cargo-deny",
        &format!("#!/bin/sh\necho \"cargo-deny $*\" >> \"{log_path}\"\nexit 0\n"),
    );
    write_stub(
        stubs.path(),
        "cargo-semver-checks",
        &format!("#!/bin/sh\necho \"cargo-semver-checks $*\" >> \"{log_path}\"\nexit 0\n"),
    );
    write_stub(
        stubs.path(),
        "cargo-machete",
        &format!(
            "#!/bin/sh\necho \"cargo-machete $*\" >> \"{log_path}\"\necho \"unused dep\"\nexit 1\n"
        ),
    );

    // Advisory cargo-machete failure still allows --ci to pass.
    let pass_out = run_rsg_with_path(
        tmp.path(),
        &["check", "--ci", "--format", "json"],
        stubs.path(),
    );
    assert!(
        pass_out.status.success(),
        "expected --ci to pass with passing required stubs and advisory machete:\n{}",
        String::from_utf8_lossy(&pass_out.stdout)
    );
    let pass_json: Value = serde_json::from_slice(&pass_out.stdout).expect("valid JSON");
    assert_eq!(pass_json["ci"], true);
    assert_eq!(stage_status(&pass_json, "ci-tools"), "passed");
    assert!(
        pass_json["advisory_notes"]
            .as_array()
            .expect("advisory notes")
            .iter()
            .any(|note| note
                .as_str()
                .is_some_and(|text| text.contains("cargo-machete")))
    );

    let log_content = fs::read_to_string(&log_file).expect("read stub log");
    assert!(log_content.contains("cargo-deny check"));
    assert!(log_content.contains("cargo-semver-checks check-release --package demo-lib"));
    assert!(log_content.contains("cargo-machete"));

    // Failing cargo-deny causes --ci to fail with pipeline.cargo-deny.
    write_stub(
        stubs.path(),
        "cargo-deny",
        "#!/bin/sh\necho \"banned license\" >&2\nexit 1\n",
    );
    let deny_fail = run_rsg_with_path(
        tmp.path(),
        &["check", "--ci", "--format", "json"],
        stubs.path(),
    );
    assert!(!deny_fail.status.success());
    let deny_json: Value = serde_json::from_slice(&deny_fail.stdout).expect("valid JSON");
    assert_eq!(stage_status(&deny_json, "ci-tools"), "failed");
    let rules: Vec<&str> = deny_json["diagnostics"]
        .as_array()
        .expect("diagnostics")
        .iter()
        .filter_map(|diag| diag["rule"].as_str())
        .collect();
    assert!(rules.contains(&"pipeline.cargo-deny"));
}

fn test_stage_status(dir: &Path) -> String {
    let output = run_rsg(dir, &["check", "--format", "json"]);
    let json: Value = serde_json::from_slice(&output.stdout).expect("valid JSON");
    json["stages"]
        .as_array()
        .expect("stages")
        .iter()
        .find(|stage| stage["name"] == "test")
        .and_then(|stage| stage["status"].as_str())
        .expect("test stage status")
        .to_owned()
}

#[test]
fn binary_only_crate_passes_the_test_stage_and_still_runs_its_tests() {
    let tmp = TempDir::new().expect("tempdir");
    write_file(
        tmp.path(),
        "Cargo.toml",
        "[package]\nname = \"bin-only\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    write_file(tmp.path(), "src/main.rs", "//! Demo.\n\nfn main() {}\n");
    assert!(run_rsg(tmp.path(), &["init"]).status.success());
    assert!(run_rsg(tmp.path(), &["check"]).status.success());

    write_file(
        tmp.path(),
        "src/main.rs",
        "//! Demo.\n\nfn main() {}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn fails() {\n        assert_eq!(1, 2);\n    }\n}\n",
    );
    assert_eq!(test_stage_status(tmp.path()), "failed");
}

#[test]
fn doctests_of_members_beside_a_root_package_run_in_the_test_stage() {
    let tmp = TempDir::new().expect("tempdir");
    write_file(
        tmp.path(),
        "Cargo.toml",
        "[workspace]\nmembers = [\".\", \"crates/member\"]\nresolver = \"3\"\n\n[package]\nname = \"root-pkg\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    write_file(tmp.path(), "src/lib.rs", "//! Root package.\n");
    write_file(
        tmp.path(),
        "crates/member/Cargo.toml",
        "[package]\nname = \"member\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    let member_lib = |value: u32| {
        format!(
            "//! Member.\n\n/// Return one.\n///\n/// ```\n/// assert_eq!(member::one(), {value});\n/// ```\npub fn one() -> u32 {{\n    1\n}}\n"
        )
    };
    write_file(tmp.path(), "crates/member/src/lib.rs", &member_lib(1));
    assert!(run_rsg(tmp.path(), &["init"]).status.success());
    assert_eq!(test_stage_status(tmp.path()), "passed");

    write_file(tmp.path(), "crates/member/src/lib.rs", &member_lib(2));
    assert_eq!(test_stage_status(tmp.path()), "failed");
}

#[test]
fn semver_checks_follow_the_publish_setting_inherited_from_the_workspace() {
    for (publish, expected_run) in [("false", false), ("true", true)] {
        let tmp = TempDir::new().expect("tempdir");
        write_file(
            tmp.path(),
            "Cargo.toml",
            &format!(
                "[workspace]\nmembers = [\"crates/lib\"]\nresolver = \"3\"\n\n[workspace.package]\npublish = {publish}\n"
            ),
        );
        write_file(
            tmp.path(),
            "crates/lib/Cargo.toml",
            "[package]\nname = \"inherits\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish.workspace = true\n\n[package.metadata.rust-style-guide]\nprofiles = [\"library\"]\n",
        );
        write_file(tmp.path(), "crates/lib/src/lib.rs", "//! Library.\n");
        assert!(run_rsg(tmp.path(), &["init"]).status.success());
        let locked = Command::new("cargo")
            .args(["generate-lockfile"])
            .current_dir(tmp.path())
            .status()
            .expect("generate Cargo.lock");
        assert!(locked.success());

        let stubs = TempDir::new().expect("stub bin dir");
        let log_file = tmp.path().join("semver.log");
        write_stub(
            stubs.path(),
            "cargo-semver-checks",
            &format!("#!/bin/sh\necho run >> \"{}\"\n", log_file.display()),
        );
        let output = run_rsg_with_path(tmp.path(), &["check", "--ci"], stubs.path());
        assert!(
            output.status.success(),
            "publish = {publish}: {}",
            String::from_utf8_lossy(&output.stdout)
        );
        assert_eq!(log_file.exists(), expected_run, "publish = {publish}");
    }
}

#[test]
fn semver_checks_are_optional_but_their_failures_block() {
    let tmp = TempDir::new().expect("tempdir");
    init_library_fixture(tmp.path(), false);
    let locked = Command::new("cargo")
        .args(["generate-lockfile"])
        .current_dir(tmp.path())
        .status()
        .expect("generate Cargo.lock");
    assert!(locked.success());

    let args = ["check", "--ci", "--format", "json"];
    let missing = run_rsg_without_tool(tmp.path(), &args, "cargo-semver-checks");
    let report = String::from_utf8_lossy(&missing.stdout);
    assert!(missing.status.success(), "{report}");
    assert!(
        report.contains("cargo-semver-checks is not installed") && report.contains("demo-lib"),
        "the skipped check must be reported: {report}"
    );

    let stubs = TempDir::new().expect("stub bin dir");
    write_stub(
        stubs.path(),
        "cargo-semver-checks",
        "#!/bin/sh\necho 'major change' >&2\nexit 1\n",
    );
    let failing = run_rsg_with_path(tmp.path(), &args, stubs.path());
    assert!(!failing.status.success());
    assert!(String::from_utf8_lossy(&failing.stdout).contains("pipeline.cargo-semver-checks"));
}
