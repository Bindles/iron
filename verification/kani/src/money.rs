//! Bounded Kani proofs for `iron-money`'s pure contract functions.
//!
//! The allocation proof limits `total` to `-1000..=1000` and each weight to
//! `0..=10` so the `i128` division and the three-item sort stay small. The
//! canonical decimal round-trip proof covers every `i64` amount and every
//! accepted decimal count.

use iron_money::{spec, Currency, Error, Money};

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

#[kani::proof]
#[kani::unwind(16)]
fn allocate_matches_reference_for_small_inputs() {
    let total: i64 = kani::any();
    kani::assume(total >= -1_000 && total <= 1_000);
    let w0: u32 = kani::any();
    let w1: u32 = kani::any();
    let w2: u32 = kani::any();
    kani::assume(w0 <= 10 && w1 <= 10 && w2 <= 10);
    let weights = [w0, w1, w2];
    let amount = Money::from_minor(total, Currency::USD);
    match amount.allocate(&weights) {
        Ok(parts) => {
            assert_eq!(parts.len(), 3);
            let minors = [parts[0].minor(), parts[1].minor(), parts[2].minor()];
            assert_eq!(spec::sum_minor(&minors), Some(i128::from(total)));
            assert!(spec::allocation_matches_reference(
                &minors, total, &weights
            ));
            for part in parts {
                assert_eq!(part.currency(), Currency::USD);
            }
        }
        Err(Error::ZeroWeight) => {
            assert_eq!(w0 + w1 + w2, 0);
        }
        Err(_) => panic!("small allocation inputs cannot overflow"),
    }
}

#[kani::proof]
#[kani::unwind(28)]
fn from_decimal_round_trips_canonical_text() {
    let minor: i64 = kani::any();
    let decimals: u8 = kani::any();
    kani::assume(decimals <= iron_money::MAX_DECIMAL_PLACES);
    let Ok(currency) = Currency::new("XTS", decimals) else {
        return;
    };
    let mut buffer = [0u8; 24];
    let len = spec::write_canonical_amount(minor, decimals, &mut buffer);
    let Ok(text) = std::str::from_utf8(&buffer[..len]) else {
        return;
    };
    match Money::from_decimal(text, currency) {
        Ok(money) => {
            assert_eq!(money.minor(), minor);
            assert_eq!(money.currency(), currency);
        }
        Err(_) => panic!("canonical decimal text did not parse"),
    }
}
