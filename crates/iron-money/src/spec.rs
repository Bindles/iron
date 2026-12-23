//! Executable specification views for [`crate`] values.
//!
//! Each function here is a total, panic-free reference calculation over plain
//! values. Contracts, tests and the Kani harnesses use these views to state
//! what the production operations must do without depending on storage.

use crate::{Currency, Money, MAX_DECIMAL_PLACES};

/// The logical value of a [`Currency`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CurrencyView {
    /// The three code bytes.
    pub code: [u8; 3],
    /// The number of decimal places.
    pub decimals: u8,
}

/// The logical value of a [`Money`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MoneyView {
    /// The amount in minor units.
    pub minor: i64,
    /// The currency of the amount.
    pub currency: CurrencyView,
}

/// The logical view of `currency`.
pub fn currency(currency: &Currency) -> CurrencyView {
    let bytes = currency.code().as_bytes();
    CurrencyView {
        code: [
            bytes.first().copied().unwrap_or(b'?'),
            bytes.get(1).copied().unwrap_or(b'?'),
            bytes.get(2).copied().unwrap_or(b'?'),
        ],
        decimals: currency.decimals(),
    }
}

/// The logical view of `money`.
pub fn money(money: &Money) -> MoneyView {
    MoneyView {
        minor: money.minor(),
        currency: currency(&money.currency()),
    }
}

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

/// Whether two logical amounts use the same currency.
pub fn same_currency(left: &MoneyView, right: &MoneyView) -> bool {
    left.currency == right.currency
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
    let mut leftover = total.checked_sub(allocated)?;
    if leftover != 0 {
        let mut order: Vec<usize> = (0..weights.len()).collect();
        order.sort_by(|left, right| {
            remainders[*right]
                .cmp(&remainders[*left])
                .then_with(|| left.cmp(right))
        });
        let step: i128 = if leftover > 0 { 1 } else { -1 };
        for index in order {
            if leftover == 0 {
                break;
            }
            let part = parts.get_mut(index)?;
            *part = part.checked_add(step)?;
            leftover -= step;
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

    #[test]
    fn views_match_the_public_accessors() {
        let unit = Currency::new("XTS", 3).expect("valid test currency");
        assert_eq!(
            currency(&unit),
            CurrencyView {
                code: *b"XTS",
                decimals: 3
            }
        );
        let amount = Money::from_minor(-42, unit);
        let view = money(&amount);
        assert_eq!(view.minor, -42);
        assert_eq!(view.currency, currency(&unit));
        assert!(same_currency(&view, &view));
        assert!(!same_currency(
            &view,
            &money(&Money::from_minor(1, Currency::USD))
        ));
    }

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
            (-1_234, 2),
            (500, 0),
            (-500, 0),
            (1, 4),
            (7, 3),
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
    fn canonical_text_round_trips_through_from_decimal() {
        let cases = [
            0i64,
            1,
            -1,
            5,
            -5,
            42,
            -42,
            100,
            -100,
            1_234,
            -1_234,
            i64::MAX,
            i64::MIN,
            i64::MIN + 1,
        ];
        for decimals in 0..=MAX_DECIMAL_PLACES {
            let currency = Currency::new("XTS", decimals).expect("valid test currency");
            for minor in cases {
                let text = canonical_amount(minor, decimals);
                assert_eq!(
                    Money::from_decimal(&text, currency),
                    Ok(Money::from_minor(minor, currency)),
                    "text={text:?} decimals={decimals}"
                );
            }
        }
    }

    #[test]
    fn arithmetic_spec_matches_exact_i128() {
        for (left, right) in [
            (0i64, 0i64),
            (1, 2),
            (i64::MAX, 1),
            (i64::MIN, -1),
            (i64::MAX, i64::MIN),
        ] {
            assert_eq!(
                checked_add(left, right),
                i64::try_from(i128::from(left) + i128::from(right)).ok()
            );
            assert_eq!(
                checked_sub(left, right),
                i64::try_from(i128::from(left) - i128::from(right)).ok()
            );
        }
        assert_eq!(checked_neg(i64::MIN), None);
        assert_eq!(checked_neg(5), Some(-5));
    }

    #[test]
    fn allocation_reference_handles_remainders_and_signs() {
        assert_eq!(allocate_reference(100, &[1, 1, 1]), Some(vec![34, 33, 33]));
        assert_eq!(
            allocate_reference(-100, &[1, 1, 1]),
            Some(vec![-34, -33, -33])
        );
        assert_eq!(allocate_reference(100, &[1, 2, 3]), Some(vec![17, 33, 50]));
        assert_eq!(
            allocate_reference(1_000, &[1, 2, 3]),
            Some(vec![167, 333, 500])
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
