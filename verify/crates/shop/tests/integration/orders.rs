use shop::orders::apply_discount;

use crate::support::sample_subtotal;

#[test]
fn applies_ten_percent_discount() -> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(apply_discount(sample_subtotal(), 10)?, 180);
    Ok(())
}
