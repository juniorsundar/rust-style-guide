//! Offline integration tests for `ast.undocumented-discard`, `ast.no-ok-discard`,
//! and `ast.no-test-branch`.

use std::path::Path;

use serde_json::Value;
use tempfile::TempDir;

use crate::support::{check_json, run_rsg, write_file};

const UNDOCUMENTED: &str = "ast.undocumented-discard";

/// A publish-disabled single crate whose `src/lib.rs` is `source`.
fn crate_with(source: &str) -> TempDir {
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
fn check(dir: &Path) -> Value {
    check_json(dir, &["--quick", "--fail-fast"]).1
}

/// Sorted lines in `src/lib.rs` reported for `rule`.
fn lines_for(report: &Value, rule: &str) -> Vec<u64> {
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
fn assert_marked_lines(marked: &str, rule: &str) {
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
    let report = check(dir.path());
    assert_eq!(
        lines_for(&report, rule),
        expected,
        "{rule} in:\n{source}\n{report:#}"
    );
}

#[test]
fn every_discard_form_without_a_comment_is_reported_at_its_line() {
    assert_marked_lines(
        r"pub fn forms(send: fn() -> u8, pick: Option<u8>) {
    let _ = send(); //~
    let _: u8 = send(); //~
    let (_) = send(); //~
    _ = send(); //~
    (_, _) = (send(), send()); //~
    let (_, _) = (send(), send()); //~
    let [_] = [send()]; //~
    let _ = { send() }; //~
    let _ = send() else { return }; //~
    let closure = || {
        let _ = send(); //~
    };
    let unsafe_free = || _ = send(); //~
    match pick {
        Some(_) => _ = send(), //~
        None => {}
    }
    if let Some(value) = pick {
        let _ = value; //~
    }
    fn nested(send: fn() -> u8) {
        let _ = send(); //~
    }
    let _kept = send();
    let Some(_) = pick else { return };
    let () = ();
    let _: u8;
}
",
        UNDOCUMENTED,
    );
}

#[test]
fn a_comment_above_or_after_the_statement_documents_one_discard() {
    assert_marked_lines(
        r#"pub fn comments(send: fn(u8) -> u8, ready: bool) {
    // The receiver is gone only during shutdown.
    let _ = send(1);
    let _ = send(2); // best effort
    // A comment may open a longer block,
    //
    // which can hold empty lines.
    let _ = send(3);
    /* A block comment works too,

       even across a blank line. */
    let _ = send(4);
    _ = send(5); /* trailing block comment */
    // Above the attribute.
    #[rustfmt::skip]
    let _ = send(6);
    #[rustfmt::skip]
    // Below the attribute.
    let _ = send(7);
    let _ = send(8)
        .wrapping_add(1); // after the last line
    if ready { let _ = send(9); } // only braces between
    match ready {
        // Above the arm.
        true => _ = send(10),
        false => _ = send(11), // after the arm
    }
    // Above the statement that holds it.
    let _closure = || _ = send(12);

    //
    let _ = send(13); //~
    /* */
    let _ = send(14); //~
    // ----------
    let _ = send(15); //~
    // Separated by a blank line.

    let _ = send(16); //~
    let kept = send(17); // about the previous statement
    let _ = send(18); //~
    let _ = "// inside a string"; //~
    let _ = send(19); let _ = send(20); // one comment covers one statement //~
    // One comment covers one statement.
    let _ = send(21); let _ = send(22); //~
    // Not the first statement on its line.
    send(kept); let _ = send(23); //~
    /* before it on the same line */ let _ = send(24); //~
    /// A doc comment documents an item, not this statement.
    let _ = send(30); //~
    let _ = send(25); send(26); // about the other call //~
    match ready {
        // Only the first arm has a comment.
        true => _ = send(27),
        false => _ = send(28), //~
    }
    send(kept); /* begins after code
    and ends on its own line */
    let _ = send(31); //~
    let _glob = "/*";
    // A string holding `/*` does not swallow this comment.
    let _ = send(32);
    // One comment covers one of the two.
    let _pair = (|| _ = send(33), || _ = send(34)); //~
}
"#,
        UNDOCUMENTED,
    );
}

#[test]
fn drop_needs_a_comment_only_when_it_throws_away_a_computed_value() {
    assert_marked_lines(
        r"use std::mem;
use std::mem::drop as discard;

pub struct Holder {
    sender: Option<u8>,
}

pub fn drops(mut holder: Holder, guard: u8, send: fn() -> u8) {
    drop(send()); //~
    std::mem::drop(send()); //~
    core::mem::drop(send()); //~
    mem::drop(send()); //~
    (drop)(send()); //~
    discard(send()); //~
    drop(holder.sender.take()); //~
    drop(vec![guard]); //~
    drop((guard, send())); //~
    drop(send()) //~
}

pub fn closures_and_arms(pick: Option<u8>, send: fn(u8) -> u8) {
    pick.into_iter().for_each(|value| drop(send(value))); //~
    match pick {
        Some(value) => drop(send(value)), //~
        None => {}
    }
    // The reply is irrelevant once the caller has gone.
    drop(send(1));
    drop(send(2)); // same here
}

pub async fn awaited(task: std::future::Ready<u8>) {
    drop(task.await); //~
}

pub fn ends_a_value_early(holder: Holder, guard: u8) {
    drop(guard);
    drop(holder.sender);
    drop((guard, 1));
    let value = holder_drop(guard);
    drop(value);
}

fn holder_drop(guard: u8) -> u8 {
    guard
}
",
        UNDOCUMENTED,
    );
}

#[test]
fn discarding_through_ok_is_rejected_even_with_a_comment() {
    assert_marked_lines(
        r"pub fn oks(send: fn() -> Result<u8, u8>, pick: bool, items: Vec<u8>) {
    // A comment does not make an `.ok()` discard acceptable.
    let _ = send().ok(); //~
    let _: Option<u8> = send().ok(); // nor does this //~
    _ = send().ok(); //~
    let (_) = (send().ok()); //~
    (_, _) = (send().ok(), 1); //~
    let _ = &send().ok(); //~
    let _ = send().r#ok(); //~
    let _ = Result::ok(send()); //~
    let _ = std::result::Result::ok(send()); //~
    let _ = <Result<u8, u8>>::ok(send()); //~
    let _ = send().ok().map(|value| value + 1); //~
    let _ = send().ok().is_some(); //~
    let _ = { send().ok() }; //~
    let _ = unsafe { send().ok() }; //~
    let _ = if pick { send().ok() } else { None }; //~
    let _ = match pick { true => None, false => send().ok() }; //~
    let _ = [send().ok()]; //~
    drop(send().ok()); //~
    std::mem::drop(send().ok()); //~
    match pick {
        true => _ = send().ok(), //~
        false => {}
    }
    // The value is used here, so `.ok()` hides nothing from the reader.
    let _ = items.iter().position(|item| Some(*item) == send().ok());
    // `?` hands the missing value to the caller.
    let _kept = send().ok();
}
",
        "ast.no-ok-discard",
    );
}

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

/// The new rules' findings in `report`, as `rule:line`.
fn findings(report: &Value) -> Vec<String> {
    [UNDOCUMENTED, "ast.no-ok-discard", TEST_BRANCH]
        .into_iter()
        .flat_map(|rule| {
            lines_for(report, rule)
                .into_iter()
                .map(move |line| format!("{rule}:{line}"))
        })
        .collect()
}

#[test]
fn the_testing_guide_fake_variant_example_passes() {
    let guide = include_str!("../../../../docs/rules/testing.md");
    let example = guide
        .split("```rust\n")
        .nth(1)
        .and_then(|rest| rest.split("```").next())
        .expect("first Rust example in the testing guide");
    assert!(example.contains("#[cfg(test)]\n    Fake("), "{example}");

    let dir = crate_with(example);
    let report = check(dir.path());

    assert_eq!(findings(&report), Vec::<String>::new(), "{report:#}");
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
    let report = check(dir.path());

    assert_eq!(findings(&report), Vec::<String>::new(), "{report:#}");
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
        (Mode::Live | Mode::Fake) if ready => 0,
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
    let report = check(dir.path());

    assert_eq!(findings(&report), Vec::<String>::new(), "{report:#}");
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
    let report = check(root);

    assert_eq!(findings(&report), Vec::<String>::new(), "{report:#}");
}

/// `syn` leaves macro arguments unparsed, so `let _` is found among their tokens.
const DISCARDS_IN_MACROS: &str = r"pub fn macros(send: fn() -> Result<u8, u8>) {
    let callbacks = vec![move || {
        let _ = send(); //~
        // The listener may already be gone.
        let _ = send();
        let _ = send(); // nobody waits for this
        let _: Result<u8, u8> = send(); //~
    }];
    select! {
        value = next() => {
            let _ = send(); //~
        }
    }
    matches!(callbacks.len(), 0);
}
";

#[test]
fn let_discards_inside_macro_arguments_follow_the_same_rules() {
    assert_marked_lines(DISCARDS_IN_MACROS, UNDOCUMENTED);

    let dir = crate_with(
        "pub fn run(send: fn() -> Result<u8, u8>) {\n    let _list = vec![|| {\n        // why\n        let _ = send().ok();\n    }];\n}\n",
    );
    let report = check(dir.path());

    assert_eq!(findings(&report), ["ast.no-ok-discard:4"], "{report:#}");
}
