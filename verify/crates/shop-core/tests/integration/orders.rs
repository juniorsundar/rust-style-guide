//! Integration tests for order pricing and FFI spans.

use std::time::Duration;

use shop_core::ffi_buf::ByteSpan;
use shop_core::orders::{UserId, apply_discount, bounded_len};

use crate::support::default_retry_policy;

#[test]
fn applies_valid_discount_and_tracks_retry_policy() {
    let user = UserId::new(42);
    assert_eq!(user.get(), 42);

    let total = apply_discount(1_000, 15).unwrap();
    assert_eq!(total, 850);

    let policy = default_retry_policy().with_timeout(Duration::from_secs(10));
    assert_eq!(policy.timeout, Duration::from_secs(10));

    let span = ByteSpan::from_slice(b"order");
    assert_eq!(bounded_len(span.as_slice()), 5);
}
