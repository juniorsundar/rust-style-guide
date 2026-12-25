//! Integration tests for `cargo rsg init` and `cargo rsg sync` reconciliation.

use tempfile::TempDir;

use crate::support::{git_commit_all, git_init_and_commit, read_file, run_rsg, write_file};

#[test]
fn init_single_crate_with_profiles_and_deny_preserves_consumer_files() {
    let dir = TempDir::new().expect("create tempdir");
    write_file(
        dir.path(),
        "Cargo.toml",
        r#"# Consumer top comment
[package]
name = "solo-app"
version = "0.1.0"
edition = "2024"
"#,
    );
    write_file(
        dir.path(),
        "src/lib.rs",
        "//! Library crate.\n\npub fn answer() -> u32 { 42 }\n",
    );
    write_file(dir.path(), "src/main.rs", "fn main() {}\n");

    let out = run_rsg(
        dir.path(),
        &[
            "init",
            "--profile",
            "library",
            "--profile",
            "async",
            "--with-deny",
        ],
    );
    assert!(
        out.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("cargo rsg contract") && stdout.contains("cargo rsg check"),
        "expected agent pointer snippet in stdout:\n{stdout}"
    );
    assert!(
        !dir.path().join("AGENTS.md").exists(),
        "init must never create AGENTS.md"
    );

    let manifest = read_file(dir.path(), "Cargo.toml");
    assert!(manifest.contains("# Consumer top comment"));
    assert!(
        !manifest.contains("[workspace]"),
        "single-crate init must not synthesize [workspace]:\n{manifest}"
    );
    assert!(manifest.contains("[package.metadata.rust-style-guide]"));
    assert!(manifest.contains(concat!("version = \"", env!("CARGO_PKG_VERSION"), "\"")));
    assert!(manifest.contains("unwrap_used = \"deny\""));

    let clippy = read_file(dir.path(), "clippy.toml");
    assert!(clippy.starts_with("# Managed by cargo-rsg"));
    assert!(clippy.contains("std::thread::sleep"));

    let rustfmt = read_file(dir.path(), "rustfmt.toml");
    assert!(rustfmt.starts_with("# Managed by cargo-rsg"));
    assert!(rustfmt.contains("style_edition = \"2024\""));

    assert!(dir.path().join("rust-toolchain.toml").is_file());
    assert!(dir.path().join("deny.toml").is_file());

    // Library root receives both library and async lints; binary root receives async only.
    let lib_rs = read_file(dir.path(), "src/lib.rs");
    assert!(lib_rs.contains("// rsg:profile-begin"));
    assert!(lib_rs.contains("missing_docs,"));
    assert!(lib_rs.contains("clippy::large_futures"));

    let main_rs = read_file(dir.path(), "src/main.rs");
    assert!(main_rs.contains("// rsg:profile-begin"));
    assert!(main_rs.contains("clippy::large_futures"));
    assert!(
        !main_rs.contains("missing_docs"),
        "library lints must not leak into bin root:\n{main_rs}"
    );

    // Consumer-owned deny.toml is never overwritten on subsequent init --with-deny.
    write_file(dir.path(), "deny.toml", "# custom consumer deny\n");
    let rerun = run_rsg(dir.path(), &["init", "--with-deny"]);
    assert!(rerun.status.success());
    assert_eq!(
        read_file(dir.path(), "deny.toml"),
        "# custom consumer deny\n"
    );
}

#[test]
fn init_ratchet_seeds_exempt_crates_without_forcing_workspace_lints() {
    let dir = TempDir::new().expect("create tempdir");
    write_file(
        dir.path(),
        "Cargo.toml",
        r#"[workspace]
resolver = "3"
members = ["crates/legacy"]
"#,
    );
    write_file(
        dir.path(),
        "crates/legacy/Cargo.toml",
        r#"[package]
name = "legacy"
version = "0.1.0"
edition = "2021"
"#,
    );
    write_file(dir.path(), "crates/legacy/src/lib.rs", "");

    let out = run_rsg(dir.path(), &["init", "--ratchet"]);
    assert!(
        out.status.success(),
        "init --ratchet failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let root = read_file(dir.path(), "Cargo.toml");
    assert!(root.contains("exempt-crates"));
    assert!(root.contains("name = \"legacy\""));
    assert!(root.contains("reason = "));

    let legacy_manifest = read_file(dir.path(), "crates/legacy/Cargo.toml");
    assert!(
        !legacy_manifest.contains("[lints]"),
        "exempt crate should not have [lints] workspace = true forced:\n{legacy_manifest}"
    );

    let rustfmt = read_file(dir.path(), "rustfmt.toml");
    assert!(
        rustfmt.contains("style_edition = \"2021\""),
        "edition 2021 workspace should generate style_edition = \"2021\":\n{rustfmt}"
    );
}

#[test]
fn sync_idempotency_dry_run_dirty_guard_and_workflow_bump() {
    let dir = TempDir::new().expect("create tempdir");
    write_file(
        dir.path(),
        "Cargo.toml",
        r#"[package]
name = "demo"
version = "0.1.0"
edition = "2024"
"#,
    );
    write_file(dir.path(), "src/lib.rs", "pub fn ok() {}\n");
    write_file(
        dir.path(),
        ".github/workflows/ci.yml",
        "jobs:\n  style:\n    uses: juniorsundar/rust-style-guide/.github/workflows/check.yml@v0.0.1\n",
    );

    let init = run_rsg(dir.path(), &["init"]);
    assert!(init.status.success());
    git_init_and_commit(dir.path(), "initial");

    // Sync immediately after init is a no-op (idempotent).
    let idempotent = run_rsg(dir.path(), &["sync"]);
    assert!(idempotent.status.success());
    assert!(
        String::from_utf8_lossy(&idempotent.stdout).contains("up to date"),
        "expected idempotent sync output"
    );

    // Simulate an older pinned version and older workflow ref, then commit.
    let downgraded = read_file(dir.path(), "Cargo.toml").replace(
        concat!("version = \"", env!("CARGO_PKG_VERSION"), "\""),
        "version = \"0.0.1\"",
    );
    write_file(dir.path(), "Cargo.toml", &downgraded);
    write_file(
        dir.path(),
        ".github/workflows/ci.yml",
        "jobs:\n  style:\n    uses: juniorsundar/rust-style-guide/.github/workflows/check.yml@v0.0.1\n",
    );
    git_commit_all(dir.path(), "downgrade version and workflow");

    // --dry-run reports changes without mutating files.
    let dry = run_rsg(dir.path(), &["sync", "--dry-run"]);
    assert!(dry.status.success());
    let dry_stdout = String::from_utf8_lossy(&dry.stdout);
    assert!(dry_stdout.contains("[dry-run]"));
    assert!(read_file(dir.path(), ".github/workflows/ci.yml").contains("@v0.0.1"));

    // Dirty a managed file -> sync refuses without --allow-dirty.
    write_file(dir.path(), "clippy.toml", "# dirty local edit\n");
    let refused = run_rsg(dir.path(), &["sync"]);
    assert!(!refused.status.success());
    let refused_stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(
        refused_stderr.contains("uncommitted git changes"),
        "expected dirty-tree error, got:\n{refused_stderr}"
    );
    assert_eq!(read_file(dir.path(), "clippy.toml"), "# dirty local edit\n");

    // --allow-dirty overrides and reconciles everything.
    let forced = run_rsg(dir.path(), &["sync", "--allow-dirty"]);
    assert!(
        forced.status.success(),
        "sync --allow-dirty failed: {}",
        String::from_utf8_lossy(&forced.stderr)
    );
    assert!(read_file(dir.path(), "clippy.toml").starts_with("# Managed by cargo-rsg"));
    assert!(
        read_file(dir.path(), ".github/workflows/ci.yml")
            .contains(concat!("@v", env!("CARGO_PKG_VERSION")))
    );
}

#[test]
fn sync_preserves_comments_additive_lints_and_newer_toolchain() {
    let dir = TempDir::new().expect("create tempdir");
    write_file(
        dir.path(),
        "Cargo.toml",
        r#"[workspace]
resolver = "3"
members = ["crates/app"]

[workspace.metadata.rust-style-guide]
version = "0.0.1"

[workspace.lints.clippy]
# Consumer comment on custom lint
arithmetic_side_effects = "warn"
"#,
    );
    write_file(
        dir.path(),
        "crates/app/Cargo.toml",
        r#"[package]
name = "app"
version = "0.1.0"
edition = "2024"
"#,
    );
    write_file(dir.path(), "crates/app/src/main.rs", "fn main() {}\n");
    write_file(
        dir.path(),
        "rust-toolchain.toml",
        r#"# Consumer toolchain comment
[toolchain]
channel = "1.102.0"
components = ["rust-src"]
targets = ["wasm32-unknown-unknown"]
profile = "minimal"
"#,
    );

    let out = run_rsg(dir.path(), &["sync"]);
    assert!(
        out.status.success(),
        "sync failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let root = read_file(dir.path(), "Cargo.toml");
    assert!(root.contains("# Consumer comment on custom lint"));
    assert!(root.contains("arithmetic_side_effects = \"warn\""));
    assert!(root.contains("unwrap_used = \"deny\""));

    let toolchain = read_file(dir.path(), "rust-toolchain.toml");
    assert!(toolchain.contains("# Consumer toolchain comment"));
    assert!(toolchain.contains("channel = \"1.102.0\""));
    assert!(toolchain.contains("rust-src"));
    assert!(toolchain.contains("rustfmt"));
    assert!(toolchain.contains("clippy"));
    assert!(toolchain.contains("wasm32-unknown-unknown"));
    assert!(toolchain.contains("profile = \"minimal\""));
}

#[test]
fn sync_propagates_metadata_clippy_and_cleans_up_dropped_profiles() {
    let dir = TempDir::new().expect("create tempdir");
    write_file(
        dir.path(),
        "Cargo.toml",
        r#"[workspace]
resolver = "3"
members = ["crates/svc"]

[workspace.metadata.rust-style-guide]
version = "0.1.0"

[workspace.metadata.rust-style-guide.clippy]
disallowed-names = ["foo_bar"]

[[workspace.metadata.rust-style-guide.clippy.disallowed-methods]]
path = "std::env::set_var"
reason = "unsound in multi-threaded processes"
"#,
    );
    write_file(
        dir.path(),
        "crates/svc/Cargo.toml",
        r#"[package]
name = "svc"
version = "0.1.0"
edition = "2024"

[package.metadata.rust-style-guide]
profiles = ["async"]
"#,
    );
    write_file(dir.path(), "crates/svc/src/lib.rs", "pub fn run() {}\n");

    let first = run_rsg(dir.path(), &["sync"]);
    assert!(
        first.status.success(),
        "sync failed: {}",
        String::from_utf8_lossy(&first.stderr)
    );

    let root_clippy = read_file(dir.path(), "clippy.toml");
    assert!(root_clippy.contains("foo_bar"));
    assert!(root_clippy.contains("std::env::set_var"));

    let local_clippy = read_file(dir.path(), "crates/svc/clippy.toml");
    assert!(local_clippy.starts_with("# Managed by cargo-rsg"));
    assert!(local_clippy.contains("std::thread::sleep"));
    assert!(local_clippy.contains("std::env::set_var"));
    assert!(local_clippy.contains("foo_bar"));

    let svc_lib = read_file(dir.path(), "crates/svc/src/lib.rs");
    assert!(svc_lib.contains("// rsg:profile-begin"));
    assert!(svc_lib.contains("clippy::large_futures"));

    // Drop the async profile and re-sync -> stale crate-local clippy.toml and empty block removed.
    write_file(
        dir.path(),
        "crates/svc/Cargo.toml",
        r#"[package]
name = "svc"
version = "0.1.0"
edition = "2024"

[lints]
workspace = true
"#,
    );

    let second = run_rsg(dir.path(), &["sync"]);
    assert!(
        second.status.success(),
        "second sync failed: {}",
        String::from_utf8_lossy(&second.stderr)
    );
    assert!(
        !dir.path().join("crates/svc/clippy.toml").exists(),
        "stale managed crate-local clippy.toml must be deleted"
    );
    let cleaned_lib = read_file(dir.path(), "crates/svc/src/lib.rs");
    assert!(
        !cleaned_lib.contains("rsg:profile-begin"),
        "empty profile block must be removed:\n{cleaned_lib}"
    );
    assert!(cleaned_lib.contains("pub fn run() {}"));
}

#[test]
fn sync_handles_single_crate_to_workspace_transition() {
    let dir = TempDir::new().expect("create tempdir");
    write_file(
        dir.path(),
        "Cargo.toml",
        r#"[package]
name = "root-pkg"
version = "0.1.0"
edition = "2024"
"#,
    );
    write_file(dir.path(), "src/lib.rs", "pub fn root_fn() {}\n");

    assert!(run_rsg(dir.path(), &["init"]).status.success());

    // Transition to a workspace by adding [workspace] and a second member crate.
    let current = read_file(dir.path(), "Cargo.toml");
    let transitioned =
        format!("[workspace]\nresolver = \"3\"\nmembers = [\".\", \"crates/extra\"]\n\n{current}");
    write_file(dir.path(), "Cargo.toml", &transitioned);
    write_file(
        dir.path(),
        "crates/extra/Cargo.toml",
        r#"[package]
name = "extra"
version = "0.1.0"
edition = "2024"
"#,
    );
    write_file(dir.path(), "crates/extra/src/lib.rs", "pub fn extra() {}\n");

    let synced = run_rsg(dir.path(), &["sync"]);
    assert!(
        synced.status.success(),
        "transition sync failed: {}",
        String::from_utf8_lossy(&synced.stderr)
    );

    let root = read_file(dir.path(), "Cargo.toml");
    assert!(root.contains("[workspace.metadata.rust-style-guide]"));
    assert!(root.contains("[workspace.lints.clippy]"));
    assert!(root.contains("workspace = true"));

    let extra = read_file(dir.path(), "crates/extra/Cargo.toml");
    assert!(extra.contains("workspace = true"));
}

#[test]
fn workspace_transition_moves_every_repository_setting_to_workspace_metadata() {
    let dir = TempDir::new().expect("create tempdir");
    write_file(
        dir.path(),
        "Cargo.toml",
        "[package]\nname = \"root-pkg\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    write_file(dir.path(), "src/lib.rs", "//! Root.\n");
    assert!(run_rsg(dir.path(), &["init"]).status.success());

    let settings = r#"[package.metadata.rust-style-guide]
exempt-crates = [{ name = "root-pkg", reason = "migration" }]
generated-paths = ["src/generated.rs"]
allow-default-features = ["clap"]
allow-ignored-tests = ["slow"]
allow-dyn-trait = [{ path = "src/lib.rs", reason = "plugin boundary" }]
clippy-checks = [{ package = "root-pkg" }]
clippy = { disallowed-names = ["scratch"] }
"#;
    let single = read_file(dir.path(), "Cargo.toml")
        .replace("[package.metadata.rust-style-guide]\n", settings);
    write_file(
        dir.path(),
        "Cargo.toml",
        &format!("[workspace]\nresolver = \"3\"\nmembers = [\".\", \"crates/extra\"]\n\n{single}"),
    );
    write_file(
        dir.path(),
        "crates/extra/Cargo.toml",
        "[package]\nname = \"extra\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    write_file(dir.path(), "crates/extra/src/lib.rs", "//! Extra.\n");
    let synced = run_rsg(dir.path(), &["sync"]);
    assert!(
        synced.status.success(),
        "{}",
        String::from_utf8_lossy(&synced.stderr)
    );

    let manifest: toml::Value =
        toml::from_str(&read_file(dir.path(), "Cargo.toml")).expect("valid manifest");
    let moved = manifest["workspace"]["metadata"]["rust-style-guide"]
        .as_table()
        .expect("workspace metadata");
    for key in [
        "version",
        "exempt-crates",
        "generated-paths",
        "allow-default-features",
        "allow-ignored-tests",
        "allow-dyn-trait",
        "clippy",
        "clippy-checks",
    ] {
        assert!(moved.contains_key(key), "`{key}` was not moved: {moved:?}");
    }
    let left_behind = manifest["package"]
        .get("metadata")
        .and_then(|metadata| metadata.get("rust-style-guide"))
        .and_then(toml::Value::as_table)
        .is_some_and(|table| !table.is_empty());
    assert!(
        !left_behind,
        "settings left in package metadata: {manifest}"
    );
}
