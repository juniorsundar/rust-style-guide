//! Offline integration tests for `ast.no-test-branch`, and the scope the three statement
//! rules share.

use tempfile::TempDir;

use crate::support::{
    assert_marked_lines, check_stage_one, crate_with, new_rule_findings, run_rsg, write_file,
};

const TEST_BRANCH: &str = "ast.no-test-branch";

/// Every listed form of test branch, one finding per marked line.
const TEST_BRANCH_FORMS: &str = r#"#![cfg(not(test))] //~

pub struct Probe {
    #[cfg(test)] //~
    pub seen: u8,
    #[cfg(any(test, feature = "x"))] //~
    pub also: u8,
    pub kept: u8,
}

pub fn macros() -> [bool; 7] {
    [
        cfg!(test), //~
        std::cfg!(r#test), //~
        core::cfg!(all(unix, not(test))), //~
        cfg!(any(windows, all(unix, test))), //~
        cfg!(test,), //~
        matches!(cfg!(test), true), //~
        !cfg![not(test)], //~
    ]
}

pub fn statements(mut total: u8) -> u8 {
    #[cfg(test)] //~
    let total = 0;
    #[cfg(test)] //~
    total.checked_add(1);
    #[cfg(test)] //~
    {
        total += 1;
    }
    #[cfg(test)] //~
    println!("probe");
    #[cfg(test)] //~
    use std::fmt as _;
    #[cfg(all(test, unix))] //~
    const LIMIT: u8 = 1;
    #[cfg(r#test)] //~
    total.checked_add(2);
    total
}

pub fn expressions(first: u8) -> Probe {
    let list = [
        #[cfg(test)] //~
        first,
        first,
    ];
    let seen = list.len();
    Probe {
        #[cfg(test)] //~
        seen: 0,
        #[cfg(not(test))] //~
        also: 1,
        kept: u8::try_from(seen).unwrap_or(first),
    }
}

pub fn parameters(#[cfg(test)] probe: u8, value: u8) -> u8 { //~
    value
}

#[cfg(not(test))] //~
pub fn swapped() {}

#[cfg(all(unix, not(test)))] //~
pub mod real;

#[cfg(not(any(test, feature = "x")))] //~
pub use std::fmt as renamed;

pub struct Clock;

impl Clock {
    #[cfg(not(test))] //~
    pub fn now(&self) -> u64 {
        1
    }
}

pub trait Ticks {
    #[cfg(not(test))] //~
    fn tick(&self);
}

pub enum Mode {
    #[cfg(not(test))] //~
    Live,
    Still,
}

#[cfg_attr(test, cfg(any()))] //~
pub fn compiled_out_of_tests() {}

pub fn conditional_statement() {
    #[cfg_attr(all(), cfg(test))] //~
    println!("probe");
}

#[cfg_attr(test, path = "fake.rs")] //~
pub mod mailer;

#[cfg_attr(any(test, feature = "x"), path = "fake.rs")] //~
pub mod sender;

macro_rules! generates_a_swap {
    () => {
        #[cfg(not(test))] //~
        pub fn generated() {}
        #[cfg(test)]
        mod generated_tests {}
    };
}

extern "C" {
    #[cfg(not(test))] //~
    pub fn abs(value: i32) -> i32;
}

pub fn block_item() {
    #[cfg(not(test))] //~
    use std::fmt as _;
}

macro_rules! generates_a_module_swap {
    () => {
        #[cfg_attr(test, path = "fake.rs")] //~
        pub mod hidden;
    };
}

some_items! {
    #![cfg(not(test))] //~
}

cfg_if::cfg_if! {
    if #[cfg(test)] { //~
        pub fn chosen() {}
    } else {
        pub fn chosen() {}
    }
}
"#;

#[test]
fn test_branches_in_production_code_are_reported_at_their_line() {
    assert_marked_lines(TEST_BRANCH_FORMS, TEST_BRANCH);
}

#[test]
fn the_testing_guide_fake_variant_example_passes() {
    let guide = include_str!("../../../../docs/rules/testing.md");
    let example = guide
        .split("```rust\n")
        .filter_map(|rest| rest.split("```").next())
        .find(|block| block.contains("enum Mailer"))
        .expect("the fake mailer example in the testing guide");
    assert!(example.contains("#[cfg(test)]\n    Fake("), "{example}");

    let dir = crate_with(example);
    let report = check_stage_one(dir.path());

    assert_eq!(
        new_rule_findings(&report),
        Vec::<String>::new(),
        "{report:#}"
    );
}

/// Every way production code may mention `test`, plus test code that breaks all three rules.
const ALLOWED_FORMS: &str = r#"#[cfg(test)]
use std::fmt as _;

#[cfg(test)]
mod helpers;

#[cfg(any(test, feature = "testing"))]
pub mod support;

#[cfg(all(test, unix))]
pub fn only_in_unix_tests() {}

// A predicate that holds with and without `test` gates nothing.
#[cfg_attr(not(test), cfg(not(test)))]
pub fn in_every_build() {}

#[cfg_attr(test, cfg(test))]
pub fn also_in_every_build() {}

// These are in every test build, so nothing is swapped out of tests.
#[cfg(any(test, all(not(test), feature = "x")))]
pub fn with_the_feature() {}

#[cfg(all(test, not(test)))]
pub fn in_no_build() {}

pub fn statement_in_every_build() {
    #[cfg_attr(not(test), cfg(not(test)))]
    std::hint::black_box(1_u8);
    #[cfg_attr(test, cfg(any(test, feature = "x")))]
    std::hint::black_box(2_u8);
}

#[cfg_attr(not(test), expect(dead_code, reason = "used by tests"))]
pub fn kept() {}

#[cfg_attr(test, derive(Default))]
pub struct Settings {
    #[cfg(feature = "test")]
    pub verbose: u8,
    pub quiet: u8,
}

#[cfg_attr(not(test), path = "real.rs")]
pub mod transport;

#[cfg_attr(test, allow(unused, reason = "probe"))]
pub fn annotated() {}

pub enum Sink {
    Real,
    #[cfg(test)]
    Fake(u8),
    #[cfg(any(test, feature = "testing"))]
    Scripted { step: u8 },
}

impl Sink {
    #[cfg(test)]
    pub fn fake() -> Self {
        Self::Fake(0)
    }

    pub fn write(&self) -> u8 {
        match self {
            Self::Real => 1,
            #[cfg(test)]
            Self::Fake(value) => *value,
            #[cfg(any(test, feature = "testing"))]
            Self::Scripted { step } => *step,
        }
    }
}

pub fn platform() -> bool {
    cfg!(target_os = "linux") || cfg!(feature = "test")
}

#[cfg(test)]
mod tests {
    #[test]
    fn discards_and_branches_freely() {
        let _ = std::fs::read("a").ok();
        drop(std::fs::read("b").ok());
        _ = cfg!(test);
        #[cfg(not(test))]
        let unused = 1;
    }
}

#[test]
fn outside_a_test_module() {
    let _ = cfg!(test);
}
"#;

#[test]
fn test_only_items_variants_and_their_arms_are_allowed() {
    let dir = crate_with(ALLOWED_FORMS);
    let report = check_stage_one(dir.path());

    assert_eq!(
        new_rule_findings(&report),
        Vec::<String>::new(),
        "{report:#}"
    );
}

#[test]
fn a_test_gated_arm_must_belong_to_a_test_only_variant() {
    assert_marked_lines(
        r"pub enum Mode {
    Live,
    Still,
    #[cfg(test)]
    Fake,
}

pub fn speed(mode: &Mode, ready: bool) -> u8 {
    match mode {
        #[cfg(test)] //~
        Mode::Live => 0,
        #[cfg(test)] //~
        Mode::Live | Mode::Fake => 0,
        #[cfg(test)] //~
        Some(Mode::Live | Mode::Fake) => 0,
        #[cfg(test)]
        Some(Mode::Fake) => 0,
        #[cfg(test)] //~
        _ if ready => 2,
        #[cfg(not(test))] //~
        Mode::Still => 3,
        #[cfg(test)]
        Mode::Fake if ready => 4,
        #[cfg(test)]
        &Mode::Fake => 5,
        _other => 1,
    }
}
",
        TEST_BRANCH,
    );
}

#[test]
fn a_fake_variant_declared_in_another_file_keeps_its_arm() {
    let dir = crate_with(
        r"mod sink;

pub use sink::Sink;

pub fn write(sink: &Sink) -> u8 {
    match sink {
        Sink::Real => 1,
        #[cfg(test)]
        Sink::Fake => 0,
    }
}
",
    );
    write_file(
        dir.path(),
        "src/sink.rs",
        "pub enum Sink {\n    Real,\n    #[cfg(test)]\n    Fake,\n}\n",
    );
    let report = check_stage_one(dir.path());

    assert_eq!(
        new_rule_findings(&report),
        Vec::<String>::new(),
        "{report:#}"
    );
}

#[test]
fn test_trees_and_exempt_crates_give_no_findings() {
    let dir = TempDir::new().expect("create temp dir");
    let root = dir.path();
    write_file(
        root,
        "Cargo.toml",
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\n\n[workspace.metadata.rust-style-guide]\nexempt-crates = [{ name = \"legacy\", reason = \"not migrated\" }]\n",
    );
    for name in ["active", "legacy"] {
        write_file(
            root,
            &format!("crates/{name}/Cargo.toml"),
            &format!(
                "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n"
            ),
        );
        write_file(root, &format!("crates/{name}/src/lib.rs"), "");
    }
    let init = run_rsg(root, &["init"]);
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    // A file of the exempt crate that the active crate also compiles.
    write_file(
        root,
        "crates/active/src/lib.rs",
        "#[path = \"../../legacy/src/shared.rs\"]\nmod shared;\n",
    );
    let breaks_all_three =
        "pub fn run() {\n    let _ = std::fs::read(\"a\").ok();\n    let _ = cfg!(test);\n}\n";
    write_file(root, "crates/legacy/src/lib.rs", "mod shared;\n");
    write_file(root, "crates/legacy/src/shared.rs", breaks_all_three);
    write_file(
        root,
        "crates/active/tests/integration/main.rs",
        breaks_all_three,
    );
    write_file(root, "crates/active/benches/speed.rs", breaks_all_three);
    write_file(root, "crates/active/examples/demo.rs", breaks_all_three);
    let report = check_stage_one(root);

    assert_eq!(
        new_rule_findings(&report),
        Vec::<String>::new(),
        "{report:#}"
    );
}
