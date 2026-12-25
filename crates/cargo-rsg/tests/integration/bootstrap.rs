//! Bootstrap CLI, embedded baseline, and workspace discovery integration tests.

use std::process::Command;

use cargo_rsg::baselines::{
    Profile, ProfileError, ProfileTarget, clippy_baseline, deny_baseline_table, profile_baseline,
    rustfmt_baseline, toolchain_baseline, workspace_lints_table,
};
use cargo_rsg::workspace::{DiscoveryError, discover_workspace};
use tempfile::TempDir;

use crate::support::{cargo_rsg_bin, write_file};

#[test]
fn cli_direct_and_cargo_subcommand_version_and_help() {
    let direct_ver = Command::new(cargo_rsg_bin())
        .arg("--version")
        .output()
        .expect("run cargo-rsg --version");
    assert!(direct_ver.status.success());
    let direct_stdout = String::from_utf8_lossy(&direct_ver.stdout);
    assert!(
        direct_stdout.contains(env!("CARGO_PKG_VERSION")),
        "expected the package version in `{direct_stdout}`"
    );

    let subcmd_ver = Command::new(cargo_rsg_bin())
        .args(["rsg", "--version"])
        .output()
        .expect("run cargo-rsg rsg --version");
    assert!(subcmd_ver.status.success());
    let subcmd_stdout = String::from_utf8_lossy(&subcmd_ver.stdout);
    assert!(
        subcmd_stdout.contains(env!("CARGO_PKG_VERSION")),
        "expected the package version in `{subcmd_stdout}`"
    );

    let help = Command::new(cargo_rsg_bin())
        .args(["rsg", "--help"])
        .output()
        .expect("run cargo-rsg rsg --help");
    assert!(help.status.success());
    let help_stdout = String::from_utf8_lossy(&help.stdout);
    for subcommand in ["init", "sync", "check", "contract"] {
        assert!(
            help_stdout.contains(subcommand),
            "help output missing `{subcommand}`:\n{help_stdout}"
        );
    }
}

const REQUIRED_CLIPPY_DENY_LINTS: &[&str] = &[
    "unwrap_used",
    "panic",
    "unused_result_ok",
    "string_slice",
    "mem_forget",
    "wildcard_enum_match_arm",
    "clone_on_ref_ptr",
    "allow_attributes",
    "allow_attributes_without_reason",
    "ignore_without_reason",
];

#[test]
fn embedded_baselines_parse_and_match_spec() {
    let lints = workspace_lints_table().expect("parse workspace-lints.toml");
    let clippy_lints = lints["workspace"]["lints"]["clippy"]
        .as_table()
        .expect("clippy lints table");
    for &required_deny in REQUIRED_CLIPPY_DENY_LINTS {
        assert_eq!(
            clippy_lints
                .get(required_deny)
                .and_then(toml::Value::as_str),
            Some("deny"),
            "expected clippy.{required_deny} = \"deny\""
        );
    }
    assert!(
        !clippy_lints.contains_key("let_underscore_must_use"),
        "clippy.let_underscore_must_use must be removed from Universal Core baseline"
    );
    assert_eq!(
        lints["workspace"]["lints"]["rust"]["unfulfilled_lint_expectations"].as_str(),
        Some("deny")
    );

    let clippy = clippy_baseline().expect("parse clippy.toml");
    assert_eq!(clippy.too_many_lines_threshold, 80);
    assert_eq!(clippy.max_fn_params_bools, 2);
    assert!(clippy.allow_print_in_tests);

    let rustfmt = rustfmt_baseline().expect("parse rustfmt.toml");
    assert_eq!(rustfmt.style_edition, "2024");
    assert_eq!(rustfmt.newline_style, "Unix");
    assert!(rustfmt.use_field_init_shorthand);

    let toolchain = toolchain_baseline().expect("parse rust-toolchain.toml");
    assert_eq!(toolchain.toolchain.channel, "1.100.1");
    assert_eq!(toolchain.toolchain.components, vec!["rustfmt", "clippy"]);

    let deny = deny_baseline_table().expect("parse deny.toml");
    assert!(deny.contains_key("advisories"));
    assert!(deny.contains_key("licenses"));

    let library = profile_baseline(Profile::Library).expect("parse library profile");
    assert_eq!(library.targets, vec![ProfileTarget::Lib]);
    assert!(library.feature_matrix_check);
    assert!(library.semver_checks);
    assert!(
        library
            .crate_root_deny_lints
            .contains(&"missing_docs".to_owned())
    );
    assert!(
        library
            .crate_root_deny_lints
            .contains(&"clippy::exit".to_owned())
    );

    let async_profile = profile_baseline(Profile::Async).expect("parse async profile");
    assert_eq!(
        async_profile.targets,
        vec![ProfileTarget::Lib, ProfileTarget::Bin]
    );
    assert!(
        async_profile
            .crate_root_deny_lints
            .contains(&"clippy::large_futures".to_owned())
    );
    assert!(
        async_profile
            .disallowed_methods
            .iter()
            .any(|m| m.path == "std::thread::sleep" && !m.allow_invalid)
    );
    assert!(
        async_profile
            .disallowed_methods
            .iter()
            .any(|m| m.path == "tokio::sync::mpsc::unbounded_channel" && m.allow_invalid)
    );
}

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
