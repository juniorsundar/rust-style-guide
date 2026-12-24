//! Shared test fixtures for `shop-core` integration tests.

use std::time::Duration;

use shop_core::orders::RetryPolicy;

pub(crate) fn default_retry_policy() -> RetryPolicy {
    RetryPolicy {
        max_attempts: 3,
        timeout: Duration::from_secs(5),
    }
}
