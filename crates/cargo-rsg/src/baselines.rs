//! Canonical baselines compiled directly into `cargo-rsg`.

use serde::Deserialize;
use thiserror::Error;

/// Canonical Universal Core workspace lints (`[workspace.lints]`).
pub const WORKSPACE_LINTS_TOML: &str = include_str!("../baselines/workspace-lints.toml");

/// Canonical Universal Core `clippy.toml`.
pub const CLIPPY_TOML: &str = include_str!("../baselines/clippy.toml");

/// Canonical Edition 2024 `rustfmt.toml`.
pub const RUSTFMT_TOML: &str = include_str!("../baselines/rustfmt.toml");

/// Canonical minimum pinned stable `rust-toolchain.toml`.
pub const RUST_TOOLCHAIN_TOML: &str = include_str!("../baselines/rust-toolchain.toml");

/// Optional starter `deny.toml` scaffolded by `cargo rsg init --with-deny`.
pub const DENY_TOML: &str = include_str!("../baselines/deny.toml");

/// Declarative `library` Domain Profile overlay.
pub const LIBRARY_PROFILE_TOML: &str = include_str!("../baselines/profiles/library.toml");

/// Declarative `async` Domain Profile overlay.
pub const ASYNC_PROFILE_TOML: &str = include_str!("../baselines/profiles/async.toml");

/// Active Domain Profiles supported by this version of `cargo-rsg`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Profile {
    /// Strict public API surface and library hygiene.
    Library,
    /// Executor-agnostic async blocking and backpressure guardrails.
    Async,
}

impl Profile {
    /// Canonical kebab-case identifier used in `Cargo.toml` metadata and CLI flags.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Library => "library",
            Self::Async => "async",
        }
    }

    /// Raw embedded TOML source for this profile overlay.
    pub const fn baseline_toml(self) -> &'static str {
        match self {
            Self::Library => LIBRARY_PROFILE_TOML,
            Self::Async => ASYNC_PROFILE_TOML,
        }
    }

    /// Parse a profile name, rejecting unknown and reserved future profile names.
    pub fn parse(name: &str) -> Result<Self, ProfileError> {
        match name {
            "library" => Ok(Self::Library),
            "async" => Ok(Self::Async),
            "no-std" | "high-assurance" => Err(ProfileError::Reserved {
                name: name.to_owned(),
            }),
            other => Err(ProfileError::Unknown {
                name: other.to_owned(),
            }),
        }
    }
}

/// Errors produced when validating a Domain Profile name.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ProfileError {
    /// Profile slot is reserved for future versions and cannot be activated yet.
    #[error("profile `{name}` is reserved for future use and cannot be enabled yet")]
    Reserved {
        /// Reserved profile name supplied by the user or manifest.
        name: String,
    },
    /// Profile name is not recognized.
    #[error("unknown profile `{name}`. Supported profiles are library and async")]
    Unknown {
        /// Unknown profile name supplied by the user or manifest.
        name: String,
    },
}

/// Errors produced when parsing embedded baseline TOML documents.
#[derive(Debug, Error)]
pub enum BaselineError {
    /// Failed to deserialize an embedded TOML document.
    #[error("failed to parse embedded baseline `{name}`: {source}")]
    Parse {
        /// Logical name of the embedded baseline.
        name: &'static str,
        /// Underlying TOML parse error.
        #[source]
        source: toml::de::Error,
    },
}

/// Target kinds a Domain Profile's crate-root lints apply to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProfileTarget {
    /// Library crate root (`lib.rs` or custom `[lib] path`).
    Lib,
    /// Binary crate root (`main.rs` or custom `[[bin]] path`).
    Bin,
}

/// A single Clippy `disallowed-methods` entry.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct DisallowedMethod {
    /// Fully-qualified path of the disallowed method or function.
    pub path: String,
    /// Human-readable rationale emitted by Clippy.
    pub reason: String,
    /// Allow Clippy to ignore paths from crates not present in the dependency graph.
    #[serde(default)]
    pub allow_invalid: bool,
}

/// Parsed declarative Domain Profile overlay.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct ProfileBaseline {
    /// Canonical profile name.
    pub name: String,
    /// Crate target kinds that receive `crate_root_deny_lints`.
    pub targets: Vec<ProfileTarget>,
    /// Lints emitted as `#![deny(...)]` in managed crate-root profile blocks.
    #[serde(default)]
    pub crate_root_deny_lints: Vec<String>,
    /// Whether crates with Cargo features require feature-matrix compilation checks.
    #[serde(default)]
    pub feature_matrix_check: bool,
    /// Whether publishable crates opt into optional CI `cargo-semver-checks`.
    #[serde(default)]
    pub semver_checks: bool,
    /// Additional Clippy `disallowed-methods` merged into crate-local `clippy.toml`.
    #[serde(default)]
    pub disallowed_methods: Vec<DisallowedMethod>,
}

/// Whether a managed `clippy.toml` carries the `async` profile's disallowed methods.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AsyncClippyMode {
    Excluded,
    Included,
}

/// Parsed Universal Core `clippy.toml` baseline.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors clippy.toml's four independent boolean test-exemption flags"
)]
pub struct ClippyBaseline {
    /// Maximum lines per function before `too_many_lines` fires.
    pub too_many_lines_threshold: u64,
    /// Maximum boolean parameters per function.
    pub max_fn_params_bools: u64,
    /// Disallowed placeholder local variable and field names.
    pub disallowed_names: Vec<String>,
    /// Exempt `unwrap()` in tests.
    pub allow_unwrap_in_tests: bool,
    /// Exempt `expect()` in tests.
    pub allow_expect_in_tests: bool,
    /// Exempt `panic!()` in tests.
    pub allow_panic_in_tests: bool,
    /// Exempt `print!()` / `eprint!()` in tests.
    pub allow_print_in_tests: bool,
}

/// Parsed `rust-toolchain.toml` baseline.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ToolchainBaseline {
    /// Nested `[toolchain]` table.
    pub toolchain: ToolchainSpec,
}

/// Inner `[toolchain]` specification.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ToolchainSpec {
    /// Minimum pinned stable Rust channel (e.g. `"1.100.1"`).
    pub channel: String,
    /// Required rustup components.
    pub components: Vec<String>,
}

/// Parsed `rustfmt.toml` baseline.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RustfmtBaseline {
    /// Rustfmt style edition (`"2024"` or `"2021"`).
    pub style_edition: String,
    /// Line-ending style (`"Unix"`).
    pub newline_style: String,
    /// Prefer field init shorthand.
    pub use_field_init_shorthand: bool,
}

/// Load and parse the embedded Universal Core `clippy.toml` baseline.
pub fn clippy_baseline() -> Result<ClippyBaseline, BaselineError> {
    toml::from_str(CLIPPY_TOML).map_err(|source| BaselineError::Parse {
        name: "clippy.toml",
        source,
    })
}

/// Load and parse the embedded `rust-toolchain.toml` baseline.
pub fn toolchain_baseline() -> Result<ToolchainBaseline, BaselineError> {
    toml::from_str(RUST_TOOLCHAIN_TOML).map_err(|source| BaselineError::Parse {
        name: "rust-toolchain.toml",
        source,
    })
}

/// Load and parse the embedded `rustfmt.toml` baseline.
pub fn rustfmt_baseline() -> Result<RustfmtBaseline, BaselineError> {
    toml::from_str(RUSTFMT_TOML).map_err(|source| BaselineError::Parse {
        name: "rustfmt.toml",
        source,
    })
}

/// Load and parse the embedded workspace lints table as a raw TOML value.
pub fn workspace_lints_table() -> Result<toml::Table, BaselineError> {
    toml::from_str(WORKSPACE_LINTS_TOML).map_err(|source| BaselineError::Parse {
        name: "workspace-lints.toml",
        source,
    })
}

/// Load and parse the embedded starter `deny.toml` as a raw TOML table.
pub fn deny_baseline_table() -> Result<toml::Table, BaselineError> {
    toml::from_str(DENY_TOML).map_err(|source| BaselineError::Parse {
        name: "deny.toml",
        source,
    })
}

/// Load and parse the declarative overlay for an active Domain Profile.
pub fn profile_baseline(profile: Profile) -> Result<ProfileBaseline, BaselineError> {
    toml::from_str(profile.baseline_toml()).map_err(|source| BaselineError::Parse {
        name: profile.as_str(),
        source,
    })
}
