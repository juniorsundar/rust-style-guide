//! Workspace discovery integration tests.

use cargo_rsg::baselines::{Profile, ProfileError};
use cargo_rsg::workspace::{DiscoveryError, discover_workspace};
use tempfile::TempDir;

use crate::support::write_file;

#[test]
fn discover_single_crate_repo_and_profiles() {
    let dir = TempDir::new().expect("create tempdir");
    write_file(
        dir.path(),
        "Cargo.toml",
        r#"[package]
name = "solo"
version = "0.1.0"
edition = "2024"

[package.metadata.rust-style-guide]
version = "0.1.0"
profiles = ["library"]
"#,
    );
    write_file(dir.path(), "src/lib.rs", "pub fn answer() -> u32 { 42 }\n");

    let ws = discover_workspace(dir.path()).expect("discover single-crate repo");
    assert!(ws.is_single_crate);
    assert_eq!(ws.metadata.version.as_deref(), Some("0.1.0"));
    assert_eq!(ws.members.len(), 1);
    assert_eq!(ws.members[0].name, "solo");
    assert_eq!(ws.members[0].profiles, vec![Profile::Library]);
    assert!(!ws.members[0].is_exempt);
}

#[test]
fn discover_multi_crate_workspace_with_exemptions_and_stacked_profiles() {
    let dir = TempDir::new().expect("create tempdir");
    write_file(
        dir.path(),
        "Cargo.toml",
        r#"[workspace]
resolver = "3"
members = ["crates/core-lib", "crates/legacy-bin"]

[workspace.metadata.rust-style-guide]
version = "0.1.0"

[[workspace.metadata.rust-style-guide.exempt-crates]]
name = "legacy-bin"
reason = "scheduled for Q2 migration"
"#,
    );
    write_file(
        dir.path(),
        "crates/core-lib/Cargo.toml",
        r#"[package]
name = "core-lib"
version = "0.1.0"
edition = "2024"

[package.metadata.rust-style-guide]
profiles = ["async", "library", "async"]
"#,
    );
    write_file(dir.path(), "crates/core-lib/src/lib.rs", "");

    write_file(
        dir.path(),
        "crates/legacy-bin/Cargo.toml",
        r#"[package]
name = "legacy-bin"
version = "0.1.0"
edition = "2024"
"#,
    );
    write_file(
        dir.path(),
        "crates/legacy-bin/src/main.rs",
        "fn main() {}\n",
    );

    let ws = discover_workspace(dir.path()).expect("discover workspace");
    assert!(!ws.is_single_crate);
    assert_eq!(ws.metadata.version.as_deref(), Some("0.1.0"));
    assert_eq!(ws.metadata.exempt_crates.len(), 1);
    assert_eq!(ws.members.len(), 2);

    assert_eq!(ws.members[0].name, "core-lib");
    assert_eq!(
        ws.members[0].profiles,
        vec![Profile::Library, Profile::Async]
    );
    assert!(!ws.members[0].is_exempt);

    assert_eq!(ws.members[1].name, "legacy-bin");
    assert_eq!(ws.members[1].profiles, Vec::new());
    assert!(ws.members[1].is_exempt);
}

#[test]
fn discover_rejects_reserved_and_unknown_profiles() {
    for (bad_profile, expected) in [
        (
            "no-std",
            ProfileError::Reserved {
                name: "no-std".to_owned(),
            },
        ),
        (
            "high-assurance",
            ProfileError::Reserved {
                name: "high-assurance".to_owned(),
            },
        ),
        (
            "bogus",
            ProfileError::Unknown {
                name: "bogus".to_owned(),
            },
        ),
    ] {
        let dir = TempDir::new().expect("create tempdir");
        write_file(
            dir.path(),
            "Cargo.toml",
            &format!(
                r#"[package]
name = "bad-crate"
version = "0.1.0"
edition = "2024"

[package.metadata.rust-style-guide]
profiles = ["{bad_profile}"]
"#
            ),
        );
        write_file(dir.path(), "src/lib.rs", "");

        let err = discover_workspace(dir.path()).expect_err("expected profile error");
        let DiscoveryError::InvalidProfile { crate_name, source } = err else {
            panic!("unexpected error variant: {err:?}");
        };
        assert_eq!(crate_name, "bad-crate");
        assert_eq!(source, expected);
    }
}
