//! Core-only CLI binary completing the 3-hop workspace dependency chain.

use std::process::ExitCode;

use shop_worker::runner::{WorkerError, run_single_job};

fn run() -> Result<(), WorkerError> {
    let report = run_single_job(200, 10)?;
    if report.summary.total_cents != 180 {
        eprintln!("unexpected total: {}", report.summary.total_cents);
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}
