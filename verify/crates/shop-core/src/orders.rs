//! Order pricing, email validation, and retry policy types.

use std::fmt;
use std::time::Duration;

/// Unique identifier for a shop user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct UserId(u64);

impl UserId {
    /// Creates a new user identifier from a raw integer.
    #[must_use]
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    /// Returns the raw integer value.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Error returned when an email address fails validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidEmail(pub String);

impl fmt::Display for InvalidEmail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid email: {}", self.0)
    }
}

impl std::error::Error for InvalidEmail {}

/// Validated email address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Email(String);

impl Email {
    /// Parses and validates an email address string.
    pub fn parse(raw: impl Into<String>) -> Result<Self, InvalidEmail> {
        let value = raw.into();
        if value.contains('@') && !value.contains(char::is_whitespace) {
            Ok(Self(value))
        } else {
            Err(InvalidEmail(value))
        }
    }

    /// Returns the validated email address as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Retry configuration for order operations.
#[derive(Debug, Clone, Copy)]
pub struct RetryPolicy {
    /// Maximum number of retry attempts.
    pub max_attempts: u32,
    /// Timeout duration for each attempt.
    pub timeout: Duration,
}

impl RetryPolicy {
    /// Returns a copy of this policy with an updated timeout.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
}

/// Typed error returned by order operations.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum OrderError {
    /// Requested order identifier is missing.
    NotFound(u64),
    /// Discount percentage exceeds 100.
    InvalidDiscount(u8),
}

impl fmt::Display for OrderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(id) => write!(f, "order {id} was missing"),
            Self::InvalidDiscount(pct) => write!(f, "discount {pct}% is out of range"),
        }
    }
}

impl std::error::Error for OrderError {}

/// Applies a percentage discount, rounding down to whole cents.
///
/// ```
/// use shop_core::orders::apply_discount;
///
/// assert_eq!(apply_discount(199, 10)?, 180);
/// # Ok::<(), shop_core::orders::OrderError>(())
/// ```
pub fn apply_discount(subtotal_cents: u64, percent: u8) -> Result<u64, OrderError> {
    if percent > 100 {
        return Err(OrderError::InvalidDiscount(percent));
    }
    Ok(subtotal_cents - (subtotal_cents * u64::from(percent)) / 100)
}

/// Clamps a payload length to fit in a `u16`.
#[must_use]
pub fn bounded_len(payload: &[u8]) -> u16 {
    let clamped = payload.len().min(usize::from(u16::MAX));
    #[expect(
        clippy::cast_possible_truncation,
        reason = "length is clamped to u16::MAX"
    )]
    let len = clamped as u16;
    len
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_discount_above_hundred_percent() {
        let result = apply_discount(100, 120);
        assert_eq!(result, Err(OrderError::InvalidDiscount(120)));
    }

    #[test]
    fn allows_unwrap_and_indexing_in_tests() {
        let email = Email::parse("dev@example.com").unwrap();
        let bytes = email.as_str().as_bytes();
        assert_eq!(bytes[0], b'd');
    }
}
