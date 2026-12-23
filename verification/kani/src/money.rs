//! Bounded Kani proofs for `iron-money`'s pure contract functions.
//!
//! The allocation proof limits `total` to `-1000..=1000` and each weight to
//! `0..=10` so the `i128` division and the three-item sort stay small. The
//! canonical decimal round-trip proof covers every `i64` amount and every
//! accepted decimal count.

use iron_money::{spec, Currency, Error, Money};

#[kani::proof]
fn checked_add_matches_exact_sum() {
    let left: i64 = kani::any();
    let right: i64 = kani::any();
    let result = Money::from_minor(left, Currency::USD)
        .checked_add(Money::from_minor(right, Currency::USD));
    match (result, spec::checked_add(left, right)) {
        (Ok(money), Some(expected)) => {
            assert_eq!(money.minor(), expected);
            assert_eq!(money.currency(), Currency::USD);
        }
        (Err(Error::Overflow), None) => {}
        _ => panic!("checked_add disagrees with the exact sum"),
    }
}

#[kani::proof]
fn checked_sub_matches_exact_difference() {
    let left: i64 = kani::any();
    let right: i64 = kani::any();
    let result = Money::from_minor(left, Currency::USD)
        .checked_sub(Money::from_minor(right, Currency::USD));
    match (result, spec::checked_sub(left, right)) {
        (Ok(money), Some(expected)) => {
            assert_eq!(money.minor(), expected);
            assert_eq!(money.currency(), Currency::USD);
        }
        (Err(Error::Overflow), None) => {}
        _ => panic!("checked_sub disagrees with the exact difference"),
    }
}

#[kani::proof]
fn checked_neg_matches_exact_negation() {
    let minor: i64 = kani::any();
    let result = Money::from_minor(minor, Currency::USD).checked_neg();
    match (result, spec::checked_neg(minor)) {
        (Ok(money), Some(expected)) => {
            assert_eq!(money.minor(), expected);
            assert_eq!(money.currency(), Currency::USD);
        }
        (Err(Error::Overflow), None) => {}
        _ => panic!("checked_neg disagrees with the exact negation"),
    }
}

#[kani::proof]
fn checked_arithmetic_refuses_currency_mismatch() {
    let left: i64 = kani::any();
    let right: i64 = kani::any();
    let usd = Money::from_minor(left, Currency::USD);
    let eur = Money::from_minor(right, Currency::EUR);
    assert!(matches!(usd.checked_add(eur), Err(Error::CurrencyMismatch)));
    assert!(matches!(usd.checked_sub(eur), Err(Error::CurrencyMismatch)));
}

#[kani::proof]
fn currency_new_accepts_only_three_uppercase_letters() {
    let first: u8 = kani::any();
    let second: u8 = kani::any();
    let third: u8 = kani::any();
    let decimals: u8 = kani::any();
    let bytes = [first, second, third];
    let Ok(code) = std::str::from_utf8(&bytes) else {
        return;
    };
    let expected = bytes.iter().all(|byte| byte.is_ascii_uppercase())
        && decimals <= iron_money::MAX_DECIMAL_PLACES;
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
