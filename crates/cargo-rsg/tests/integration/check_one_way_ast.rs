//! Offline integration tests for the AST restrictions on types and parameters:
//! `ast.no-dyn-trait`, `ast.no-string-error`, `ast.no-bool-param`, and `ast.no-impl-into-path`.

use std::path::Path;

use serde_json::Value;
use tempfile::TempDir;

use crate::support::{check_json, run_rsg, write_file};

fn diags_for_rule<'a>(json: &'a Value, rule: &str) -> Vec<&'a Value> {
    json["diagnostics"]
        .as_array()
        .expect("diagnostics array")
        .iter()
        .filter(|diag| diag["rule"] == rule)
        .collect()
}

fn init_single_lib(dir: &Path, name: &str) {
    write_file(
        dir,
        "Cargo.toml",
        &format!(
            "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n"
        ),
    );
    write_file(dir, "src/lib.rs", "pub fn ok() {}\n");
    let init = run_rsg(dir, &["init"]);
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );
}

fn seed_dyn_trait_workspace(root: &Path) {
    write_file(
        root,
        "Cargo.toml",
        r#"[workspace]
resolver = "3"
members = [
    "crates/internal-lib",
    "crates/bin-only",
    "crates/published-lib",
    "crates/registry-lib",
    "crates/exempt-lib",
]

[workspace.package]
version = "0.1.0"
edition = "2024"

[workspace.metadata.rust-style-guide]
exempt-crates = [{ name = "exempt-lib", reason = "legacy crate" }]
allow-dyn-trait = [
    { path = "crates/internal-lib/src/bridge.rs", reason = "external plugin boundary" },
    { path = "./crates/internal-lib/src/plugins/", reason = "plugin directory boundary" },
]
"#,
    );

    seed_internal_dyn_crate(root);

    write_file(
        root,
        "crates/bin-only/Cargo.toml",
        "[package]\nname = \"bin-only\"\nversion.workspace = true\nedition.workspace = true\npublish = true\n",
    );
    write_file(
        root,
        "crates/bin-only/src/main.rs",
        "trait Runner {}\nfn take(_r: &dyn Runner) {}\nfn main() {}\n",
    );

    write_file(
        root,
        "crates/published-lib/Cargo.toml",
        "[package]\nname = \"published-lib\"\nversion.workspace = true\nedition.workspace = true\npublish = true\n",
    );
    write_file(
        root,
        "crates/published-lib/src/lib.rs",
        "pub trait PublicExt {}\npub fn accept(_x: &dyn PublicExt) {}\n",
    );

    write_file(
        root,
        "crates/registry-lib/Cargo.toml",
        "[package]\nname = \"registry-lib\"\nversion.workspace = true\nedition.workspace = true\npublish = [\"internal-reg\"]\n",
    );
    write_file(
        root,
        "crates/registry-lib/src/lib.rs",
        "pub trait RegistryExt {}\npub fn accept(_x: &dyn RegistryExt) {}\n",
    );

    write_file(
        root,
        "crates/exempt-lib/Cargo.toml",
        "[package]\nname = \"exempt-lib\"\nversion.workspace = true\nedition.workspace = true\npublish = false\n",
    );
    write_file(
        root,
        "crates/exempt-lib/src/lib.rs",
        "use std::path::PathBuf;\npub trait Legacy {}\npub fn legacy_all(_a: &dyn Legacy, _flag: bool, _p: impl Into<PathBuf>) -> Result<(), String> {\n    Ok(())\n}\n",
    );
}

fn seed_internal_dyn_crate(root: &Path) {
    write_file(
        root,
        "crates/internal-lib/Cargo.toml",
        "[package]\nname = \"internal-lib\"\nversion.workspace = true\nedition.workspace = true\npublish = false\n",
    );
    write_file(
        root,
        "crates/internal-lib/src/lib.rs",
        "pub mod allowed;\npub mod bad;\npub mod bridge;\npub mod plugins;\n",
    );
    write_file(root, "crates/internal-lib/src/plugins.rs", "pub mod ext;\n");
    write_file(
        root,
        "crates/internal-lib/src/plugins/ext.rs",
        "pub trait PluginExt {}\npub fn load(_p: Box<dyn PluginExt>) {}\n",
    );
    seed_internal_dyn_allowed_rs(root);
    write_file(
        root,
        "crates/internal-lib/src/bad.rs",
        r"pub trait Service {}
pub trait FakeErr {}
use self::FakeErr as Error;

pub fn direct(_svc: &dyn Service) {}
pub fn boxed(_svc: Box<dyn Service + Send + Sync>) {}
pub fn raw_ident(_svc: &dyn r#Service) {}
pub fn unaliased_fn(_cb: &dyn Fn()) {}
pub fn auto_only(_x: &dyn Send) {}
pub fn shadowed_error(_e: &dyn Error) {}
pub type BadAlias = Box<dyn Service>;
pub type NestedBad = Box<dyn Fn(Box<dyn Service>)>;
pub fn where_clause<T>()
where
    T: AsRef<dyn Service>,
{
}

pub mod local_shadow {
    pub trait Error {}
    pub trait Future {}
    pub fn local_err(_e: &dyn Error) {}
    pub fn local_fut(_f: &dyn Future) {}
}

pub mod local_mod_shadow {
    pub mod error {
        pub trait Error {}
    }
    pub fn mod_err(_e: &dyn error::Error) {}
}
pub mod shadow_future { pub mod future { pub trait Future {} } pub fn f(_e: &dyn future::Future) {} }
pub mod shadow_ops { pub mod ops { pub trait Fn {} } pub type T = Box<dyn ops::Fn>; }
pub mod shadow_std { pub mod std { pub mod error { pub trait Error {} } } pub fn f(_e: &dyn std::error::Error) {} }
pub mod shadow_core { pub mod core { pub mod future { pub trait Future {} } } pub fn f(_e: &dyn core::future::Future) {} }
",
    );
    write_file(
        root,
        "crates/internal-lib/src/bridge.rs",
        "pub trait Plugin {}\npub fn register(_p: Box<dyn Plugin>) {}\n",
    );
    write_file(
        root,
        "crates/internal-lib/tests/integration/main.rs",
        "#![cfg(test)]\ntrait TestSvc {}\n#[test]\nfn test_tree_allows_dyn() { let _: Option<&dyn TestSvc> = None; }\n",
    );
}

fn seed_internal_dyn_allowed_rs(root: &Path) {
    write_file(
        root,
        "crates/internal-lib/src/allowed.rs",
        r"use std::error::Error;
use std::future::Future;
use std::pin::Pin;

pub trait Service {}
pub trait HasCallback {
    type Callback;
    #[cfg(test)]
    fn test_trait_item(&self, _svc: &dyn Service);
}

pub struct Holder {
    #[cfg(test)]
    pub fake: Option<Box<dyn Service>>,
}

impl HasCallback for Holder {
    type Callback = Box<dyn Fn(u32) + Send>;

    #[cfg(test)]
    fn test_trait_item(&self, _svc: &dyn Service) {}
}

impl Holder {
    #[cfg(test)]
    pub const TEST_ONLY: Option<&'static dyn Service> = None;
}

pub type Callback = Box<dyn Fn(u32) -> bool + Send + Sync>;
pub type MutCallback = Box<dyn std::ops::FnMut()>;
pub type OnceCallback = Box<dyn core::ops::FnOnce() + Send>;

pub fn err_short() -> Option<Box<dyn Error + Send + Sync + 'static>> { None }
pub fn err_std() -> Option<Box<dyn std::error::Error>> { None }
pub fn err_core() -> Option<Box<dyn core::error::Error + Send>> { None }
pub fn fut_pin() -> Option<Pin<Box<dyn Future<Output = ()> + Send>>> { None }
pub fn fut_core() -> Option<Pin<Box<dyn core::future::Future<Output = ()>>>> { None }

pub enum Transport {
    Real,
    #[cfg(test)]
    Fake(Box<dyn Service>),
}

pub fn cfg_test_stmt_and_arm(flag: bool) {
    #[cfg(test)]
    let _local: Option<&dyn Service> = None;
    match flag {
        true => {}
        #[cfg(test)]
        false => {
            let _arm: Option<&dyn Service> = None;
        }
        #[cfg(not(test))]
        false => {}
    }
}

pub fn macro_mention() -> &'static str { stringify!(dyn Service) }

pub mod own_error_module {
    pub mod error {}
    pub fn absolute(_e: &dyn ::core::error::Error) {}
    pub fn qualified(_e: &dyn std::error::Error) {}
}

#[cfg(test)]
mod tests {
    use super::Service;
    fn test_only(_svc: &dyn Service) {}
}
",
    );
}

#[test]
fn no_dyn_trait_enforces_scope_builtin_exceptions_bypasses_and_audited_metadata() {
    let tmp = TempDir::new().expect("tempdir");
    seed_dyn_trait_workspace(tmp.path());

    let init = run_rsg(tmp.path(), &["init"]);
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    let (passed, json) = check_json(tmp.path(), &["--quick", "--fail-fast"]);
    assert!(!passed, "expected ast.no-dyn-trait failures");

    let dyn_diags = diags_for_rule(&json, "ast.no-dyn-trait");
    let bad_lines: Vec<u64> = dyn_diags
        .iter()
        .filter(|d| d["path"] == "crates/internal-lib/src/bad.rs")
        .filter_map(|d| d["line"].as_u64())
        .collect();
    assert_eq!(
        bad_lines,
        vec![5, 6, 7, 8, 9, 10, 11, 12, 15, 22, 23, 30, 32, 33, 34, 35],
        "expected every dyn violation in bad.rs to be reported, got:\n{json}"
    );

    let bin_diags: Vec<&Value> = dyn_diags
        .iter()
        .copied()
        .filter(|d| d["path"] == "crates/bin-only/src/main.rs")
        .collect();
    assert_eq!(
        bin_diags.len(),
        1,
        "expected bin-only dyn violation, got:\n{json}"
    );

    // `allowed.rs` gates code on `test` on purpose, which `ast.no-test-branch` reports.
    for diag in json["diagnostics"]
        .as_array()
        .expect("diagnostics array")
        .iter()
        .filter(|diag| {
            diag["rule"] != "ast.no-test-branch"
                || diag["path"] != "crates/internal-lib/src/allowed.rs"
        })
    {
        let path = diag["path"].as_str().unwrap_or("");
        assert!(
            path == "crates/internal-lib/src/bad.rs" || path == "crates/bin-only/src/main.rs",
            "unexpected diagnostic on {path}: {diag}"
        );
    }

    let allow_entries = json["allow_dyn_trait"]
        .as_array()
        .expect("allow_dyn_trait present in JSON");
    assert_eq!(allow_entries.len(), 2);
    assert_eq!(
        allow_entries[0]["path"],
        "./crates/internal-lib/src/plugins/"
    );
    assert_eq!(
        allow_entries[1]["path"],
        "crates/internal-lib/src/bridge.rs"
    );
    assert_eq!(allow_entries[1]["reason"], "external plugin boundary");

    let human = run_rsg(tmp.path(), &["check", "--quick", "--fail-fast"]);
    let human_stdout = String::from_utf8_lossy(&human.stdout);
    assert!(
        human_stdout.contains("allow-dyn-trait exceptions (2):")
            && human_stdout.contains("crates/internal-lib/src/bridge.rs: external plugin boundary"),
        "expected human report to print allow-dyn-trait entries:\n{human_stdout}"
    );
}

#[test]
fn allow_dyn_trait_metadata_rejects_empty_root_parent_and_missing_reason() {
    let tmp = TempDir::new().expect("tempdir");
    write_file(
        tmp.path(),
        "Cargo.toml",
        r#"[package]
name = "bad_allow_dyn"
version = "0.1.0"
edition = "2024"
publish = false

[package.metadata.rust-style-guide]
allow-dyn-trait = [
    { path = ".", reason = "too broad" },
    { path = "../escape.rs", reason = "escapes root" },
    { path = "src/lib.rs", reason = "   " },
    { path = "", reason = "names nothing" },
    { path = "/tmp/elsewhere.rs", reason = "absolute" },
]
"#,
    );
    write_file(tmp.path(), "src/lib.rs", "pub fn ok() {}\n");
    let init = run_rsg(tmp.path(), &["init"]);
    assert!(init.status.success());

    let (passed, json) = check_json(tmp.path(), &["--quick", "--fail-fast"]);
    assert!(!passed, "expected invalid allow-dyn-trait to fail");
    let invalid = diags_for_rule(&json, "config.allow-dyn-trait-invalid");
    assert_eq!(
        invalid.len(),
        5,
        "expected 5 config.allow-dyn-trait-invalid diagnostics:\n{json}"
    );
}

#[test]
fn no_string_error_rejects_production_bypasses_and_ignores_exempt_contexts() {
    let tmp = TempDir::new().expect("tempdir");
    init_single_lib(tmp.path(), "string_err_demo");

    write_file(
        tmp.path(),
        "src/lib.rs",
        r"use std::future::Future;
use std::result::Result as Res;
use std::string::String as Str;

pub struct MyErr;
pub type MyResult<T> = std::result::Result<T, MyErr>;
type ErrMsg = String;
type StrRes<T> = Result<T, String>;

pub fn a() -> Result<(), String> { Ok(()) }
pub fn b() -> std::result::Result<u32, std::string::String> { Ok(1) }
pub fn c() -> ::core::result::Result<u32, ::alloc::string::String> { Ok(1) }
pub fn d() -> Result<u32, (String)> { Ok(1) }
pub fn e() -> Option<Result<u32, String>> { None }
pub fn f() -> impl Future<Output = Result<u32, String>> { async { Ok(1) } }
pub fn g() -> Res<(), Str> { Ok(()) }
pub fn h() -> Result<(), ErrMsg> { Ok(()) }
pub fn i() -> StrRes<u32> { Ok(1) }
pub fn j() -> r#Result<(), r#String> { Ok(()) }

pub struct Service;
impl Service {
    pub fn inherent(&self) -> Result<(), String> { Ok(()) }
}

pub trait External {
    fn trait_decl(&self) -> Result<(), String>;
}

impl External for Service {
    fn trait_decl(&self) -> Result<(), String> { Ok(()) }
}

// Allowed positive cases:
pub fn ok_string_val() -> Result<String, MyErr> { Ok(String::new()) }
pub fn ok_custom_result() -> MyResult<String> { Ok(String::new()) }

#[cfg(test)]
fn cfg_test_fn() -> Result<(), String> { Ok(()) }

#[cfg(test)]
mod tests {
    fn helper() -> Result<(), String> { Ok(()) }
}
pub fn k() -> crate::Result<(), String> { Ok(()) }
pub mod shadow { pub mod result {} pub fn m() -> result::Result<(), String> { Ok(()) } }
pub fn io_ok() -> std::io::Result<String> { Ok(String::new()) }
",
    );
    write_file(
        tmp.path(),
        "tests/integration/main.rs",
        "#![cfg(test)]\nfn helper() -> Result<(), String> { Ok(()) }\n#[test]\nfn it_works() { assert!(helper().is_ok()); }\n",
    );

    let (passed, json) = check_json(tmp.path(), &["--quick", "--fail-fast"]);
    assert!(!passed, "expected ast.no-string-error failures");
    let lines: Vec<u64> = diags_for_rule(&json, "ast.no-string-error")
        .iter()
        .filter_map(|d| d["line"].as_u64())
        .collect();
    assert_eq!(
        lines,
        vec![10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 23, 27, 45, 46],
        "unexpected ast.no-string-error lines:\n{json}"
    );
}

#[test]
fn no_bool_param_rejects_multi_arg_bypasses_and_allows_single_arg_and_trait_impl() {
    let tmp = TempDir::new().expect("tempdir");
    init_single_lib(tmp.path(), "bool_param_demo");

    write_file(
        tmp.path(),
        "src/lib.rs",
        r"type Flag = bool;

pub fn two_args(_x: u32, _flag: bool) {}
pub fn two_bools(_a: bool, _b: bool) {}
pub fn ref_bool(_x: u32, _flag: &bool) {}
pub fn paren_bool(_x: u32, _flag: (bool)) {}
pub fn qualified_bool(_x: u32, _flag: core::primitive::bool) {}
pub fn raw_bool(_x: u32, _flag: r#bool) {}
pub fn aliased_bool(_x: u32, _flag: Flag) {}

pub struct Switch;
impl Switch {
    pub fn multi_method(&self, _x: u32, _flag: bool) {}
    pub fn set_enabled(&mut self, _enabled: bool) {}
}

pub trait Toggle {
    fn set_both(&self, _x: u32, _flag: bool);
}

impl Toggle for Switch {
    fn set_both(&self, _x: u32, _flag: bool) {}
}

// Allowed positive cases:
pub fn single_arg(_flag: bool) {}
pub fn opt_bool(_x: u32, _flag: Option<bool>) {}
pub fn vec_bool(_x: u32, _flags: Vec<bool>) {}

#[cfg(test)]
fn cfg_test_helper(_x: u32, _flag: bool) {}

#[cfg(test)]
mod tests {
    fn mod_helper(_x: u32, _flag: bool) {}
}
",
    );
    write_file(
        tmp.path(),
        "tests/integration/main.rs",
        "#![cfg(test)]\nfn helper(_x: u32, _flag: bool) {}\n#[test]\nfn it_works() { helper(1, true); }\n",
    );
    for target in ["benches/run.rs", "examples/demo.rs"] {
        write_file(
            tmp.path(),
            target,
            "fn helper(_x: u32, _flag: bool) {}\nfn main() { helper(1, true); }\n",
        );
    }

    let (passed, json) = check_json(tmp.path(), &["--quick", "--fail-fast"]);
    assert!(!passed, "expected ast.no-bool-param failures");
    let lines: Vec<u64> = diags_for_rule(&json, "ast.no-bool-param")
        .iter()
        .filter_map(|d| d["line"].as_u64())
        .collect();
    assert_eq!(
        lines,
        vec![3, 4, 4, 5, 6, 7, 8, 9, 13, 18],
        "unexpected ast.no-bool-param lines:\n{json}"
    );
}

#[test]
fn no_impl_into_path_rejects_bypasses_and_allows_into_string_and_path() {
    let tmp = TempDir::new().expect("tempdir");
    init_single_lib(tmp.path(), "into_path_demo");

    write_file(
        tmp.path(),
        "src/lib.rs",
        r"use std::path::{Path, PathBuf};
use std::path::PathBuf as Pb;

type MyPath = PathBuf;

pub fn a(_p: impl Into<PathBuf>) {}
pub fn b(_p: impl std::convert::Into<std::path::PathBuf>) {}
pub fn c(_p: impl core::convert::Into<std::path::PathBuf> + Send) {}
pub fn d(_p: Option<impl Into<PathBuf>>) {}
pub fn e<P: Into<PathBuf>>(_p: P) {}
pub fn f<P>(_p: P) where P: Into<PathBuf> {}
pub fn g(_p: impl Into<Pb>) {}
pub fn h(_p: impl Into<MyPath>) {}
pub fn i(_p: impl r#Into<r#PathBuf>) {}

pub struct Loader<P>(std::marker::PhantomData<P>);
impl<P: Into<PathBuf>> Loader<P> {
    pub fn from_path(_p: P) {}
}

pub trait PathConsumer {
    fn consume(&self, _p: impl Into<PathBuf>);
}

pub struct Consumer;
impl PathConsumer for Consumer {
    fn consume(&self, _p: impl Into<PathBuf>) {}
}

// Allowed positive cases:
pub fn ok_into_string(_s: impl Into<String>) {}
pub fn ok_generic_string<S: Into<String>>(_s: S) {}
pub fn ok_ref_path(_p: &Path) {}
pub fn ok_owned_path(_p: PathBuf) {}
pub fn ok_as_ref_path(_p: impl AsRef<Path>) {}

#[cfg(test)]
fn cfg_test_helper(_p: impl Into<PathBuf>) {}
pub trait Loads<P: Into<PathBuf>> { fn load(&self, p: P); }
pub trait LoadsWhere<P> where P: Into<PathBuf> { fn load(&self, p: P) {} }
pub trait LoadsString<P: Into<String>> { fn load(&self, p: P); }
",
    );
    write_file(
        tmp.path(),
        "tests/integration/main.rs",
        "#![cfg(test)]\nuse std::path::PathBuf;\nfn helper(_p: impl Into<PathBuf>) {}\n#[test]\nfn it_works() { helper(\"x\"); }\n",
    );

    let (passed, json) = check_json(tmp.path(), &["--quick", "--fail-fast"]);
    assert!(!passed, "expected ast.no-impl-into-path failures");
    let lines: Vec<u64> = diags_for_rule(&json, "ast.no-impl-into-path")
        .iter()
        .filter_map(|d| d["line"].as_u64())
        .collect();
    assert_eq!(
        lines,
        vec![6, 7, 8, 9, 10, 11, 12, 13, 14, 18, 22, 39, 40],
        "unexpected ast.no-impl-into-path lines:\n{json}"
    );
}
