//! Pure minor-unit money rules without allocation.

/// The maximum accepted decimal places for a currency.
pub const MAX_DECIMAL_PLACES: u8 = 4;

/// Whether `code` is three uppercase ASCII letters.
pub fn valid_currency_code(code: &str) -> bool {
    let bytes = code.as_bytes();
    bytes.len() == 3 && bytes.iter().all(u8::is_ascii_uppercase)
}

/// Whether `decimals` is an accepted decimal count.
pub fn valid_decimals(decimals: u8) -> bool {
    decimals <= MAX_DECIMAL_PLACES
}

/// Write the canonical decimal text for `minor` into `out` and return the
/// number of bytes written.
///
/// A decimal count above [`MAX_DECIMAL_PLACES`] is capped at that value. The
/// buffer of 24 bytes always holds the result.
pub fn write_canonical_amount(minor: i64, decimals: u8, out: &mut [u8; 24]) -> usize {
    let decimals = if decimals > MAX_DECIMAL_PLACES {
        MAX_DECIMAL_PLACES
    } else {
        decimals
    };
    let mut len = 0usize;
    if minor < 0 {
        out[len] = b'-';
        len += 1;
    }
    let absolute = minor.unsigned_abs();
    let mut scale = 1u64;
    let mut place = 0u8;
    while place < decimals {
        scale *= 10;
        place += 1;
    }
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
        let mut index = places;
        while index > 0 {
            index -= 1;
            fraction_digits[index] = b'0' + (value % 10) as u8;
            value /= 10;
        }
        let mut digit_index = 0usize;
        while digit_index < places {
            out[len] = fraction_digits[digit_index];
            len += 1;
            digit_index += 1;
        }
    }
    len
}

/// The exact sum of two minor amounts, or `None` when the result does not fit
/// in an `i64`.
pub fn checked_add(left: i64, right: i64) -> Option<i64> {
    i64::try_from(i128::from(left) + i128::from(right)).ok()
}

/// The exact difference of two minor amounts, or `None` when the result does
/// not fit in an `i64`.
pub fn checked_sub(left: i64, right: i64) -> Option<i64> {
    i64::try_from(i128::from(left) - i128::from(right)).ok()
}

/// The exact negation of a minor amount, or `None` for `i64::MIN`.
pub fn checked_neg(minor: i64) -> Option<i64> {
    i64::try_from(-i128::from(minor)).ok()
}

/// The exact sum of `parts`, or `None` when the sum does not fit in an
/// `i128`.
pub fn sum_minor(parts: &[i64]) -> Option<i128> {
    let mut sum = 0i128;
    let mut index = 0usize;
    while index < parts.len() {
        sum = sum.checked_add(i128::from(parts[index]))?;
        index += 1;
    }
    Some(sum)
}

/// Whether `parts` sum exactly to `total`.
pub fn allocation_sums(parts: &[i64], total: i64) -> bool {
    sum_minor(parts) == Some(i128::from(total))
}

/// Write the largest-remainder allocation of `total` across `weights` into
/// `out`, returning the number of parts written.
///
/// Each part is truncated toward zero. The leftover units go one each to the
/// largest absolute remainders, with the lower index first on a tie, in the
/// sign of the leftover. Returns `None` when there are no weights, their sum
/// is zero, `out` is shorter than `weights`, or an arithmetic step overflows.
pub fn allocate_reference_into(total: i64, weights: &[u32], out: &mut [i128]) -> Option<usize> {
    let count = weights.len();
    if count == 0 || out.len() < count {
        return None;
    }
    let mut weight_sum: u128 = 0;
    let mut index = 0usize;
    while index < count {
        weight_sum += u128::from(weights[index]);
        index += 1;
    }
    if weight_sum == 0 {
        return None;
    }
    let denominator = i128::try_from(weight_sum).ok()?;
    let total = i128::from(total);
    for part in out.iter_mut().take(count) {
        *part = 0;
    }
    let mut allocated = 0i128;
    let mut index = 0usize;
    while index < count {
        let numerator = total.checked_mul(i128::from(weights[index]))?;
        let part = numerator / denominator;
        out[index] = part;
        allocated = allocated.checked_add(part)?;
        index += 1;
    }
    let leftover = total.checked_sub(allocated)?;
    if leftover != 0 {
        let step: i128 = if leftover > 0 { 1 } else { -1 };
        let count_units = usize::try_from(leftover.unsigned_abs()).ok()?;
        let mut index = 0usize;
        while index < count {
            let numerator = total.checked_mul(i128::from(weights[index]))?;
            let remainder = (numerator % denominator).unsigned_abs();
            let mut rank = 0usize;
            let mut other = 0usize;
            while other < count {
                if other != index {
                    let other_numerator = total.checked_mul(i128::from(weights[other]))?;
                    let other_remainder = (other_numerator % denominator).unsigned_abs();
                    if other_remainder > remainder
                        || (other_remainder == remainder && other < index)
                    {
                        rank += 1;
                    }
                }
                other += 1;
            }
            if rank < count_units {
                out[index] = out[index].checked_add(step)?;
            }
            index += 1;
        }
    }
    Some(count)
}
