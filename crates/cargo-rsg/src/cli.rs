//! Command-line interface for `cargo-rsg` (invoked directly or as `cargo rsg`).

use std::ffi::OsString;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// Unified Rust style guide guardrail CLI.
#[derive(Debug, Parser)]
#[command(
    name = "cargo-rsg",
    bin_name = "cargo rsg",
    version,
    about = "Unified Rust style guide guardrail CLI, baseline reconciler, and offline agent contract renderer"
)]
pub struct Cli {
    /// Subcommand to execute.
    #[command(subcommand)]
    pub command: Command,
}

/// Top-level `cargo rsg` subcommands.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Initialize a repository with Universal Core configs and metadata.
    Init,
    /// Reconcile managed configs, profile blocks, and workflow refs to the installed version.
    Sync,
    /// Run the full Universal Core and Domain Profile verification pipeline.
    Check,
    /// Print the offline agent contract tailored to this repository's active profiles.
    Contract,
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
        Command::Init | Command::Sync | Command::Check | Command::Contract => {
            eprintln!("cargo-rsg: subcommand not yet implemented in bootstrap release");
            ExitCode::FAILURE
        }
    }
}
