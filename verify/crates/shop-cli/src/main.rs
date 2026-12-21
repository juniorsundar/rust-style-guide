use std::process::ExitCode;

fn run() -> Result<(), shop::orders::OrderError> {
    let total = shop::orders::apply_discount(200, 10)?;
    if total != 180 {
        eprintln!("unexpected total: {total}");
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
