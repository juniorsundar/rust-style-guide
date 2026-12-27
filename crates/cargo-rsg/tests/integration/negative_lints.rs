//! Parallel 100% offline std-only compiler-backed negative tests for Universal Core, `library`, and `async` deny lints.

use std::fs;
use std::process::Command;

use tempfile::TempDir;

use crate::support::{run_rsg, write_file};

fn setup_crate(profiles: &[&str], extra_manifest: &str, lib_body: &str) -> TempDir {
    let dir = TempDir::new().expect("tempdir");
    let manifest = format!(
        "[package]\nname = \"neg-fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n{extra_manifest}\n"
    );
    write_file(dir.path(), "Cargo.toml", &manifest);
    write_file(dir.path(), "src/lib.rs", "//! Negative fixture.\n");

    let mut init_args = vec!["init"];
    for profile in profiles {
        init_args.push("--profile");
        init_args.push(profile);
    }
    let init = run_rsg(dir.path(), &init_args);
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    let existing = fs::read_to_string(dir.path().join("src/lib.rs")).expect("read lib.rs");
    write_file(
        dir.path(),
        "src/lib.rs",
        &format!("{existing}\n{lib_body}\n"),
    );
    dir
}

fn assert_clippy_rejects(profiles: &[&str], extra_manifest: &str, lib_body: &str, expected: &str) {
    let dir = setup_crate(profiles, extra_manifest, lib_body);
    let output = Command::new("cargo")
        .args(["clippy", "--all-targets", "--", "-D", "warnings"])
        .current_dir(dir.path())
        .output()
        .expect("run cargo clippy");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "expected clippy to reject `{expected}`, but it passed"
    );
    let hyphenated = expected.replace('_', "-");
    assert!(
        stderr.contains(expected) || stderr.contains(&hyphenated),
        "expected clippy stderr to mention `{expected}`, got:\n{stderr}"
    );
}

#[test]
fn core_panics_silent_errors_and_slicing_rejected() {
    let cases = [
        (
            "unwrap_used",
            "pub fn f(x: Option<u32>) -> u32 { x.unwrap() }",
        ),
        (
            "expect_used",
            "pub fn f(x: Option<u32>) -> u32 { x.expect(\"present\") }",
        ),
        ("panic", "pub fn f() { panic!(\"boom\"); }"),
        ("todo", "pub fn f() { todo!(); }"),
        ("unimplemented", "pub fn f() { unimplemented!(); }"),
        ("unreachable", "pub fn f() { unreachable!(); }"),
        ("dbg_macro", "pub fn f(x: u32) -> u32 { dbg!(x) }"),
        (
            "get_unwrap",
            "pub fn f(xs: &[u32]) -> u32 { *xs.get(0).unwrap() }",
        ),
        (
            "unused_result_ok",
            "pub fn f() { Result::<u32, ()>::Ok(1).ok(); }",
        ),
        ("string_slice", "pub fn f(s: &str) -> &str { &s[0..1] }"),
        ("mem_forget", "pub fn f(s: String) { std::mem::forget(s); }"),
    ];

    for (expected, body) in cases {
        assert_clippy_rejects(&[], "", body, expected);
    }

    // Clippy accepts `let _ =` on a `Result`. `ast.undocumented-discard` asks for a comment.
    let allowed = setup_crate(&[], "", "pub fn f() { let _ = Result::<(), ()>::Ok(()); }");
    let output = Command::new("cargo")
        .args(["clippy", "--all-targets", "--", "-D", "warnings"])
        .current_dir(allowed.path())
        .output()
        .expect("run cargo clippy");
    assert!(
        output.status.success(),
        "expected `let _ = Result` to pass under Universal Core:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn core_unsafe_suppressions_and_imports_rejected() {
    let cases = [
        ("unsafe_code", "pub fn f() { unsafe {} }"),
        (
            "undocumented_unsafe_blocks",
            "#[expect(unsafe_code, reason = \"test\")]\npub fn f(p: *const u8) -> u8 { unsafe { *p } }",
        ),
        (
            "multiple_unsafe_ops_per_block",
            "#[expect(unsafe_code, reason = \"test\")]\npub fn f(a: *const u8, b: *const u8) -> u8 {\n    // SAFETY: test fixture\n    unsafe { *a + *b }\n}",
        ),
        (
            "allow_attributes",
            "#[allow(dead_code, reason = \"test\")]\nfn dead() {}",
        ),
        (
            "allow_attributes_without_reason",
            "#[allow(dead_code)]\nfn dead() {}",
        ),
        (
            "unfulfilled_lint_expectations",
            "#[expect(dead_code, reason = \"unused\")]\npub fn live() {}",
        ),
        (
            "ignore_without_reason",
            "#[cfg(test)]\nmod t {\n    #[test]\n    #[ignore]\n    fn skipped() {}\n}",
        ),
        (
            "wildcard_imports",
            "use std::fmt::*;\npub fn f() -> Result { Ok(()) }",
        ),
    ];

    for (expected, body) in cases {
        assert_clippy_rejects(&[], "", body, expected);
    }
}

#[test]
fn core_async_concurrency_manifest_and_rustdoc_rejected() {
    assert_clippy_rejects(
        &[],
        "",
        "pub async fn f(m: &std::sync::Mutex<u32>) {\n    if let Ok(_g) = m.lock() {\n        async {}.await;\n    }\n}",
        "await_holding_lock",
    );
    assert_clippy_rejects(
        &[],
        "",
        "pub async fn f(c: &std::cell::RefCell<u32>) {\n    let _r = c.borrow();\n    async {}.await;\n}",
        "await_holding_refcell_ref",
    );
    assert_clippy_rejects(
        &[],
        "\n[features]\nno-fast = []\n",
        "pub fn f() {}",
        "negative_feature_names",
    );

    // Rustdoc broken_intra_doc_links.
    let tmp = setup_crate(&[], "", "/// See [`DoesNotExist`].\npub fn f() {}");
    let doc_out = Command::new("cargo")
        .args(["doc", "--no-deps", "--document-private-items"])
        .env("RUSTDOCFLAGS", "-D warnings")
        .current_dir(tmp.path())
        .output()
        .expect("run cargo doc");
    let stderr = String::from_utf8_lossy(&doc_out.stderr);
    assert!(!doc_out.status.success(), "expected cargo doc to fail");
    assert!(
        stderr.contains("broken_intra_doc_links") || stderr.contains("broken-intra-doc-links"),
        "expected broken_intra_doc_links in stderr:\n{stderr}"
    );
}

#[test]
fn library_profile_deny_lints_rejected() {
    let cases = [
        ("missing_docs", "pub fn undocumented() {}"),
        (
            "missing_debug_implementations",
            "/// Undebuggable type.\npub struct Secret(u8);",
        ),
        (
            "unreachable_pub",
            "mod inner {\n    /// Unreachable pub.\n    pub fn hidden() {}\n}\n/// Caller.\npub fn call() { inner::hidden(); }",
        ),
        (
            "print_stdout",
            "/// Prints to stdout.\npub fn speak() { println!(\"hi\"); }",
        ),
        (
            "print_stderr",
            "/// Prints to stderr.\npub fn warn_user() { eprintln!(\"hi\"); }",
        ),
        (
            "exit",
            "/// Exits process.\npub fn bail() { std::process::exit(1); }",
        ),
    ];

    for (expected, body) in cases {
        assert_clippy_rejects(&["library"], "", body, expected);
    }
}

#[test]
fn async_profile_deny_lints_and_allow_invalid_clippy_parse() {
    // 1. large_futures
    assert_clippy_rejects(
        &["async"],
        "",
        "async fn big() -> u8 {\n    let buf = [0u8; 20_000];\n    async {}.await;\n    buf[0]\n}\npub async fn run() -> u8 { big().await }",
        "large_futures",
    );

    // 2. Blocking std calls and unbounded std::sync::mpsc::channel
    assert_clippy_rejects(
        &["async"],
        "",
        "pub fn block() { std::thread::sleep(std::time::Duration::from_millis(1)); }",
        "disallowed_methods",
    );
    assert_clippy_rejects(
        &["async"],
        "",
        "pub fn block_fs() -> std::io::Result<String> { std::fs::read_to_string(\"a\") }",
        "disallowed_methods",
    );
    assert_clippy_rejects(
        &["async"],
        "",
        "pub fn unbounded() { let (_tx, _rx) = std::sync::mpsc::channel::<u8>(); }",
        "disallowed_methods",
    );

    // 3. Runtime-specific allow-invalid = true entries verified at config-generation and Clippy-parse level.
    let clean = setup_crate(
        &["async"],
        "",
        "pub async fn ok() -> u32 { async { 1 }.await }",
    );
    let clippy_toml =
        fs::read_to_string(clean.path().join("clippy.toml")).expect("read clippy.toml");
    for runtime_path in [
        "tokio::sync::mpsc::unbounded_channel",
        "futures::channel::mpsc::unbounded",
        "async_channel::unbounded",
    ] {
        assert!(
            clippy_toml.contains(runtime_path),
            "clippy.toml missing `{runtime_path}`"
        );
    }
    assert!(clippy_toml.contains("allow-invalid = true"));

    let output = Command::new("cargo")
        .args(["clippy", "--all-targets", "--", "-D", "warnings"])
        .current_dir(clean.path())
        .output()
        .expect("run cargo clippy on clean async crate");
    assert!(
        output.status.success(),
        "expected Clippy to parse allow-invalid = true entries offline without external crates:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
