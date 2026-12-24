//! Shared helpers for offline `cargo-rsg` integration tests.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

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
