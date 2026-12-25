//! Shared helpers for offline `cargo-rsg` integration tests.

use std::env;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;
use tempfile::TempDir;

/// Path to the compiled `cargo-rsg` binary under test.
pub(crate) fn cargo_rsg_bin() -> &'static str {
    env!("CARGO_BIN_EXE_cargo-rsg")
}

/// Write a file relative to `root`, creating parent directories as needed.
pub(crate) fn write_file(root: &Path, rel: &str, content: &str) {
    let path = root.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, content).expect("write fixture file");
}

/// Read a file relative to `root` into a `String`.
pub(crate) fn read_file(root: &Path, rel: &str) -> String {
    fs::read_to_string(root.join(rel)).expect("read fixture file")
}

/// Run `cargo-rsg rsg <args...>` inside `dir`.
pub(crate) fn run_rsg(dir: &Path, args: &[&str]) -> Output {
    let mut cmd = Command::new(cargo_rsg_bin());
    cmd.arg("rsg").args(args).current_dir(dir);
    cmd.output().expect("execute cargo-rsg")
}

/// Run `cargo-rsg rsg <args...>` inside `dir` with `prepend_bin` prepended to `PATH`.
pub(crate) fn run_rsg_with_path(dir: &Path, args: &[&str], prepend_bin: &Path) -> Output {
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

/// Run `cargo-rsg rsg <args...>` with `hidden_tool` masked out of `PATH` without removing
/// sibling tools (such as `cargo` or `rustc`) that may share the same directory.
pub(crate) fn run_rsg_without_tool(dir: &Path, args: &[&str], hidden_tool: &str) -> Output {
    let existing = env::var_os("PATH").unwrap_or_default();
    let mut shadow_dirs: Vec<TempDir> = Vec::new();
    let mut filtered: Vec<PathBuf> = Vec::new();

    for entry in env::split_paths(&existing) {
        if !entry.join(hidden_tool).exists() {
            filtered.push(entry);
            continue;
        }
        let shadow = TempDir::new().expect("create shadow bin dir");
        if let Ok(read_dir) = fs::read_dir(&entry) {
            for item in read_dir.flatten() {
                if item.file_name() == hidden_tool {
                    continue;
                }
                let _ = symlink(item.path(), shadow.path().join(item.file_name()));
            }
        }
        filtered.push(shadow.path().to_path_buf());
        shadow_dirs.push(shadow);
    }

    let joined = env::join_paths(filtered).expect("join filtered PATH");
    Command::new(cargo_rsg_bin())
        .arg("rsg")
        .args(args)
        .env("PATH", joined)
        .current_dir(dir)
        .output()
        .expect("execute cargo-rsg without tool on PATH")
}

/// Write an executable shell stub script into `bin_dir`.
pub(crate) fn write_stub(bin_dir: &Path, name: &str, script: &str) {
    let path = bin_dir.join(name);
    fs::write(&path, script).expect("write stub script");
    let mut perms = fs::metadata(&path).expect("stub metadata").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&path, perms).expect("chmod stub");
}

/// Generate a `Cargo.lock` in `dir` so `--locked` checks run offline.
pub(crate) fn generate_lockfile(dir: &Path) {
    let status = Command::new("cargo")
        .args(["generate-lockfile"])
        .current_dir(dir)
        .status()
        .expect("generate Cargo.lock");
    assert!(status.success(), "cargo generate-lockfile failed");
}

/// Run `cargo-rsg rsg check --format json <extra_args...>` and parse the JSON report.
pub(crate) fn check_json(dir: &Path, extra_args: &[&str]) -> (bool, Value) {
    let mut args = vec!["check", "--format", "json"];
    args.extend_from_slice(extra_args);
    let output = run_rsg(dir, &args);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: Value = serde_json::from_str(&stdout).expect("valid JSON from cargo rsg check");
    (output.status.success(), parsed)
}

/// Look up a named stage's status in a JSON `cargo rsg check` report.
pub(crate) fn stage_status<'a>(json: &'a Value, name: &str) -> &'a str {
    json["stages"]
        .as_array()
        .expect("stages array")
        .iter()
        .find(|stage| stage["name"] == name)
        .and_then(|stage| stage["status"].as_str())
        .expect("stage present")
}

/// Extract diagnostic rule identifiers from a JSON `cargo rsg check` report.
pub(crate) fn diagnostic_rules(json: &Value) -> Vec<&str> {
    json["diagnostics"]
        .as_array()
        .expect("diagnostics array")
        .iter()
        .filter_map(|diag| diag["rule"].as_str())
        .collect()
}

/// Initialize a git repository in `dir` and commit all current files.
pub(crate) fn git_init_and_commit(dir: &Path, message: &str) {
    run_git(dir, &["init", "-q"]);
    run_git(dir, &["config", "user.email", "test@example.com"]);
    run_git(dir, &["config", "user.name", "Test User"]);
    git_commit_all(dir, message);
}

/// Stage all files in `dir` and create a commit.
pub(crate) fn git_commit_all(dir: &Path, message: &str) {
    run_git(dir, &["add", "-A"]);
    run_git(dir, &["commit", "-q", "-m", message]);
}

fn run_git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("execute git");
    assert!(
        output.status.success(),
        "git {args:?} failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A publish-disabled single crate whose `src/lib.rs` is `source`.
pub(crate) fn crate_with(source: &str) -> TempDir {
    let dir = TempDir::new().expect("create temp dir");
    write_file(
        dir.path(),
        "Cargo.toml",
        "[package]\nname = \"probe\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    write_file(dir.path(), "src/lib.rs", "");
    let init = run_rsg(dir.path(), &["init"]);
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );
    write_file(dir.path(), "src/lib.rs", source);
    dir
}

/// Stage 1 diagnostics only: `--fail-fast` stops before compiling a failing fixture.
pub(crate) fn check_stage_one(dir: &Path) -> Value {
    check_json(dir, &["--quick", "--fail-fast"]).1
}

/// Sorted lines in `src/lib.rs` reported for `rule`.
pub(crate) fn lines_for(report: &Value, rule: &str) -> Vec<u64> {
    let mut lines: Vec<u64> = report["diagnostics"]
        .as_array()
        .expect("diagnostics array")
        .iter()
        .filter(|diag| diag["rule"] == rule)
        .map(|diag| diag["line"].as_u64().expect("diagnostic line"))
        .collect();
    lines.sort_unstable();
    lines
}

/// Lines of `source` marked with a trailing `//~` expectation are the expected findings.
/// The marker is stripped before the fixture is written, so it never documents anything.
pub(crate) fn assert_marked_lines(marked: &str, rule: &str) {
    let expected: Vec<u64> = (1_u64..)
        .zip(marked.lines())
        .filter(|(_, line)| line.ends_with("//~"))
        .map(|(number, _)| number)
        .collect();
    let mut source = String::new();
    for line in marked.lines() {
        source.push_str(line.strip_suffix("//~").unwrap_or(line).trim_end());
        source.push('\n');
    }
    let dir = crate_with(&source);
    let report = check_stage_one(dir.path());
    assert_eq!(
        lines_for(&report, rule),
        expected,
        "{rule} in:\n{source}\n{report:#}"
    );
}

/// The new rules' findings in `report`, as `rule:line`.
pub(crate) fn new_rule_findings(report: &Value) -> Vec<String> {
    [
        "ast.undocumented-discard",
        "ast.no-ok-discard",
        "ast.no-test-branch",
    ]
    .into_iter()
    .flat_map(|rule| {
        lines_for(report, rule)
            .into_iter()
            .map(move |line| format!("{rule}:{line}"))
    })
    .collect()
}
