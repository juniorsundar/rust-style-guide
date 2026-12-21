use std::fmt;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct UserId(u64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidEmail(pub String);

impl fmt::Display for InvalidEmail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid email: {}", self.0)
    }
}

impl std::error::Error for InvalidEmail {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Email(String);

impl Email {
    pub fn parse(raw: impl Into<String>) -> Result<Self, InvalidEmail> {
        let value = raw.into();
        if value.contains('@') && !value.contains(char::is_whitespace) {
            Ok(Self(value))
        } else {
            Err(InvalidEmail(value))
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy)]
pub struct RetryPolicy {
    pub max_attempts: u32,
    pub timeout: Duration,
}

impl RetryPolicy {
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
}

#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum OrderError {
    NotFound(u64),
    InvalidDiscount(u8),
}

impl fmt::Display for OrderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(id) => write!(f, "order {id} was not found"),
            Self::InvalidDiscount(pct) => write!(f, "discount {pct}% is out of range"),
        }
    }
}

impl std::error::Error for OrderError {}

/// Applies a percentage discount, rounding down to whole cents.
///
/// ```
/// use shop::orders::apply_discount;
///
/// assert_eq!(apply_discount(199, 10)?, 180);
/// # Ok::<(), shop::orders::OrderError>(())
/// ```
pub fn apply_discount(subtotal_cents: u64, percent: u8) -> Result<u64, OrderError> {
    if percent > 100 {
        return Err(OrderError::InvalidDiscount(percent));
    }
    Ok(subtotal_cents - (subtotal_cents * u64::from(percent)) / 100)
}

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
