//! Thin binary entrypoint for `cargo-rsg`.

use std::process::ExitCode;

fn main() -> ExitCode {
    cargo_rsg::cli::run()
}
