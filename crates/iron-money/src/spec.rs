//! Executable specification views for [`crate`].
//!
//! Each function here is a total, panic-free reference calculation over plain
//! values. Contracts, tests and the Kani harnesses use these views to state
//! what the production operations must do without depending on storage.

pub use iron_rules::money::{
    allocation_sums, checked_add, checked_neg, checked_sub, sum_minor, valid_currency_code,
    valid_decimals, write_canonical_amount, MAX_DECIMAL_PLACES,
};

/// The canonical decimal text for `minor` with `decimals` places, without a
/// currency code or thousands separators.
///
/// A decimal count above [`MAX_DECIMAL_PLACES`] is capped at that value.
pub fn canonical_amount(minor: i64, decimals: u8) -> String {
    let mut buffer = [0u8; 24];
    let len = write_canonical_amount(minor, decimals, &mut buffer);
    let text = std::str::from_utf8(&buffer[..len]).unwrap_or_default();
    text.to_owned()
}

/// The mathematical largest-remainder allocation of `total` across `weights`.
///
/// Each part is truncated toward zero. The leftover units go one each to the
/// largest absolute remainders, with the lower index first on a tie, in the
/// sign of the leftover. Returns `None` when there are no weights or their
/// sum is zero.
pub fn allocate_reference(total: i64, weights: &[u32]) -> Option<Vec<i128>> {
    let mut parts = vec![0i128; weights.len()];
    let count = iron_rules::money::allocate_reference_into(total, weights, &mut parts)?;
    parts.truncate(count);
    Some(parts)
}

/// Whether `parts` match the reference largest-remainder allocation exactly.
pub fn allocation_matches_reference(parts: &[i64], total: i64, weights: &[u32]) -> bool {
    allocate_reference(total, weights).is_some_and(|expected| {
        expected.len() == parts.len()
            && expected
                .iter()
                .zip(parts)
                .all(|(expected, part)| *expected == i128::from(*part))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Currency, Money};

    #[test]
    fn validation_predicates_match_the_rules() {
        assert!(valid_currency_code("USD"));
        assert!(!valid_currency_code("usd"));
        assert!(!valid_currency_code("US"));
        assert!(!valid_currency_code("USDD"));
        assert!(!valid_currency_code("US1"));
        assert!(valid_decimals(0));
        assert!(valid_decimals(MAX_DECIMAL_PLACES));
        assert!(!valid_decimals(MAX_DECIMAL_PLACES + 1));
    }

    #[test]
    fn canonical_amount_matches_money_formatting() {
        let cases = [
            (0i64, 2u8),
            (5, 2),
            (-5, 2),
            (1_234, 2),
            (500, 0),
            (1, 4),
            (i64::MAX, 2),
            (i64::MIN, 2),
            (i64::MIN, 0),
        ];
        for (minor, decimals) in cases {
            let currency = Currency::new("XTS", decimals).expect("valid test currency");
            let rendered = Money::from_minor(minor, currency).to_string();
            let expected = format!("{} XTS", canonical_amount(minor, decimals));
            assert_eq!(rendered, expected, "minor={minor} decimals={decimals}");
        }
    }

    #[test]
    fn allocation_reference_handles_remainders_and_signs() {
        assert_eq!(allocate_reference(100, &[1, 1, 1]), Some(vec![34, 33, 33]));
        assert_eq!(
            allocate_reference(-100, &[1, 1, 1]),
            Some(vec![-34, -33, -33])
        );
        assert_eq!(allocate_reference(1, &[1, 1, 1]), Some(vec![1, 0, 0]));
        assert_eq!(allocate_reference(100, &[0, 1, 3]), Some(vec![0, 25, 75]));
        assert_eq!(allocate_reference(100, &[]), None);
        assert_eq!(allocate_reference(100, &[0, 0]), None);
        assert!(allocation_sums(&[34, 33, 33], 100));
        assert!(!allocation_sums(&[34, 33, 32], 100));
        assert!(allocation_matches_reference(&[34, 33, 33], 100, &[1, 1, 1]));
        assert!(!allocation_matches_reference(
            &[33, 34, 33],
            100,
            &[1, 1, 1]
        ));
    }
}
