//! Positive CLI integration tests proving full `cargo rsg check` passes on `verify/` and repo root.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use crate::support::cargo_rsg_bin;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve repository root")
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
fn positive_showcase_workspace_passes_full_check() {
    let verify_dir = repo_root().join("verify");
    let output = Command::new(cargo_rsg_bin())
        .args(["rsg", "check", "--format", "json"])
        .current_dir(&verify_dir)
        .output()
        .expect("execute cargo-rsg check on verify/");

    assert!(
        output.status.success(),
        "expected verify/ check to pass:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let json: Value = serde_json::from_slice(&output.stdout).expect("valid JSON output");
    for stage in ["custom", "fmt", "clippy", "doc", "test", "audit"] {
        assert_eq!(stage_status(&json, stage), "passed");
    }
}

#[test]
fn repo_root_dogfood_passes_full_check() {
    if env::var_os("RSG_SKIP_ROOT_SELF_CHECK").is_some() {
        return;
    }

    let root = repo_root();
    let output = Command::new(cargo_rsg_bin())
        .args(["rsg", "check", "--format", "json"])
        .env("RSG_SKIP_ROOT_SELF_CHECK", "1")
        .current_dir(&root)
        .output()
        .expect("execute cargo-rsg check on repo root");

    assert!(
        output.status.success(),
        "expected repo root check to pass:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let json: Value = serde_json::from_slice(&output.stdout).expect("valid JSON output");
    for stage in ["custom", "fmt", "clippy", "doc", "test", "audit"] {
        assert_eq!(stage_status(&json, stage), "passed");
    }
}
