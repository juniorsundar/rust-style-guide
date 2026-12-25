//! Offline integration tests for `v0.2.0` one-sanctioned-way Clippy lints and `manifest.explicit-publish`.

use std::path::Path;
use std::process::Command;

use tempfile::TempDir;

use crate::support::{check_json, diagnostic_rules, read_file, run_rsg, write_file};

#[test]
fn one_way_clippy_lints_enforced_by_compiler() {
    let tmp = TempDir::new().expect("tempdir");
    write_file(
        tmp.path(),
        "Cargo.toml",
        "[package]\nname = \"neg_one_way_lints\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    write_file(
        tmp.path(),
        "src/lib.rs",
        "use std::rc::Rc;\nuse std::sync::Arc;\npub enum Mode { Fast, Safe, Strict }\npub fn rank(m: Mode) -> u8 { match m { Mode::Fast => 1, _ => 0 } }\npub fn dup_arc(v: &Arc<u32>) -> Arc<u32> { v.clone() }\npub fn dup_rc(v: &Rc<u32>) -> Rc<u32> { v.clone() }\n",
    );
    assert!(run_rsg(tmp.path(), &["init"]).status.success());

    let clippy = Command::new("cargo")
        .args(["clippy", "--all-targets", "--", "-D", "warnings"])
        .current_dir(tmp.path())
        .output()
        .expect("run cargo clippy");
    assert!(!clippy.status.success(), "expected clippy to fail");
    let stderr = String::from_utf8_lossy(&clippy.stderr);
    assert!(
        stderr.contains("wildcard_enum_match_arm") || stderr.contains("wildcard-enum-match-arm"),
        "expected wildcard_enum_match_arm error, got:\n{stderr}"
    );
    assert!(
        stderr.contains("clone_on_ref_ptr") || stderr.contains("clone-on-ref-ptr"),
        "expected clone_on_ref_ptr error, got:\n{stderr}"
    );

    // Positive check: explicit arms and Arc::clone / Rc::clone pass.
    write_file(
        tmp.path(),
        "src/lib.rs",
        "use std::rc::Rc;\nuse std::sync::Arc;\n\n#[derive(Clone, Copy)]\npub enum Mode {\n    Fast,\n    Safe,\n    Strict,\n}\n\npub fn rank(mode: Mode) -> u8 {\n    match mode {\n        Mode::Fast => 1,\n        Mode::Safe | Mode::Strict => 0,\n    }\n}\n\npub fn dup_arc(value: &Arc<u32>) -> Arc<u32> {\n    Arc::clone(value)\n}\n\npub fn dup_rc(value: &Rc<u32>) -> Rc<u32> {\n    Rc::clone(value)\n}\n",
    );
    let (passed, json) = check_json(tmp.path(), &["--quick"]);
    assert!(passed, "expected compliant crate to pass:\n{json}");
}

fn seed_publish_workspace(root: &Path) {
    write_file(
        root,
        "Cargo.toml",
        r#"[workspace]
resolver = "3"
members = [
    "crates/lib-omitted",
    "crates/macro-omitted",
    "crates/lib-false",
    "crates/lib-true",
    "crates/lib-registry",
    "crates/lib-inherited",
    "crates/bin-only",
    "crates/exempt-lib",
]

[workspace.package]
version = "0.1.0"
edition = "2024"
publish = false

[workspace.metadata.rust-style-guide]
exempt-crates = [{ name = "exempt-lib", reason = "legacy crate" }]
"#,
    );

    let libs = [
        ("lib-omitted", ""),
        ("lib-false", "publish = false\n"),
        ("lib-true", "publish = true\n"),
        ("lib-registry", "publish = [\"internal-reg\"]\n"),
        ("lib-inherited", "publish.workspace = true\n"),
        ("exempt-lib", ""),
    ];
    for (name, pub_line) in libs {
        write_file(
            root,
            &format!("crates/{name}/Cargo.toml"),
            &format!(
                "[package]\nname = \"{name}\"\nversion.workspace = true\nedition.workspace = true\n{pub_line}"
            ),
        );
        write_file(
            root,
            &format!("crates/{name}/src/lib.rs"),
            "pub fn ok() {}\n",
        );
    }

    write_file(
        root,
        "crates/macro-omitted/Cargo.toml",
        "[package]\nname = \"macro-omitted\"\nversion.workspace = true\nedition.workspace = true\n\n[lib]\nproc-macro = true\n",
    );
    write_file(
        root,
        "crates/macro-omitted/src/lib.rs",
        "//! Proc macro fixture.\n",
    );

    write_file(
        root,
        "crates/bin-only/Cargo.toml",
        "[package]\nname = \"bin-only\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(root, "crates/bin-only/src/main.rs", "fn main() {}\n");
}

#[test]
fn explicit_publish_rejects_omitted_lib_and_accepts_explicit_binary_and_exempt() {
    let tmp = TempDir::new().expect("tempdir");
    seed_publish_workspace(tmp.path());

    let init = run_rsg(tmp.path(), &["init"]);
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    let (passed, json) = check_json(tmp.path(), &["--quick", "--fail-fast"]);
    assert!(!passed, "expected manifest.explicit-publish failure");
    assert_eq!(
        diagnostic_rules(&json),
        vec!["manifest.explicit-publish", "manifest.explicit-publish"],
        "unexpected diagnostics:\n{json}"
    );
    let crates: Vec<&str> = json["diagnostics"]
        .as_array()
        .expect("diagnostics array")
        .iter()
        .filter_map(|d| d["crate_name"].as_str())
        .collect();
    assert_eq!(crates, vec!["lib-omitted", "macro-omitted"]);

    // Adding explicit `publish = false` to both makes the whole workspace pass.
    write_file(
        tmp.path(),
        "crates/lib-omitted/Cargo.toml",
        "[package]\nname = \"lib-omitted\"\nversion.workspace = true\nedition.workspace = true\npublish = false\n\n[lints]\nworkspace = true\n",
    );
    write_file(
        tmp.path(),
        "crates/macro-omitted/Cargo.toml",
        "[package]\nname = \"macro-omitted\"\nversion.workspace = true\nedition.workspace = true\npublish = false\n\n[lib]\nproc-macro = true\n\n[lints]\nworkspace = true\n",
    );
    let (passed_after, json_after) = check_json(tmp.path(), &["--quick"]);
    assert!(
        passed_after,
        "expected workspace to pass once publish is explicit:\n{json_after}"
    );
}

#[test]
fn explicit_publish_covers_a_single_crate_root_and_passing_checks_report_dyn_exceptions() {
    let tmp = TempDir::new().expect("tempdir");
    write_file(
        tmp.path(),
        "Cargo.toml",
        "[package]\nname = \"single_publish\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[package.metadata.rust-style-guide]\nallow-dyn-trait = [{ path = \"src/lib.rs\", reason = \"plugin boundary\" }]\n",
    );
    write_file(
        tmp.path(),
        "src/lib.rs",
        "pub trait Plugin {}\n\npub fn load(_plugin: &dyn Plugin) {}\n",
    );
    assert!(run_rsg(tmp.path(), &["init"]).status.success());

    let (passed, json) = check_json(tmp.path(), &["--quick", "--fail-fast"]);
    assert!(!passed, "expected manifest.explicit-publish failure");
    assert_eq!(diagnostic_rules(&json), vec!["manifest.explicit-publish"]);

    let manifest = read_file(tmp.path(), "Cargo.toml").replace(
        "edition = \"2024\"\n",
        "edition = \"2024\"\npublish = false\n",
    );
    write_file(tmp.path(), "Cargo.toml", &manifest);
    let human = run_rsg(tmp.path(), &["check", "--quick"]);
    let stdout = String::from_utf8_lossy(&human.stdout);
    assert!(
        human.status.success(),
        "expected a passing check:\n{stdout}"
    );
    assert!(
        stdout.contains("src/lib.rs: plugin boundary"),
        "a passing check must still report the exception:\n{stdout}"
    );
}
