//! Command-line interface for `cargo-rsg` (invoked directly or as `cargo rsg`).

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::check::{CheckOptions, CheckReport, OutputFormat, run_check};
use crate::contract::{ContractOptions, render_contract};
use crate::reconcile::{ChangeKind, InitOptions, ReconcileReport, SyncOptions, run_init, run_sync};

/// Unified Rust style guide guardrail CLI.
#[derive(Debug, Parser)]
#[command(
    name = "cargo-rsg",
    bin_name = "cargo rsg",
    version,
    about = "Check and sync a Rust repository against rust-style-guide"
)]
pub struct Cli {
    /// Subcommand to execute.
    #[command(subcommand)]
    pub command: Command,
}

/// Top-level `cargo rsg` subcommands.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Add the Universal Core configs and metadata to a repository.
    Init(InitArgs),
    /// Update managed configs, profile blocks, and workflow refs to the installed version.
    Sync(SyncArgs),
    /// Run every check for the Universal Core and the active Domain Profiles.
    Check(CheckArgs),
    /// Print the agent contract for this repository's active profiles. Works offline.
    Contract(ContractArgs),
}

/// Arguments for `cargo rsg contract`.
#[derive(Debug, Args)]
pub struct ContractArgs {
    /// Show the profiles of one workspace member only.
    #[arg(short = 'p', long = "package", value_name = "CRATE")]
    pub package: Option<String>,
    /// Show this Domain Profile instead of the detected ones (repeatable: `library`, `async`).
    #[arg(long = "profile", value_name = "PROFILE")]
    pub profiles: Vec<String>,
    /// Show the Universal Core and every Domain Profile, used or not.
    #[arg(long)]
    pub all: bool,
    /// Path to workspace directory or `Cargo.toml` (defaults to current directory).
    #[arg(long, value_name = "PATH")]
    pub manifest_path: Option<PathBuf>,
}

/// Arguments for `cargo rsg init`.
#[derive(Debug, Args)]
pub struct InitArgs {
    /// Domain Profile to enable (repeatable: `library`, `async`).
    #[arg(long = "profile", value_name = "PROFILE")]
    pub profiles: Vec<String>,
    /// Add every existing member to `exempt-crates`, with a placeholder reason, to migrate one at a time.
    #[arg(long)]
    pub ratchet: bool,
    /// Write a starter `deny.toml` if there is none. `sync` never overwrites it.
    #[arg(long)]
    pub with_deny: bool,
    /// Path to workspace directory or `Cargo.toml` (defaults to current directory).
    #[arg(long, value_name = "PATH")]
    pub manifest_path: Option<PathBuf>,
}

/// Arguments for `cargo rsg sync`.
#[derive(Debug, Args)]
pub struct SyncArgs {
    /// Preview planned changes without modifying any files on disk.
    #[arg(long)]
    pub dry_run: bool,
    /// Allow modifying managed files that have uncommitted git changes.
    #[arg(long)]
    pub allow_dirty: bool,
    /// Path to workspace directory or `Cargo.toml` (defaults to current directory).
    #[arg(long, value_name = "PATH")]
    pub manifest_path: Option<PathBuf>,
}

/// Output format flag for `cargo rsg check`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub enum CheckFormatArg {
    /// Human-readable terminal diagnostics.
    #[default]
    Human,
    /// Machine-readable JSON output.
    Json,
}

/// Arguments for `cargo rsg check`.
#[derive(Debug, Args)]
pub struct CheckArgs {
    /// Diagnostic output format (`human` or `json`).
    #[arg(long, value_enum, default_value_t = CheckFormatArg::Human)]
    pub format: CheckFormatArg,
    /// Report which workspace crates changed since this git ref.
    #[arg(long, value_name = "REF")]
    pub diff_base: Option<String>,
    /// Stop at the first failing verification stage.
    #[arg(long)]
    pub fail_fast: bool,
    /// Run stages 1 to 3 and the audit, without `clippy-checks` or feature-matrix passes. Not a final check.
    #[arg(long)]
    pub quick: bool,
    /// Pass `--locked` to Cargo and run cargo-deny, cargo-semver-checks, and cargo-machete where they apply.
    #[arg(long)]
    pub ci: bool,
    /// Path to workspace directory or `Cargo.toml` (defaults to current directory).
    #[arg(long, value_name = "PATH")]
    pub manifest_path: Option<PathBuf>,
}

/// Parse CLI arguments from an iterator, stripping Cargo's injected `"rsg"` subcommand token.
pub fn parse_args<I, T>(args: I) -> Result<Cli, clap::Error>
where
    I: IntoIterator<Item = T>,
    T: Into<OsString>,
{
    let mut normalized: Vec<OsString> = args.into_iter().map(Into::into).collect();
    if normalized.get(1).is_some_and(|arg| arg == "rsg") {
        normalized.remove(1);
    }
    Cli::try_parse_from(normalized)
}

/// Execute the CLI using `std::env::args_os()`.
pub fn run() -> ExitCode {
    let cli = match parse_args(std::env::args_os()) {
        Ok(cli) => cli,
        Err(err) => {
            if let Err(io_err) = err.print() {
                eprintln!("failed to write CLI output: {io_err}");
            }
            return if err.exit_code() == 0 {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            };
        }
    };

    match cli.command {
        Command::Init(args) => handle_init(args),
        Command::Sync(args) => handle_sync(args),
        Command::Check(args) => handle_check(args),
        Command::Contract(args) => handle_contract(args),
    }
}

fn handle_contract(args: ContractArgs) -> ExitCode {
    let target = args.manifest_path.unwrap_or_else(|| PathBuf::from("."));
    let options = ContractOptions {
        package: args.package,
        profiles: args.profiles,
        all: args.all,
    };

    match render_contract(&target, &options) {
        Ok(rendered) => {
            print!("{rendered}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("cargo-rsg contract failed: {err}");
            ExitCode::FAILURE
        }
    }
}

fn handle_init(args: InitArgs) -> ExitCode {
    let target = args.manifest_path.unwrap_or_else(|| PathBuf::from("."));
    let options = InitOptions {
        profiles: args.profiles,
        ratchet: args.ratchet,
        with_deny: args.with_deny,
    };

    match run_init(&target, &options) {
        Ok(report) => {
            print_report(&report);
            if let Some(snippet) = &report.agent_snippet {
                println!("\nAdd this pointer to your repository's AGENTS.md:\n\n{snippet}");
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("cargo-rsg init failed: {err}");
            ExitCode::FAILURE
        }
    }
}

fn handle_sync(args: SyncArgs) -> ExitCode {
    let target = args.manifest_path.unwrap_or_else(|| PathBuf::from("."));
    let options = SyncOptions {
        dry_run: args.dry_run,
        allow_dirty: args.allow_dirty,
    };

    match run_sync(&target, &options) {
        Ok(report) => {
            print_report(&report);
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("cargo-rsg sync failed: {err}");
            ExitCode::FAILURE
        }
    }
}

fn handle_check(args: CheckArgs) -> ExitCode {
    let target = args.manifest_path.unwrap_or_else(|| PathBuf::from("."));
    let format = match args.format {
        CheckFormatArg::Human => OutputFormat::Human,
        CheckFormatArg::Json => OutputFormat::Json,
    };
    let options = CheckOptions {
        format,
        diff_base: args.diff_base,
        fail_fast: args.fail_fast,
        quick: args.quick,
        ci: args.ci,
    };

    match run_check(&target, &options) {
        Ok(report) => {
            match format {
                OutputFormat::Human => print_check_human(&report),
                OutputFormat::Json => match serde_json::to_string_pretty(&report) {
                    Ok(json) => println!("{json}"),
                    Err(err) => {
                        eprintln!("cargo-rsg check failed to serialize JSON: {err}");
                        return ExitCode::FAILURE;
                    }
                },
            }
            if report.passed {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(err) => {
            eprintln!("cargo-rsg check failed: {err}");
            ExitCode::FAILURE
        }
    }
}

fn print_check_human(report: &CheckReport) {
    if report.quick {
        println!(
            "WARNING: --quick mode ran stages 1 to 3 only. Docs, tests, clippy-checks, and feature-matrix passes were skipped. Run full `cargo rsg check` before finishing."
        );
    }

    for stage in &report.stages {
        let status = match stage.status {
            crate::check::StageStatus::Passed => "passed",
            crate::check::StageStatus::Failed => "failed",
            crate::check::StageStatus::Skipped => "skipped",
            crate::check::StageStatus::Advisory => "advisory",
        };
        if let Some(detail) = &stage.detail {
            println!(
                "stage {} [{}]: {status} ({detail})",
                stage.stage, stage.name
            );
        } else {
            println!("stage {} [{}]: {status}", stage.stage, stage.name);
        }
    }

    print_check_metadata_human(report);

    for diag in &report.diagnostics {
        println!("error[{}]: {}", diag.rule, diag.message);
        if let Some(path) = &diag.path {
            if let Some(line) = diag.line {
                println!("  --> {}:{line}", path.display());
            } else {
                println!("  --> {}", path.display());
            }
        }
        if let Some(help) = &diag.help {
            println!("  help: {help}");
        }
    }

    print_suppression_audit_human(report);

    if !report.large_files.is_empty() {
        println!("large file hints ({}):", report.large_files.len());
        for hint in &report.large_files {
            println!("  - {} ({} lines)", hint.path.display(), hint.lines);
        }
    }

    if let Some(diff) = &report.diff_summary {
        println!(
            "diff base {}: {} file(s), {} crate(s) touched ({})",
            diff.base_ref,
            diff.touched_files,
            diff.touched_crates.len(),
            if diff.touched_crates.is_empty() {
                "none".to_owned()
            } else {
                diff.touched_crates.join(", ")
            }
        );
    }

    if report.passed {
        println!("cargo-rsg check: passed (0 errors)");
    } else {
        println!(
            "cargo-rsg check: failed ({} error{})",
            report.diagnostics.len(),
            if report.diagnostics.len() == 1 {
                ""
            } else {
                "s"
            }
        );
    }
}

fn print_check_metadata_human(report: &CheckReport) {
    if !report.advisory_notes.is_empty() {
        println!("advisory notes ({}):", report.advisory_notes.len());
        for note in &report.advisory_notes {
            println!("  - {note}");
        }
    }

    if !report.exempt_crates.is_empty() {
        println!("exempt crates ({}):", report.exempt_crates.len());
        for exempt in &report.exempt_crates {
            println!("  - {}: {}", exempt.name, exempt.reason);
        }
    }

    if !report.allow_dyn_trait.is_empty() {
        println!(
            "allow-dyn-trait exceptions ({}):",
            report.allow_dyn_trait.len()
        );
        for entry in &report.allow_dyn_trait {
            println!("  - {}: {}", entry.path, entry.reason);
        }
    }
}

fn print_suppression_audit_human(report: &CheckReport) {
    let prod = &report.suppressions.production;
    let test = &report.suppressions.test;
    let exempt_prod = &report.suppressions.exempt_production;
    let exempt_test = &report.suppressions.exempt_test;
    let has_exempt =
        !report.exempt_crates.is_empty() || !exempt_prod.is_empty() || !exempt_test.is_empty();

    if has_exempt {
        println!(
            "suppression audit: {} active production, {} active test, {} exempt production, {} exempt test",
            prod.len(),
            test.len(),
            exempt_prod.len(),
            exempt_test.len()
        );
    } else {
        println!(
            "suppression audit: {} production, {} test",
            prod.len(),
            test.len()
        );
    }
    if !prod.is_empty() {
        println!("  production:");
        for entry in prod {
            print_suppression_entry_human(entry);
        }
    }
    if !test.is_empty() {
        println!("  test:");
        for entry in test {
            print_suppression_entry_human(entry);
        }
    }
    if !exempt_prod.is_empty() {
        println!("  exempt production:");
        for entry in exempt_prod {
            print_suppression_entry_human(entry);
        }
    }
    if !exempt_test.is_empty() {
        println!("  exempt test:");
        for entry in exempt_test {
            print_suppression_entry_human(entry);
        }
    }
}

fn print_suppression_entry_human(entry: &crate::check::SuppressionEntry) {
    let kind = match entry.kind {
        crate::check::SuppressionKind::Expect => "expect",
        crate::check::SuppressionKind::Allow => "allow",
    };
    let lints = entry.lints.join(", ");
    let reason = entry
        .reason
        .as_deref()
        .map_or_else(|| "no reason".to_owned(), |text| format!("reason: {text}"));
    println!(
        "    - {}:{} #[{kind}({lints})] ({reason})",
        entry.path.display(),
        entry.line
    );
}

fn print_report(report: &ReconcileReport) {
    if report.changes.is_empty() {
        println!("cargo-rsg: all managed files are up to date.");
    } else {
        let prefix = if report.dry_run { "[dry-run] " } else { "" };
        for change in &report.changes {
            let verb = match change.kind {
                ChangeKind::Create => "create",
                ChangeKind::Update => "update",
                ChangeKind::Delete => "delete",
            };
            println!(
                "{prefix}{verb} {} ({})",
                change.path.display(),
                change.reason
            );
        }
    }

    if !report.advisory_notes.is_empty() {
        println!("advisory notes ({}):", report.advisory_notes.len());
        for note in &report.advisory_notes {
            println!("  - {note}");
        }
    }
}
