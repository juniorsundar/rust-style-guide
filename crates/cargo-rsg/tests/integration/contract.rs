//! Offline integration tests for `cargo rsg contract`.

use tempfile::TempDir;

use crate::support::{run_rsg, write_file};

fn create_multi_crate_workspace() -> TempDir {
    let dir = TempDir::new().expect("create dir dir");
    write_file(
        dir.path(),
        "Cargo.toml",
        r#"[workspace]
members = ["crates/*"]
resolver = "2"

[workspace.metadata.rust-style-guide]
version = "0.9.0"

[[workspace.metadata.rust-style-guide.exempt-crates]]
name = "legacy"
reason = "scheduled for migration"
"#,
    );

    write_file(
        dir.path(),
        "crates/api/Cargo.toml",
        r#"[package]
name = "api"
version = "0.1.0"
edition = "2024"

[package.metadata.rust-style-guide]
profiles = ["library"]
"#,
    );
    write_file(dir.path(), "crates/api/src/lib.rs", "pub fn ping() {}\n");

    write_file(
        dir.path(),
        "crates/worker/Cargo.toml",
        r#"[package]
name = "worker"
version = "0.1.0"
edition = "2024"

[package.metadata.rust-style-guide]
profiles = ["library", "async"]
"#,
    );
    write_file(dir.path(), "crates/worker/src/lib.rs", "pub fn work() {}\n");

    write_file(
        dir.path(),
        "crates/legacy/Cargo.toml",
        r#"[package]
name = "legacy"
version = "0.1.0"
edition = "2024"

[package.metadata.rust-style-guide]
profiles = ["async"]
"#,
    );
    write_file(dir.path(), "crates/legacy/src/lib.rs", "pub fn old() {}\n");

    write_file(
        dir.path(),
        "crates/cli/Cargo.toml",
        r#"[package]
name = "cli"
version = "0.1.0"
edition = "2024"
"#,
    );
    write_file(dir.path(), "crates/cli/src/main.rs", "fn main() {}\n");

    dir
}

#[test]
fn contract_outside_repo_falls_back_to_core_with_footer() {
    let dir = TempDir::new().expect("create dir dir");
    let output = run_rsg(dir.path(), &["contract"]);
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.starts_with("rust-style-guide v"));
    assert!(stdout.contains("| profiles: core-only\n"));
    assert!(stdout.contains("## The Four Cs"));
    assert!(stdout.contains("## Universal Core rules"));
    assert!(!stdout.contains("Back to "));
    assert!(!stdout.contains(".md)"));
    assert!(!stdout.contains("## Profile `library`"));
    assert!(!stdout.contains("## Profile `async`"));
    assert!(stdout.contains("outside an initialized repository"));
    assert!(stdout.contains("--profile"));
    assert!(stdout.contains("--all"));
}

#[test]
fn contract_explicit_profile_and_all_flags_work_outside_repo() {
    let dir = TempDir::new().expect("create dir dir");

    let lib_out = run_rsg(dir.path(), &["contract", "--profile", "library"]);
    assert!(lib_out.status.success());
    let lib_stdout = String::from_utf8_lossy(&lib_out.stdout);
    assert!(lib_stdout.contains("| profiles: library\n"));
    assert!(lib_stdout.contains("## Profile `library`"));
    assert!(!lib_stdout.contains("## Profile `async`"));
    assert!(!lib_stdout.contains("outside an initialized repository"));

    let both_out = run_rsg(
        dir.path(),
        &["contract", "--profile", "async", "--profile", "library"],
    );
    assert!(both_out.status.success());
    let both_stdout = String::from_utf8_lossy(&both_out.stdout);
    assert!(both_stdout.contains("| profiles: library, async\n"));
    assert!(both_stdout.contains("## Profile `library`"));
    assert!(both_stdout.contains("## Profile `async`"));

    let all_out = run_rsg(dir.path(), &["contract", "--all"]);
    assert!(all_out.status.success());
    let all_stdout = String::from_utf8_lossy(&all_out.stdout);
    assert!(all_stdout.contains("| profiles: library, async\n"));
    assert!(all_stdout.contains("## Profile `library`"));
    assert!(all_stdout.contains("## Profile `async`"));

    let reserved_out = run_rsg(dir.path(), &["contract", "--profile", "no-std"]);
    assert!(!reserved_out.status.success());
    assert!(String::from_utf8_lossy(&reserved_out.stderr).contains("reserved"));
}

#[test]
fn contract_workspace_union_annotations_exemptions_and_package_filter() {
    let dir = create_multi_crate_workspace();

    // Default workspace invocation: union of non-exempt profiles with crate annotations.
    let default_out = run_rsg(dir.path(), &["contract"]);
    assert!(
        default_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&default_out.stderr)
    );
    let stdout = String::from_utf8_lossy(&default_out.stdout);
    assert!(
        stdout.starts_with(
            "rust-style-guide v0.9.0 | profiles: library, async | exempt-crates: legacy\n"
        ),
        "unexpected header:\n{stdout}"
    );
    assert!(stdout.contains("## Profile `library` (crates: api, worker)"));
    assert!(stdout.contains("## Profile `async` (crates: worker)"));
    assert!(!stdout.contains("(crates: legacy"));
    assert!(!stdout.contains("worker, legacy"));
    assert!(!stdout.contains(".md)"));
    assert!(!stdout.contains("Back to "));

    // Filter to a single crate with `-p api`.
    let api_out = run_rsg(dir.path(), &["contract", "-p", "api"]);
    assert!(api_out.status.success());
    let api_stdout = String::from_utf8_lossy(&api_out.stdout);
    assert!(api_stdout.contains("| profiles: library | exempt-crates: legacy\n"));
    assert!(api_stdout.contains("## Profile `library` (crates: api)"));
    assert!(!api_stdout.contains("## Profile `async`"));

    // Filter to a Core-only crate with `-p cli`.
    let cli_out = run_rsg(dir.path(), &["contract", "-p", "cli"]);
    assert!(cli_out.status.success());
    let cli_stdout = String::from_utf8_lossy(&cli_out.stdout);
    assert!(cli_stdout.contains("| profiles: core-only | exempt-crates: legacy\n"));
    assert!(!cli_stdout.contains("## Profile `library`"));
    assert!(!cli_stdout.contains("## Profile `async`"));

    // Unknown package fails cleanly.
    let unknown_out = run_rsg(dir.path(), &["contract", "-p", "missing"]);
    assert!(!unknown_out.status.success());
    assert!(String::from_utf8_lossy(&unknown_out.stderr).contains("not found in workspace"));
}
