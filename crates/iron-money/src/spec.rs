//! Executable specification views for [`crate`].
//!
//! Each function here is a total, panic-free reference calculation over plain
//! values. Contracts, tests and the Kani harnesses use these views to state
//! what the production operations must do without depending on storage.

use crate::MAX_DECIMAL_PLACES;

/// Whether `code` is three uppercase ASCII letters.
pub fn valid_currency_code(code: &str) -> bool {
    let bytes = code.as_bytes();
    bytes.len() == 3 && bytes.iter().all(u8::is_ascii_uppercase)
}

/// Whether `decimals` is an accepted decimal count.
pub fn valid_decimals(decimals: u8) -> bool {
    decimals <= MAX_DECIMAL_PLACES
}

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

/// Write the canonical decimal text for `minor` into `out` and return the
/// number of bytes written.
///
/// A decimal count above [`MAX_DECIMAL_PLACES`] is capped at that value. The
/// buffer of 24 bytes always holds the result.
pub fn write_canonical_amount(minor: i64, decimals: u8, out: &mut [u8; 24]) -> usize {
    let decimals = decimals.min(MAX_DECIMAL_PLACES);
    let mut len = 0usize;
    if minor < 0 {
        out[len] = b'-';
        len += 1;
    }
    let absolute = minor.unsigned_abs();
    let scale = 10u64.pow(u32::from(decimals));
    let whole = absolute / scale;
    let fraction = absolute % scale;
    let mut digits = [0u8; 20];
    let mut count = 0usize;
    let mut value = whole;
    loop {
        digits[count] = b'0' + (value % 10) as u8;
        count += 1;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    while count > 0 {
        count -= 1;
        out[len] = digits[count];
        len += 1;
    }
    if decimals > 0 {
        out[len] = b'.';
        len += 1;
        let places = usize::from(decimals);
        let mut fraction_digits = [b'0'; 4];
        let mut value = fraction;
        for index in (0..places).rev() {
            fraction_digits[index] = b'0' + (value % 10) as u8;
            value /= 10;
        }
        for digit in &fraction_digits[..places] {
            out[len] = *digit;
            len += 1;
        }
    }
    len
}

/// The exact sum of two minor amounts, or `None` when the result does not
/// fit in an `i64`.
pub fn checked_add(left: i64, right: i64) -> Option<i64> {
    i64::try_from(i128::from(left) + i128::from(right)).ok()
}

/// The exact difference of two minor amounts, or `None` when the result does
/// not fit in an `i64`.
pub fn checked_sub(left: i64, right: i64) -> Option<i64> {
    i64::try_from(i128::from(left) - i128::from(right)).ok()
}

/// The exact negation of a minor amount, or `None` for [`i64::MIN`].
pub fn checked_neg(minor: i64) -> Option<i64> {
    i64::try_from(-i128::from(minor)).ok()
}

/// The exact sum of `parts`, or `None` when the sum does not fit in an
/// `i128`.
pub fn sum_minor(parts: &[i64]) -> Option<i128> {
    parts
        .iter()
        .try_fold(0i128, |sum, part| sum.checked_add(i128::from(*part)))
}

/// Whether `parts` sum exactly to `total`.
pub fn allocation_sums(parts: &[i64], total: i64) -> bool {
    sum_minor(parts) == Some(i128::from(total))
}

/// The mathematical largest-remainder allocation of `total` across `weights`.
///
/// Each part is truncated toward zero. The leftover units go one each to the
/// largest absolute remainders, with the lower index first on a tie, in the
/// sign of the leftover. Returns `None` when there are no weights or their
/// sum is zero.
pub fn allocate_reference(total: i64, weights: &[u32]) -> Option<Vec<i128>> {
    if weights.is_empty() {
        return None;
    }
    let weight_sum: u128 = weights.iter().map(|weight| u128::from(*weight)).sum();
    if weight_sum == 0 {
        return None;
    }
    let denominator = i128::try_from(weight_sum).ok()?;
    let total = i128::from(total);
    let mut parts = Vec::with_capacity(weights.len());
    let mut remainders = Vec::with_capacity(weights.len());
    for weight in weights {
        let numerator = total.checked_mul(i128::from(*weight))?;
        parts.push(numerator / denominator);
        remainders.push((numerator % denominator).unsigned_abs());
    }
    let allocated = parts
        .iter()
        .try_fold(0i128, |sum, part| sum.checked_add(*part))?;
    let leftover = total.checked_sub(allocated)?;
    if leftover != 0 {
        let count = usize::try_from(leftover.unsigned_abs()).ok()?;
        let step: i128 = if leftover > 0 { 1 } else { -1 };
        for (index, part) in parts.iter_mut().enumerate() {
            let mut rank = 0usize;
            for other in 0..remainders.len() {
                if other == index {
                    continue;
                }
                if remainders[other] > remainders[index]
                    || (remainders[other] == remainders[index] && other < index)
                {
                    rank += 1;
                }
            }
            if rank < count {
                *part = part.checked_add(step)?;
            }
        }
    }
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
