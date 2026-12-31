//! Bounded Kani proofs for `iron-money`'s pure contract functions.
//!
//! The allocation proof limits `total` to `-10..=10` and each of the three
//! weights to `0..=3`, then compares the production allocation with the
//! reference allocation. The canonical decimal round-trip proof limits `minor`
//! to `-1_000..=1_000`, checks every accepted decimal count, and stubs
//! `str::trim` with the identity after proving the canonical text has no
//! surrounding ASCII whitespace. The full `i64` round trip remains covered by
//! unit tests.

use iron_money::{Currency, Error, Money};
use iron_rules::money as spec;

#[kani::proof]
fn checked_arithmetic_matches_exact_results() {
    let left: i64 = kani::any();
    let right: i64 = kani::any();
    let usd_left = Money::from_minor(left, Currency::USD);
    let usd_right = Money::from_minor(right, Currency::USD);
    for (actual, expected) in [
        (
            usd_left.checked_add(usd_right),
            spec::checked_add(left, right),
        ),
        (
            usd_left.checked_sub(usd_right),
            spec::checked_sub(left, right),
        ),
        (usd_left.checked_neg(), spec::checked_neg(left)),
    ] {
        let expected = match expected {
            Some(minor) => Ok(Money::from_minor(minor, Currency::USD)),
            None => Err(Error::Overflow),
        };
        assert_eq!(actual, expected);
    }
    let eur_right = Money::from_minor(right, Currency::EUR);
    assert_eq!(
        usd_left.checked_add(eur_right),
        Err(Error::CurrencyMismatch)
    );
    assert_eq!(
        usd_left.checked_sub(eur_right),
        Err(Error::CurrencyMismatch)
    );
}

#[kani::proof]
#[kani::unwind(8)]
fn currency_new_accepts_only_three_uppercase_letters() {
    let first: u8 = kani::any();
    let second: u8 = kani::any();
    let third: u8 = kani::any();
    let decimals: u8 = kani::any();
    let bytes = [first, second, third];
    let Ok(code) = std::str::from_utf8(&bytes) else {
        return;
    };
    let expected = spec::valid_currency_code(code) && spec::valid_decimals(decimals);
    match Currency::new(code, decimals) {
        Ok(currency) => {
            assert!(expected);
            assert_eq!(currency.code(), code);
            assert_eq!(currency.decimals(), decimals);
        }
        Err(_) => assert!(!expected),
    }
}

fn check_allocation(total: i64, weights: [u32; 3]) {
    let amount = Money::from_minor(total, Currency::USD);
    match amount.allocate(&weights) {
        Ok(parts) => {
            assert_eq!(parts.len(), 3);
            let minors = [parts[0].minor(), parts[1].minor(), parts[2].minor()];
            assert_eq!(spec::sum_minor(&minors), Some(i128::from(total)));
            assert!(spec::allocation_matches_reference(&minors, total, &weights));
            for part in parts {
                assert_eq!(part.currency(), Currency::USD);
            }
        }
        Err(Error::ZeroWeight) => {
            assert_eq!(weights[0] + weights[1] + weights[2], 0);
        }
        Err(_) => panic!("small allocation inputs cannot overflow"),
    }
}

#[kani::proof]
#[kani::unwind(4)]
fn allocate_matches_reference_for_small_inputs() {
    let total_raw: u8 = kani::any();
    let w0_raw: u8 = kani::any();
    let w1_raw: u8 = kani::any();
    let w2_raw: u8 = kani::any();
    let total = i64::from(total_raw % 21) - 10;
    let weights = [
        u32::from(w0_raw % 4),
        u32::from(w1_raw % 4),
        u32::from(w2_raw % 4),
    ];
    check_allocation(total, weights);
}

/// The harness only passes canonical amount text. That text is ASCII digits
/// with an optional leading minus and decimal point, and the harness proves it
/// has no surrounding whitespace before this stub runs. Trimming is therefore
/// the identity on this domain.
fn canonical_trim(text: &str) -> &str {
    text
}

fn check_round_trip(minor: i64, decimals: u8) {
    let Ok(currency) = Currency::new("XTS", decimals) else {
        return;
    };
    let mut buffer = [0u8; 24];
    let len = spec::write_canonical_amount(minor, decimals, &mut buffer);
    let mut index = 0;
    while index < len {
        assert!(buffer[index].is_ascii());
        index += 1;
    }
    // SAFETY: the loop above proves the canonical bytes are ASCII.
    let text = unsafe { std::str::from_utf8_unchecked(&buffer[..len]) };
    assert!(!text.as_bytes().first().is_some_and(u8::is_ascii_whitespace));
    assert!(!text.as_bytes().last().is_some_and(u8::is_ascii_whitespace));
    match Money::from_decimal(text, currency) {
        Ok(money) => {
            assert_eq!(money.minor(), minor);
            assert_eq!(money.currency(), currency);
        }
        Err(_) => panic!("canonical decimal text did not parse"),
    }
}

#[kani::proof]
#[kani::unwind(8)]
#[kani::stub(str::trim, canonical_trim)]
fn from_decimal_round_trips_canonical_text() {
    let raw: u16 = kani::any();
    let minor = i64::from(raw % 2_001) - 1_000;
    let decimals: u8 = kani::any();
    kani::assume(decimals <= iron_money::MAX_DECIMAL_PLACES);
    check_round_trip(minor, decimals);
}
