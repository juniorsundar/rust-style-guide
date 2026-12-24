//! Worker execution helpers built on `shop-async`.

use std::pin::pin;
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};

use shop_async::jobs::{JobSummary, boxed_discount_job};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkerReport {
    pub summary: JobSummary,
}

pub fn run_single_job(subtotal_cents: u64, percent: u8) -> Result<WorkerReport, String> {
    let counter = Mutex::new(1);
    let future = boxed_discount_job(subtotal_cents, percent, &counter);
    let summary = poll_ready(future)?.map_err(|err| err.to_string())?;
    Ok(WorkerReport { summary })
}

fn poll_ready<F: Future>(future: F) -> Result<F::Output, String> {
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut pinned = pin!(future);
    match pinned.as_mut().poll(&mut cx) {
        Poll::Ready(value) => Ok(value),
        Poll::Pending => Err("future remained pending".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_single_job_through_shop_async() {
        let report = run_single_job(200, 10).unwrap();
        assert_eq!(report.summary.total_cents, 180);
        assert_eq!(report.summary.sequence, 1);
    }
}
