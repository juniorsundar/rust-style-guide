//! Binary entrypoint for `shop-worker`.

// rsg:profile-begin
#![deny(clippy::large_futures)]
// rsg:profile-end

use std::process::ExitCode;

use shop_worker::runner::run_single_job;

fn main() -> ExitCode {
    match run_single_job(200, 10) {
        Ok(report) => {
            if report.summary.total_cents != 180 {
                eprintln!("unexpected total: {}", report.summary.total_cents);
                return ExitCode::FAILURE;
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}
