//! Offline CLI integration tests for crate-scoped `deny.toml` discovery,
//! declarative `clippy-checks`, and profile feature-matrix Clippy checks.

use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;
use tempfile::TempDir;

use crate::support::{cargo_rsg_bin, run_rsg, write_file};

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

fn run_rsg_without_tool(dir: &Path, args: &[&str], hidden_tool: &str) -> Output {
    let existing = env::var_os("PATH").unwrap_or_default();
    let filtered: Vec<PathBuf> = env::split_paths(&existing)
        .filter(|entry| !entry.join(hidden_tool).is_file())
        .collect();
    let joined = env::join_paths(filtered).expect("join filtered PATH");

    Command::new(cargo_rsg_bin())
        .arg("rsg")
        .args(args)
        .env("PATH", joined)
        .current_dir(dir)
        .output()
        .expect("execute cargo-rsg without tool on PATH")
}

fn write_stub(bin_dir: &Path, name: &str, script: &str) {
    let path = bin_dir.join(name);
    fs::write(&path, script).expect("write stub script");
    let mut perms = fs::metadata(&path).expect("stub metadata").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&path, perms).expect("chmod stub");
}

fn write_logging_deny_stub(bin_dir: &Path, log_file: &Path) {
    let log_path = log_file.display().to_string();
    write_stub(
        bin_dir,
        "cargo-deny",
        &format!("#!/bin/sh\necho \"cargo-deny $*\" >> \"{log_path}\"\nexit 0\n"),
    );
}

fn generate_lockfile(dir: &Path) {
    let status = Command::new("cargo")
        .args(["generate-lockfile"])
        .current_dir(dir)
        .status()
        .expect("generate Cargo.lock");
    assert!(status.success(), "cargo generate-lockfile failed");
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

fn diagnostic_rules(json: &Value) -> Vec<&str> {
    json["diagnostics"]
        .as_array()
        .expect("diagnostics array")
        .iter()
        .filter_map(|diag| diag["rule"].as_str())
        .collect()
}

fn assert_member_deny_failure(output: &Output, expected_path: &str, expected_crate: &str) {
    assert!(!output.status.success());
    let json: Value = serde_json::from_slice(&output.stdout).expect("valid JSON");
    assert_eq!(stage_status(&json, "ci-tools"), "failed");
    let diag = json["diagnostics"]
        .as_array()
        .expect("diagnostics")
        .iter()
        .find(|d| d["rule"] == "pipeline.cargo-deny")
        .expect("pipeline.cargo-deny diagnostic");
    assert_eq!(diag["path"], expected_path);
    assert_eq!(diag["crate_name"], expected_crate);
}

fn init_multi_crate_deny_workspace(root: &Path) {
    write_file(
        root,
        "Cargo.toml",
        r#"[workspace]
members = ["crates/member-a", "crates/member-b", "crates/member-c"]
resolver = "2"

[workspace.metadata.rust-style-guide]
exempt-crates = [
    { name = "member-b", reason = "legacy crate under migration" },
]
"#,
    );

    for name in ["member-a", "member-b", "member-c"] {
        write_file(
            root,
            &format!("crates/{name}/Cargo.toml"),
            &format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"),
        );
        write_file(
            root,
            &format!("crates/{name}/src/lib.rs"),
            "//! Demo crate.\n\n/// Return a constant value.\npub fn value() -> u32 {\n    1\n}\n",
        );
    }

    let init = run_rsg(root, &["init"]);
    assert!(
        init.status.success(),
        "init failed:\n{}",
        String::from_utf8_lossy(&init.stderr)
    );
    generate_lockfile(root);
}

fn init_clippy_checks_ratchet_workspace(root: &Path) {
    write_file(
        root,
        "Cargo.toml",
        r#"[workspace]
members = ["crates/exempt-dep", "crates/active-app"]
resolver = "2"

[workspace.metadata.rust-style-guide]
exempt-crates = [
    { name = "exempt-dep", reason = "legacy crate with existing clippy warnings" },
]
clippy-checks = [
    { package = "exempt-dep", all-features = true },
    { package = "active-app", features = ["opt-mode"] },
    { no-default-features = true, all-targets = false },
]
"#,
    );

    write_file(
        root,
        "crates/exempt-dep/Cargo.toml",
        "[package]\nname = \"exempt-dep\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    write_file(
        root,
        "crates/exempt-dep/src/lib.rs",
        "//! Exempt dependency.\n\n/// Noisy function.\npub fn noisy() -> bool {\n    let flag = true;\n    if flag == true { true } else { false }\n}\n",
    );

    write_file(
        root,
        "crates/active-app/Cargo.toml",
        r#"[package]
name = "active-app"
version = "0.1.0"
edition = "2024"

[features]
default = ["std-mode"]
std-mode = []
opt-mode = []

[dependencies]
exempt-dep = { path = "../exempt-dep" }
"#,
    );
    write_file(
        root,
        "crates/active-app/src/lib.rs",
        r#"//! Active app crate.

/// Call exempt dependency.
pub fn call_dep() -> bool {
    exempt_dep::noisy()
}

#[cfg(feature = "opt-mode")]
/// Clean opt-mode function.
pub fn opt_only() -> bool {
    true
}

#[cfg(all(test, feature = "opt-mode"))]
mod opt_tests {
    #[test]
    fn opt_test_warning() {
        let flag = true;
        assert!(if flag == true { true } else { false });
    }
}
"#,
    );

    let init = run_rsg(root, &["init"]);
    assert!(
        init.status.success(),
        "init failed:\n{}",
        String::from_utf8_lossy(&init.stderr)
    );
    generate_lockfile(root);
}

#[test]
fn stage_6_discovers_crate_local_deny_toml_for_non_exempt_members_only() {
    let tmp = TempDir::new().expect("tempdir");
    init_multi_crate_deny_workspace(tmp.path());

    // Non-exempt member-a declares sources before bans to verify deterministic ordering.
    write_file(
        tmp.path(),
        "crates/member-a/deny.toml",
        "[sources]\nunknown-registry = \"deny\"\n\n[bans]\nmultiple-versions = \"allow\"\n",
    );
    // Exempt member-b also has a deny.toml; it must be ignored in Stage 6.
    write_file(
        tmp.path(),
        "crates/member-b/deny.toml",
        "[bans]\nmultiple-versions = \"deny\"\n",
    );

    let stubs = TempDir::new().expect("stub bin dir");
    let log_file = tmp.path().join("deny-invocations.log");
    write_logging_deny_stub(stubs.path(), &log_file);

    // 1. Without --ci, cargo-deny is not invoked.
    let local = run_rsg_with_path(tmp.path(), &["check", "--format", "json"], stubs.path());
    assert!(local.status.success());
    assert!(!log_file.exists());

    // 2. With --ci and only crate-local deny.toml, Stage 6 runs scoped cargo-deny for member-a only.
    let ci_local = run_rsg_with_path(
        tmp.path(),
        &["check", "--ci", "--format", "json"],
        stubs.path(),
    );
    assert!(
        ci_local.status.success(),
        "ci check failed:\n{}",
        String::from_utf8_lossy(&ci_local.stdout)
    );
    let expected_member_cmd = "cargo-deny --manifest-path crates/member-a/Cargo.toml --config crates/member-a/deny.toml check bans sources";
    assert_eq!(
        fs::read_to_string(&log_file)
            .expect("read log")
            .lines()
            .collect::<Vec<_>>(),
        vec![expected_member_cmd]
    );

    // 3. When cargo-deny is missing on PATH and only a crate-local deny.toml exists, Stage 6 fails.
    let missing = run_rsg_without_tool(
        tmp.path(),
        &["check", "--ci", "--format", "json"],
        "cargo-deny",
    );
    assert_member_deny_failure(&missing, "crates/member-a/deny.toml", "member-a");

    // 4. Adding a workspace-root deny.toml runs BOTH root check and crate-local member-a check.
    fs::remove_file(&log_file).expect("clear log");
    write_file(
        tmp.path(),
        "deny.toml",
        "[bans]\nmultiple-versions = \"allow\"\n",
    );
    let ci_both = run_rsg_with_path(
        tmp.path(),
        &["check", "--ci", "--format", "json"],
        stubs.path(),
    );
    assert!(ci_both.status.success());
    assert_eq!(
        fs::read_to_string(&log_file)
            .expect("read log")
            .lines()
            .collect::<Vec<_>>(),
        vec!["cargo-deny check", expected_member_cmd]
    );
}

#[test]
fn stage_6_skips_single_crate_root_duplication_and_rejects_invalid_or_empty_crate_deny() {
    // 1. Single-crate repo with root deny.toml invokes cargo-deny exactly once.
    let single = TempDir::new().expect("single tempdir");
    write_file(
        single.path(),
        "Cargo.toml",
        "[package]\nname = \"solo-crate\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    write_file(
        single.path(),
        "src/lib.rs",
        "//! Solo crate.\n\n/// Return a fixed number.\npub fn num() -> u32 {\n    42\n}\n",
    );
    assert!(
        run_rsg(single.path(), &["init", "--with-deny"])
            .status
            .success()
    );
    generate_lockfile(single.path());

    let stubs = TempDir::new().expect("stubs");
    let log_file = single.path().join("single-deny.log");
    write_logging_deny_stub(stubs.path(), &log_file);

    let single_ci = run_rsg_with_path(
        single.path(),
        &["check", "--ci", "--format", "json"],
        stubs.path(),
    );
    assert!(single_ci.status.success());
    assert_eq!(
        fs::read_to_string(&log_file)
            .expect("read single log")
            .lines()
            .collect::<Vec<_>>(),
        vec!["cargo-deny check"]
    );

    // 2. Invalid TOML in crate-local deny.toml fails Stage 6 cleanly.
    let ws = TempDir::new().expect("ws tempdir");
    init_multi_crate_deny_workspace(ws.path());
    write_file(ws.path(), "crates/member-a/deny.toml", "[bans\ninvalid = ");
    let invalid_out = run_rsg_with_path(
        ws.path(),
        &["check", "--ci", "--format", "json"],
        stubs.path(),
    );
    assert_member_deny_failure(&invalid_out, "crates/member-a/deny.toml", "member-a");

    // 3. Valid TOML declaring none of the four check tables fails Stage 6 cleanly.
    write_file(
        ws.path(),
        "crates/member-a/deny.toml",
        "bans = \"not-a-table\"\n[other]\nflag = true\n",
    );
    let empty_out = run_rsg_with_path(
        ws.path(),
        &["check", "--ci", "--format", "json"],
        stubs.path(),
    );
    assert_member_deny_failure(&empty_out, "crates/member-a/deny.toml", "member-a");

    // 4. Failing crate-local cargo-deny execution fails Stage 6 with path and crate_name.
    write_file(
        ws.path(),
        "crates/member-a/deny.toml",
        "[bans]\nmultiple-versions = \"deny\"\n",
    );
    write_stub(
        stubs.path(),
        "cargo-deny",
        "#!/bin/sh\necho \"banned crate detected\" >&2\nexit 2\n",
    );
    let deny_fail = run_rsg_with_path(
        ws.path(),
        &["check", "--ci", "--format", "json"],
        stubs.path(),
    );
    assert_member_deny_failure(&deny_fail, "crates/member-a/deny.toml", "member-a");
}

#[test]
fn reusable_check_workflow_auto_detects_crate_local_deny_toml() {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .parent()
        .expect("repo root")
        .to_path_buf();
    let workflow =
        fs::read_to_string(repo_root.join(".github/workflows/check.yml")).expect("read check.yml");

    let (_, after_step) = workflow
        .split_once("- name: Determine optional tools")
        .expect("Determine optional tools step");
    let (_, after_run) = after_step.split_once("run: |\n").expect("run block");
    let script: String = after_run
        .lines()
        .take_while(|line| line.is_empty() || line.starts_with("          "))
        .map(|line| line.strip_prefix("          ").unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n");

    let run_step = |work_dir: &Path, input_deny: &str| -> String {
        let out_file = work_dir.join(".github_output");
        fs::write(&out_file, "").expect("init GITHUB_OUTPUT");
        let output = Command::new("bash")
            .args(["-c", &script])
            .env("WORK_DIR", work_dir)
            .env("INPUT_DENY", input_deny)
            .env("INPUT_SEMVER", "false")
            .env("INPUT_MACHETE", "false")
            .env("GITHUB_OUTPUT", &out_file)
            .output()
            .expect("run workflow bash snippet");
        assert!(
            output.status.success(),
            "workflow step failed:\nstderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        fs::read_to_string(&out_file).expect("read GITHUB_OUTPUT")
    };

    let empty_dir = TempDir::new().expect("empty dir");
    assert_eq!(run_step(empty_dir.path(), "auto").trim(), "tools=");

    write_file(empty_dir.path(), "target/deny.toml", "[bans]\n");
    assert_eq!(run_step(empty_dir.path(), "auto").trim(), "tools=");

    write_file(empty_dir.path(), "crates/sub/deny.toml", "[bans]\n");
    assert_eq!(
        run_step(empty_dir.path(), "auto").trim(),
        "tools=cargo-deny"
    );
    assert_eq!(run_step(empty_dir.path(), "false").trim(), "tools=");
}

#[test]
fn stage_1_validates_clippy_checks_package_names_and_contradictory_feature_flags() {
    let ws = TempDir::new().expect("ws tempdir");
    write_file(
        ws.path(),
        "Cargo.toml",
        r#"[workspace]
members = ["crates/app"]
resolver = "2"

[workspace.metadata.rust-style-guide]
clippy-checks = [
    { package = "nonexistent-crate" },
    { no-default-features = true, all-features = true },
    { package = "app", all-features = true, features = ["extra"] },
    { package = "app", no-default-features = true, features = ["extra"] },
]
"#,
    );
    write_file(
        ws.path(),
        "crates/app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[features]\ndefault = []\nextra = []\n",
    );
    write_file(
        ws.path(),
        "crates/app/src/lib.rs",
        "//! App crate.\n\n/// Return one.\npub fn one() -> u32 {\n    1\n}\n",
    );
    assert!(run_rsg(ws.path(), &["init"]).status.success());

    let out = run_rsg(ws.path(), &["check", "--quick", "--format", "json"]);
    assert!(!out.status.success());
    let json: Value = serde_json::from_slice(&out.stdout).expect("valid JSON");
    assert_eq!(stage_status(&json, "custom"), "failed");
    let rules = diagnostic_rules(&json);
    assert_eq!(
        rules
            .iter()
            .filter(|&&r| r == "config.clippy-check-unknown-package")
            .count(),
        1
    );
    assert_eq!(
        rules
            .iter()
            .filter(|&&r| r == "config.clippy-check-contradictory-features")
            .count(),
        2
    );

    // Single-crate repo reading clippy-checks from [package.metadata.rust-style-guide].
    let single = TempDir::new().expect("single tempdir");
    write_file(
        single.path(),
        "Cargo.toml",
        r#"[package]
name = "solo-checks"
version = "0.1.0"
edition = "2024"

[package.metadata.rust-style-guide]
clippy-checks = [
    { package = "wrong-name" },
]
"#,
    );
    write_file(
        single.path(),
        "src/lib.rs",
        "//! Solo crate.\n\n/// Return one.\npub fn one() -> u32 {\n    1\n}\n",
    );
    assert!(run_rsg(single.path(), &["init"]).status.success());

    let single_out = run_rsg(single.path(), &["check", "--quick", "--format", "json"]);
    assert!(!single_out.status.success());
    let single_json: Value = serde_json::from_slice(&single_out.stdout).expect("valid JSON");
    assert_eq!(stage_status(&single_json, "custom"), "failed");
    assert!(diagnostic_rules(&single_json).contains(&"config.clippy-check-unknown-package"));
}

#[test]
fn stage_3_executes_declarative_clippy_checks_with_ratcheting_isolation_and_skips_in_quick() {
    let tmp = TempDir::new().expect("tempdir");
    init_clippy_checks_ratchet_workspace(tmp.path());

    // 1. --quick skips declarative clippy-checks, so the opt-mode test warning does not fail.
    let quick = run_rsg(tmp.path(), &["check", "--quick", "--format", "json"]);
    assert!(
        quick.status.success(),
        "expected --quick to skip clippy-checks:\n{}",
        String::from_utf8_lossy(&quick.stdout)
    );

    // 2. Full check runs declarative clippy-checks (with default all-targets = true) and fails.
    let full_fail = run_rsg(tmp.path(), &["check", "--format", "json"]);
    assert!(!full_fail.status.success());
    let full_fail_json: Value = serde_json::from_slice(&full_fail.stdout).expect("valid JSON");
    assert_eq!(stage_status(&full_fail_json, "clippy"), "failed");
    assert!(diagnostic_rules(&full_fail_json).contains(&"pipeline.clippy-checks"));

    // 3. Fix opt-mode warning, introduce warning under --no-default-features for workspace entry.
    write_file(
        tmp.path(),
        "crates/active-app/src/lib.rs",
        "//! Active app crate.\n\n/// Call exempt dependency.\npub fn call_dep() -> bool {\n    exempt_dep::noisy()\n}\n\n#[cfg(not(feature = \"std-mode\"))]\n/// Warning only when default features are disabled.\npub fn no_default_only() -> bool {\n    let flag = true;\n    if flag == true { true } else { false }\n}\n",
    );
    let ws_entry_fail = run_rsg(tmp.path(), &["check", "--format", "json"]);
    assert!(!ws_entry_fail.status.success());
    let ws_entry_json: Value = serde_json::from_slice(&ws_entry_fail.stdout).expect("valid JSON");
    assert_eq!(stage_status(&ws_entry_json, "clippy"), "failed");
    assert!(diagnostic_rules(&ws_entry_json).contains(&"pipeline.clippy-checks"));

    // 4. Fix no-default-features warning -> both full check and --ci pass with exempt-dep isolated.
    write_file(
        tmp.path(),
        "crates/active-app/src/lib.rs",
        "//! Active app crate.\n\n/// Call exempt dependency.\npub fn call_dep() -> bool {\n    exempt_dep::noisy()\n}\n\n#[cfg(not(feature = \"std-mode\"))]\n/// Clean no-default-features function.\npub fn no_default_only() -> bool {\n    true\n}\n",
    );
    let full_pass = run_rsg(tmp.path(), &["check", "--format", "json"]);
    assert!(
        full_pass.status.success(),
        "expected full check to pass:\n{}",
        String::from_utf8_lossy(&full_pass.stdout)
    );
    let ci_pass = run_rsg(tmp.path(), &["check", "--ci", "--format", "json"]);
    assert!(
        ci_pass.status.success(),
        "expected --ci check to pass:\n{}",
        String::from_utf8_lossy(&ci_pass.stdout)
    );
}

#[test]
fn stage_3_library_feature_matrix_runs_clippy_with_deny_warnings_and_skips_in_quick() {
    let tmp = TempDir::new().expect("tempdir");
    write_file(
        tmp.path(),
        "Cargo.toml",
        r#"[package]
name = "matrix-lib"
version = "0.1.0"
edition = "2024"

[features]
default = ["extra"]
extra = []
opt = []
"#,
    );
    write_file(
        tmp.path(),
        "src/lib.rs",
        "//! Matrix library.\n\n/// Return a constant.\npub fn value() -> u32 {\n    7\n}\n",
    );
    assert!(
        run_rsg(tmp.path(), &["init", "--profile", "library"])
            .status
            .success()
    );
    let base_lib = fs::read_to_string(tmp.path().join("src/lib.rs")).expect("read lib.rs");

    // 1. Clippy warning (valid Rust that `cargo check` accepts) under --no-default-features.
    let no_default_warn = format!(
        "{base_lib}\n#[cfg(not(feature = \"extra\"))]\n/// Warning under --no-default-features.\npub fn no_default_warn() -> bool {{\n    let flag = true;\n    if flag == true {{ true }} else {{ false }}\n}}\n"
    );
    write_file(tmp.path(), "src/lib.rs", &no_default_warn);

    assert!(
        run_rsg(tmp.path(), &["check", "--quick", "--format", "json"])
            .status
            .success()
    );

    let full_no_default = run_rsg(tmp.path(), &["check", "--format", "json"]);
    assert!(!full_no_default.status.success());
    let full_no_default_json: Value =
        serde_json::from_slice(&full_no_default.stdout).expect("valid JSON");
    assert_eq!(stage_status(&full_no_default_json, "clippy"), "failed");
    assert!(diagnostic_rules(&full_no_default_json).contains(&"pipeline.feature-matrix"));

    // 2. Clippy warning under --all-features (opt feature).
    let opt_warn = format!(
        "{base_lib}\n#[cfg(feature = \"opt\")]\n/// Warning under --all-features.\npub fn opt_warn() -> bool {{\n    let flag = true;\n    if flag == true {{ true }} else {{ false }}\n}}\n"
    );
    write_file(tmp.path(), "src/lib.rs", &opt_warn);

    assert!(
        run_rsg(tmp.path(), &["check", "--quick", "--format", "json"])
            .status
            .success()
    );

    let full_all_features = run_rsg(tmp.path(), &["check", "--format", "json"]);
    assert!(!full_all_features.status.success());
    let full_all_json: Value =
        serde_json::from_slice(&full_all_features.stdout).expect("valid JSON");
    assert_eq!(stage_status(&full_all_json, "clippy"), "failed");
    assert!(diagnostic_rules(&full_all_json).contains(&"pipeline.feature-matrix"));

    // 3. Clean library passes full check.
    write_file(tmp.path(), "src/lib.rs", &base_lib);
    assert!(
        run_rsg(tmp.path(), &["check", "--format", "json"])
            .status
            .success()
    );
}
