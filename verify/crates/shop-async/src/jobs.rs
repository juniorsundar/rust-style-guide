//! Async order processing helpers with `large_futures` compliance.

use std::pin::Pin;
use std::sync::Mutex;

use shop_core::orders::{OrderError, apply_discount};

/// Summary produced by an async order pricing job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JobSummary {
    /// Final discounted total in cents.
    pub total_cents: u64,
    /// Snapshot of the job counter before awaiting.
    pub sequence: u64,
}

/// Reads a counter under a mutex, drops the guard before awaiting, and returns the snapshot.
pub async fn pending_snapshot(counter: &Mutex<u64>) -> u64 {
    let snapshot = {
        #[expect(
            clippy::expect_used,
            reason = "a poisoned counter means another thread panicked while holding it"
        )]
        let guard = counter.lock().expect("counter mutex poisoned");
        *guard
    };
    std::future::ready(snapshot).await
}

/// Computes a discounted order total inside a boxed future to satisfy `large_futures`.
pub fn boxed_discount_job(
    subtotal_cents: u64,
    percent: u8,
    counter: &Mutex<u64>,
) -> Pin<Box<dyn Future<Output = Result<JobSummary, OrderError>> + '_>> {
    Box::pin(async move {
        let sequence = pending_snapshot(counter).await;
        let total_cents = apply_discount(subtotal_cents, percent)?;
        Ok(JobSummary {
            total_cents,
            sequence,
        })
    })
}

#[cfg(test)]
mod tests {
    use std::task::{Context, Poll, Waker};

    use super::*;

    fn poll_ready<F: Future>(future: F) -> F::Output {
        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        let mut pinned = std::pin::pin!(future);
        match pinned.as_mut().poll(&mut cx) {
            Poll::Ready(value) => value,
            Poll::Pending => panic!("expected future to resolve immediately"),
        }
    }

    #[test]
    fn resolves_boxed_discount_job() {
        let counter = Mutex::new(7);
        let summary = poll_ready(boxed_discount_job(500, 20, &counter)).unwrap();
        assert_eq!(
            summary,
            JobSummary {
                total_cents: 400,
                sequence: 7,
            }
        );
    }
}
