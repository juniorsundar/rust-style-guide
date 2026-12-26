//! Offline CLI integration tests for exempt-crates ratcheting across `init --ratchet`, `sync`, and `check`.

use std::path::Path;

use serde_json::Value;
use tempfile::TempDir;

use crate::support::{read_file, run_rsg, write_file};

fn create_two_crate_workspace(
    dir: &TempDir,
    root_extra: &str,
    alpha_extra: &str,
    beta_extra: &str,
    alpha_lib_rs: &str,
    beta_lib_rs: &str,
) {
    write_file(
        dir.path(),
        "Cargo.toml",
        &format!(
            "[workspace]\nmembers = [\"crates/alpha\", \"crates/beta\"]\nresolver = \"3\"\n{root_extra}"
        ),
    );
    write_file(
        dir.path(),
        "crates/alpha/Cargo.toml",
        &format!(
            "[package]\nname = \"alpha\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n{alpha_extra}"
        ),
    );
    write_file(dir.path(), "crates/alpha/src/lib.rs", alpha_lib_rs);

    write_file(
        dir.path(),
        "crates/beta/Cargo.toml",
        &format!(
            "[package]\nname = \"beta\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n{beta_extra}"
        ),
    );
    write_file(dir.path(), "crates/beta/src/lib.rs", beta_lib_rs);
}

fn run_check_json(dir: &Path, extra_args: &[&str]) -> (bool, Value) {
    let mut args = vec!["check"];
    args.extend_from_slice(extra_args);
    args.extend(["--format", "json"]);
    let out = run_rsg(dir, &args);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let report: Value = serde_json::from_str(&stdout).expect("valid JSON from cargo rsg check");
    (out.status.success(), report)
}

fn find_stage<'a>(report: &'a Value, stage_num: u64, name: &str) -> &'a Value {
    report["stages"]
        .as_array()
        .expect("stages array")
        .iter()
        .find(|s| s["stage"] == stage_num && s["name"] == name)
        .expect("requested stage present in report")
}

fn has_diagnostic_rule(report: &Value, rule: &str) -> bool {
    report["diagnostics"]
        .as_array()
        .expect("diagnostics array")
        .iter()
        .any(|d| d["rule"] == rule)
}

fn unexempt_crate(dir: &Path, name: &str) {
    let block = format!(
        "[[workspace.metadata.rust-style-guide.exempt-crates]]\nname = \"{name}\"\nreason = \"TODO: migrate legacy crate to Universal Core\"\n"
    );
    let updated = read_file(dir, "Cargo.toml").replace(&block, "");
    write_file(dir, "Cargo.toml", &updated);
}

fn create_partially_exempt_dep_workspace(dir: &TempDir) {
    write_file(
        dir.path(),
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/active\", \"crates/legacy\"]\nresolver = \"3\"\n",
    );
    write_file(
        dir.path(),
        "crates/legacy/Cargo.toml",
        "[package]\nname = \"legacy\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    write_file(
        dir.path(),
        "crates/legacy/src/lib.rs",
        "/// Broken doc link [`DoesNotExist`].\npub fn   legacy_val(  ) -> u32{let x = true; if x == true { 42 } else { 0 }}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn legacy_test_passes() {\n        assert_eq!(super::legacy_val(), 42);\n    }\n}\n",
    );
    write_file(
        dir.path(),
        "crates/active/Cargo.toml",
        "[package]\nname = \"active\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n[dependencies]\nlegacy = { path = \"../legacy\" }\n",
    );
    write_file(
        dir.path(),
        "crates/active/src/lib.rs",
        "//! Active crate depending on an exempt legacy path dependency.\n\n/// Calls into the exempt legacy crate.\n///\n/// ```\n/// assert_eq!(active::read_value(), 42);\n/// ```\npub fn read_value() -> u32 {\n    legacy::legacy_val()\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn active_test_passes() {\n        assert_eq!(super::read_value(), 42);\n    }\n}\n",
    );
    assert!(run_rsg(dir.path(), &["init", "--ratchet"]).status.success());
    unexempt_crate(dir.path(), "active");
    assert!(run_rsg(dir.path(), &["sync"]).status.success());
}

#[test]
fn init_ratchet_and_sync_preserve_workspace_lints_on_exempt_crates_with_advisory_note() {
    let dir = TempDir::new().expect("tempdir");
    create_two_crate_workspace(
        &dir,
        "\n[workspace.lints.rust]\nunsafe_code = \"warn\"\n",
        "\n[lints]\nworkspace = true\n",
        "",
        "//! Alpha crate.\n\n/// Returns one.\npub fn one() -> u32 {\n    1\n}\n",
        "//! Beta crate.\n\n/// Returns two.\npub fn two() -> u32 {\n    2\n}\n",
    );

    let init_out = run_rsg(dir.path(), &["init", "--ratchet"]);
    assert!(init_out.status.success());
    let init_stdout = String::from_utf8_lossy(&init_out.stdout);
    let advisory = init_stdout
        .lines()
        .find(|line| line.contains("exempt crate(s) inheriting"))
        .expect("advisory note in init output");
    assert!(
        advisory.contains("(alpha)")
            && advisory.contains("workspace = true")
            && advisory.contains("cargo rsg sync"),
        "advisory must name only alpha: {advisory}"
    );
    let alpha_manifest = read_file(dir.path(), "crates/alpha/Cargo.toml");
    assert!(alpha_manifest.contains("[lints]") && alpha_manifest.contains("workspace = true"));
    assert!(!read_file(dir.path(), "crates/beta/Cargo.toml").contains("[lints]"));

    let sync_out = run_rsg(dir.path(), &["sync"]);
    assert!(sync_out.status.success());
    let sync_stdout = String::from_utf8_lossy(&sync_out.stdout);
    assert!(sync_stdout.contains("alpha") && sync_stdout.contains("workspace = true"));
    assert!(read_file(dir.path(), "crates/alpha/Cargo.toml").contains("workspace = true"));

    let (_, report) = run_check_json(dir.path(), &["--quick"]);
    let advisory_notes = report["advisory_notes"].as_array().expect("advisory_notes");
    assert!(advisory_notes.iter().any(|note| {
        note.as_str()
            .is_some_and(|text| text.contains("alpha") && text.contains("cargo rsg sync"))
    }));

    // Temporarily removing `[lints] workspace = true` is restored by `sync` upon un-exemption.
    write_file(
        dir.path(),
        "crates/alpha/Cargo.toml",
        "[package]\nname = \"alpha\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    unexempt_crate(dir.path(), "alpha");
    let restore_out = run_rsg(dir.path(), &["sync"]);
    assert!(restore_out.status.success());
    assert!(read_file(dir.path(), "crates/alpha/Cargo.toml").contains("workspace = true"));
    assert!(!String::from_utf8_lossy(&restore_out.stdout).contains("exempt crate(s) inheriting"));
}

#[test]
fn fully_exempt_workspace_skips_stages_2_to_4_and_runs_stage_5_tests() {
    let dir = TempDir::new().expect("tempdir");
    create_two_crate_workspace(
        &dir,
        "",
        "",
        "",
        "/// Broken link [`MissingAlpha`].\npub fn   alpha_val(  ) -> u32{if true { 1 } else { 2 }}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn alpha_unit_works() {\n        assert_eq!(super::alpha_val(), 1);\n    }\n}\n",
        "/// Broken link [`MissingBeta`].\n///\n/// ```\n/// assert_eq!(beta::beta_val(), 2);\n/// ```\npub fn   beta_val(  ) -> u32{2}\n",
    );
    assert!(run_rsg(dir.path(), &["init", "--ratchet"]).status.success());

    let (ok, report) = run_check_json(dir.path(), &[]);
    assert!(ok, "fully exempt workspace should pass: {report}");
    for (stage_num, name) in [(2, "fmt"), (3, "clippy"), (4, "doc")] {
        let stage = find_stage(&report, stage_num, name);
        assert_eq!(stage["status"], Value::String("skipped".to_owned()));
        assert!(
            stage["detail"]
                .as_str()
                .is_some_and(|d| d.contains("exempt"))
        );
    }
    assert_eq!(
        find_stage(&report, 5, "test")["status"],
        Value::String("passed".to_owned())
    );

    // Failing unit test in exempt crate fails Stage 5.
    write_file(
        dir.path(),
        "crates/alpha/src/lib.rs",
        "pub fn alpha_val() -> u32 { 1 }\n#[cfg(test)] mod tests { #[test] fn f() { assert_eq!(1, 2); } }\n",
    );
    let (unit_ok, unit_report) = run_check_json(dir.path(), &[]);
    assert!(!unit_ok);
    assert_eq!(
        find_stage(&unit_report, 5, "test")["status"],
        Value::String("failed".to_owned())
    );

    // Failing doctest in exempt crate fails Stage 5.
    write_file(
        dir.path(),
        "crates/alpha/src/lib.rs",
        "pub fn alpha_val() -> u32 { 1 }\n",
    );
    write_file(
        dir.path(),
        "crates/beta/src/lib.rs",
        "/// ```\n/// assert_eq!(beta::beta_val(), 99);\n/// ```\npub fn beta_val() -> u32 { 2 }\n",
    );
    let (doc_ok, doc_report) = run_check_json(dir.path(), &[]);
    assert!(!doc_ok);
    assert_eq!(
        find_stage(&doc_report, 5, "test")["status"],
        Value::String("failed".to_owned())
    );
}

#[test]
fn partially_exempt_workspace_scopes_stages_2_to_4_with_no_deps_and_runs_all_stage_5_tests() {
    let dir = TempDir::new().expect("tempdir");
    create_partially_exempt_dep_workspace(&dir);

    let (ok, report) = run_check_json(dir.path(), &[]);
    assert!(ok, "partially exempt workspace should pass: {report}");
    for (stage_num, name) in [
        (1, "custom"),
        (2, "fmt"),
        (3, "clippy"),
        (4, "doc"),
        (5, "test"),
    ] {
        assert_eq!(
            find_stage(&report, stage_num, name)["status"],
            Value::String("passed".to_owned())
        );
    }

    // `--ci` (`--locked`) also passes once Cargo.lock exists.
    let (ci_ok, ci_report) = run_check_json(dir.path(), &["--ci"]);
    assert!(ci_ok, "partially exempt --ci should pass: {ci_report}");

    let clean_active = read_file(dir.path(), "crates/active/src/lib.rs");

    // Stage 2 catches bad formatting in active crate.
    write_file(
        dir.path(),
        "crates/active/src/lib.rs",
        "//! Active.\n/// Calls legacy.\npub fn   read_value(  ) -> u32{legacy::legacy_val()}\n",
    );
    let (ok, r) = run_check_json(dir.path(), &["--quick"]);
    assert!(!ok && has_diagnostic_rule(&r, "pipeline.fmt"));

    // Stage 3 catches Clippy warning in active crate.
    write_file(
        dir.path(),
        "crates/active/src/lib.rs",
        "//! Active.\n\n/// Calls legacy.\npub fn read_value() -> u32 {\n    let f = true;\n    if f == true {\n        legacy::legacy_val()\n    } else {\n        0\n    }\n}\n",
    );
    let (ok, r) = run_check_json(dir.path(), &["--quick"]);
    assert!(!ok && has_diagnostic_rule(&r, "pipeline.clippy"));

    // Stage 4 catches rustdoc warning in active crate.
    write_file(
        dir.path(),
        "crates/active/src/lib.rs",
        "//! Active.\n\n/// Broken link [`MissingTarget`].\npub fn read_value() -> u32 {\n    legacy::legacy_val()\n}\n",
    );
    let (ok, r) = run_check_json(dir.path(), &[]);
    assert!(!ok && has_diagnostic_rule(&r, "pipeline.doc"));

    // Stage 5 still executes tests inside the exempt `legacy` crate.
    write_file(dir.path(), "crates/active/src/lib.rs", &clean_active);
    write_file(
        dir.path(),
        "crates/legacy/src/lib.rs",
        "pub fn   legacy_val(  ) -> u32{42}\n#[cfg(test)] mod tests { #[test] fn f() { assert_eq!(1, 2); } }\n",
    );
    let (ok, r) = run_check_json(dir.path(), &[]);
    assert!(!ok && has_diagnostic_rule(&r, "pipeline.test"));
    let report = r.to_string();
    assert!(report.contains("test tests::f ... FAILED"), "{report}");
    assert!(report.contains("left: 1"), "{report}");

    // Zero-exempt workspace passes full workspace checks and omits empty exempt JSON fields.
    write_file(
        dir.path(),
        "crates/legacy/src/lib.rs",
        "//! Legacy crate migrated to Universal Core.\n\n/// Returns forty-two.\npub fn legacy_val() -> u32 {\n    42\n}\n",
    );
    unexempt_crate(dir.path(), "legacy");
    assert!(run_rsg(dir.path(), &["sync"]).status.success());

    let (ok, zero_report) = run_check_json(dir.path(), &[]);
    assert!(ok, "zero-exempt workspace should pass: {zero_report}");
    assert_eq!(
        zero_report["exempt_crates"].as_array().map(Vec::len),
        Some(0)
    );
    assert!(
        zero_report["suppressions"]
            .get("exempt_production")
            .is_none()
    );
    assert!(zero_report["suppressions"].get("exempt_test").is_none());
}

#[test]
fn stage_6_audits_exempt_suppressions_separately_with_zero_stage_1_errors() {
    let dir = TempDir::new().expect("tempdir");
    write_file(
        dir.path(),
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/active\", \"crates/legacy\"]\nresolver = \"3\"\n",
    );
    write_file(
        dir.path(),
        "crates/active/Cargo.toml",
        "[package]\nname = \"active\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    write_file(
        dir.path(),
        "crates/active/src/lib.rs",
        "//! Active crate.\n\n#[expect(dead_code, reason = \"active prod suppression\")]\nfn internal_active() -> u32 {\n    1\n}\n\n/// Public entry.\npub fn active_val() -> u32 {\n    2\n}\n\n#[cfg(test)]\nmod tests {\n    #[expect(dead_code, reason = \"active test suppression\")]\n    fn test_helper() {}\n\n    #[test]\n    fn active_works() {\n        assert_eq!(super::active_val(), 2);\n    }\n}\n",
    );
    write_file(
        dir.path(),
        "crates/legacy/Cargo.toml",
        "[package]\nname = \"legacy\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    write_file(
        dir.path(),
        "crates/legacy/src/lib.rs",
        "#![allow(dead_code)]\nmod utils;\n\n#[allow(warnings)]\npub fn legacy_val() -> u32 {\n    utils::value()\n}\n\n#[cfg(test)]\nmod tests {\n    #[allow(clippy::unwrap_used)]\n    #[test]\n    #[ignore]\n    fn legacy_ignored_test() {\n        let _ = Some(1).unwrap();\n    }\n}\n",
    );
    let big_utils = format!(
        "pub fn value() -> u32 {{\n    1\n}}\n{}",
        "// padding line\n".repeat(520)
    );
    write_file(dir.path(), "crates/legacy/src/utils.rs", &big_utils);

    assert!(run_rsg(dir.path(), &["init", "--ratchet"]).status.success());
    unexempt_crate(dir.path(), "active");
    assert!(run_rsg(dir.path(), &["sync"]).status.success());

    let (ok, report) = run_check_json(dir.path(), &["--quick"]);
    assert!(
        ok,
        "exempt Stage 1 violations must not fail check: {report}"
    );
    assert_eq!(report["diagnostics"].as_array().map(Vec::len), Some(0));
    assert_eq!(report["large_files"].as_array().map(Vec::len), Some(0));

    let suppressions = &report["suppressions"];
    assert_eq!(suppressions["production"].as_array().map(Vec::len), Some(1));
    assert_eq!(suppressions["test"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        suppressions["exempt_production"].as_array().map(Vec::len),
        Some(2)
    );
    assert_eq!(
        suppressions["exempt_test"].as_array().map(Vec::len),
        Some(1)
    );

    let human_out = run_rsg(dir.path(), &["check", "--quick"]);
    assert!(human_out.status.success());
    let human_stdout = String::from_utf8_lossy(&human_out.stdout);
    assert!(human_stdout.contains(
        "suppression audit: 1 active production, 1 active test, 2 exempt production, 1 exempt test"
    ));
    assert!(human_stdout.contains("exempt production:") && human_stdout.contains("exempt test:"));
}

/// `app` depends on `base`, and `legacy` stays exempt so that Clippy keeps running with `--no-deps`.
/// `base` inherits the workspace lints from the start, so lifting its exemption changes no build input.
fn create_dependency_with_finding(dir: &TempDir, clippy_checks: &str, finding_cfg: &str) {
    write_file(
        dir.path(),
        "Cargo.toml",
        &format!(
            "[workspace]\nmembers = [\"crates/app\", \"crates/base\", \"crates/legacy\"]\nresolver = \"3\"\n\n[workspace.lints.rust]\nunsafe_code = \"deny\"\n\n[workspace.metadata.rust-style-guide]\nclippy-checks = [{clippy_checks}]\n"
        ),
    );
    write_file(
        dir.path(),
        "crates/app/Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n[features]\nextra = [\"base/extra\"]\n\n[dependencies]\nbase = { path = \"../base\" }\n",
    );
    write_file(
        dir.path(),
        "crates/app/src/lib.rs",
        "//! App crate.\n\n/// Reads from the base crate.\npub fn read_value() -> u32 {\n    base::value()\n}\n",
    );
    write_file(
        dir.path(),
        "crates/base/Cargo.toml",
        "[package]\nname = \"base\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n[features]\nextra = []\n\n[lints]\nworkspace = true\n",
    );
    write_file(
        dir.path(),
        "crates/base/src/lib.rs",
        &format!(
            "//! Base crate.\n\n/// Returns a constant.\npub fn value() -> u32 {{\n    7\n}}\n\n/// Compares a flag needlessly.\n#[cfg({finding_cfg})]\npub fn noisy(flag: bool) -> bool {{\n    flag == true\n}}\n"
        ),
    );
    write_file(
        dir.path(),
        "crates/legacy/Cargo.toml",
        "[package]\nname = \"legacy\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    );
    write_file(
        dir.path(),
        "crates/legacy/src/lib.rs",
        "//! Legacy crate.\n",
    );
    assert!(run_rsg(dir.path(), &["init", "--ratchet"]).status.success());
    unexempt_crate(dir.path(), "app");
    assert!(run_rsg(dir.path(), &["sync"]).status.success());
}

#[test]
fn lifting_an_exemption_lints_a_crate_that_was_already_built_as_a_dependency() {
    let dir = TempDir::new().expect("tempdir");
    // Only the library's normal build has the finding, which is the build `app` already uses.
    create_dependency_with_finding(&dir, "", "not(test)");
    let (passed, report) = run_check_json(dir.path(), &["--quick"]);
    assert!(passed, "{report}");

    unexempt_crate(dir.path(), "base");
    assert!(run_rsg(dir.path(), &["sync"]).status.success());
    let (passed, report) = run_check_json(dir.path(), &["--quick"]);
    assert!(!passed, "{report}");
    assert!(has_diagnostic_rule(&report, "pipeline.clippy"), "{report}");
}

#[test]
fn a_clippy_check_lints_a_crate_that_an_earlier_one_built_as_a_dependency() {
    let dir = TempDir::new().expect("tempdir");
    create_dependency_with_finding(
        &dir,
        "{ package = \"app\", features = [\"extra\"], all-targets = false }, { package = \"base\", features = [\"extra\"], all-targets = false }",
        "feature = \"extra\"",
    );
    unexempt_crate(dir.path(), "base");
    assert!(run_rsg(dir.path(), &["sync"]).status.success());

    let (passed, report) = run_check_json(dir.path(), &[]);
    assert!(!passed, "{report}");
    assert!(
        has_diagnostic_rule(&report, "pipeline.clippy-checks"),
        "{report}"
    );
}
