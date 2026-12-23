//! Contract-mutation tests for `iron-money`.
//!
//! Each checker accepts the real implementation and must reject deliberate
//! bugs. A mutant that still passes marks a weak contract or a weak checker.

use iron_money::{spec, Currency, Error, Money};

type Allocate = fn(i64, &[u32]) -> Result<Vec<i64>, Error>;
type Parse = fn(&str, u8) -> Result<i64, Error>;
type MoneyAdd = fn(Money, Money) -> Result<Money, Error>;
type MoneySub = fn(Money, Money) -> Result<Money, Error>;
type MoneyNeg = fn(Money) -> Result<Money, Error>;

const ALLOCATION_CASES: &[(i64, &[u32])] = &[
    (100, &[1, 1, 1]),
    (-100, &[1, 1, 1]),
    (1_000, &[1, 2, 3]),
    (1, &[1, 1, 1]),
    (-1, &[1, 1, 1]),
    (0, &[1, 2]),
    (100, &[0, 1, 3]),
    (-7, &[2, 3, 5]),
];

fn currency_with(decimals: u8) -> Currency {
    Currency::new("XTS", decimals).expect("XTS supports 0 to 4 decimals")
}

fn real_allocate(total: i64, weights: &[u32]) -> Result<Vec<i64>, Error> {
    Money::from_minor(total, Currency::USD)
        .allocate(weights)
        .map(|parts| parts.iter().map(Money::minor).collect())
}

fn real_parse(text: &str, decimals: u8) -> Result<i64, Error> {
    Money::from_decimal(text, currency_with(decimals)).map(|money| money.minor())
}

fn real_add(left: Money, right: Money) -> Result<Money, Error> {
    left.checked_add(right)
}

fn real_sub(left: Money, right: Money) -> Result<Money, Error> {
    left.checked_sub(right)
}

fn real_neg(money: Money) -> Result<Money, Error> {
    money.checked_neg()
}

fn allocation_check(allocate: Allocate) -> bool {
    for &(total, weights) in ALLOCATION_CASES {
        let Ok(parts) = allocate(total, weights) else {
            return false;
        };
        if parts.len() != weights.len() {
            return false;
        }
        if !spec::allocation_sums(&parts, total) {
            return false;
        }
        if !spec::allocation_matches_reference(&parts, total, weights) {
            return false;
        }
    }
    for weights in [&[][..], &[0u32, 0][..]] {
        if allocate(100, weights) != Err(Error::ZeroWeight) {
            return false;
        }
    }
    true
}

fn mutant_drop_a_unit(total: i64, weights: &[u32]) -> Result<Vec<i64>, Error> {
    let mut parts = real_allocate(total, weights)?;
    if let Some(last) = parts.last_mut() {
        *last -= 1;
    }
    Ok(parts)
}

fn mutant_swap_first_two(total: i64, weights: &[u32]) -> Result<Vec<i64>, Error> {
    let mut parts = real_allocate(total, weights)?;
    if parts.len() >= 2 && parts[0] != parts[1] {
        parts.swap(0, 1);
    }
    Ok(parts)
}

fn mutant_drop_negative_leftover(total: i64, weights: &[u32]) -> Result<Vec<i64>, Error> {
    if total < 0 {
        let weight_sum: u128 = weights.iter().map(|weight| u128::from(*weight)).sum();
        if weights.is_empty() || weight_sum == 0 {
            return Err(Error::ZeroWeight);
        }
        let denominator = i128::try_from(weight_sum).map_err(|_| Error::Overflow)?;
        return Ok(weights
            .iter()
            .map(|weight| (i128::from(total) * i128::from(*weight) / denominator) as i64)
            .collect());
    }
    real_allocate(total, weights)
}

fn mutant_zero_weights_are_ok(total: i64, weights: &[u32]) -> Result<Vec<i64>, Error> {
    match real_allocate(total, weights) {
        Err(Error::ZeroWeight) => Ok(vec![0; weights.len()]),
        other => other,
    }
}

#[test]
fn allocation_checker_accepts_real_and_rejects_mutants() {
    assert!(allocation_check(real_allocate));
    let mutants: [Allocate; 4] = [
        mutant_drop_a_unit,
        mutant_swap_first_two,
        mutant_drop_negative_leftover,
        mutant_zero_weights_are_ok,
    ];
    for (index, mutant) in mutants.iter().enumerate() {
        assert!(
            !allocation_check(*mutant),
            "allocation mutant {index} passed the contract checker"
        );
    }
}

fn parse_check(parse: Parse) -> bool {
    let minors = [
        0i64,
        1,
        -1,
        5,
        -5,
        42,
        -42,
        100,
        1_234,
        -1_234,
        1_000_000,
        i64::MAX,
        i64::MIN,
        i64::MIN + 1,
    ];
    for decimals in 0..=4u8 {
        for minor in minors {
            let text = spec::canonical_amount(minor, decimals);
            if parse(&text, decimals) != Ok(minor) {
                return false;
            }
        }
    }
    let exact = [
        ("12.34", 2u8, Ok(1_234i64)),
        (" 12.34 ", 2, Ok(1_234)),
        ("-0.05", 2, Ok(-5)),
        ("+7", 0, Ok(7)),
        ("1.234", 3, Ok(1_234)),
        ("0.0001", 4, Ok(1)),
        ("92233720368547758.07", 2, Ok(i64::MAX)),
        ("-92233720368547758.08", 2, Ok(i64::MIN)),
    ];
    for (text, decimals, expected) in exact {
        if parse(text, decimals) != expected {
            return false;
        }
    }
    let errors = [
        ("", 2u8, Error::EmptyAmount),
        ("   ", 2, Error::EmptyAmount),
        ("1.", 2, Error::InvalidAmount),
        ("1.2.3", 2, Error::InvalidAmount),
        ("abc", 2, Error::InvalidAmount),
        ("-", 2, Error::InvalidAmount),
        ("1,00", 2, Error::InvalidAmount),
        ("1.234", 2, Error::TooManyDecimals),
        ("500.0", 0, Error::TooManyDecimals),
        ("92233720368547758.08", 2, Error::Overflow),
    ];
    for (text, decimals, expected) in errors {
        if parse(text, decimals) != Err(expected) {
            return false;
        }
    }
    true
}

fn mutant_parse_off_by_one(text: &str, decimals: u8) -> Result<i64, Error> {
    real_parse(text, decimals).map(|minor| minor.saturating_add(1))
}

fn mutant_parse_accepts_extra_decimals(text: &str, decimals: u8) -> Result<i64, Error> {
    match real_parse(text, decimals) {
        Err(Error::TooManyDecimals) => Ok(0),
        other => other,
    }
}

fn mutant_parse_accepts_trailing_dot(text: &str, decimals: u8) -> Result<i64, Error> {
    if text.trim().ends_with('.') {
        return Ok(0);
    }
    real_parse(text, decimals)
}

fn mutant_parse_ignores_overflow(text: &str, decimals: u8) -> Result<i64, Error> {
    match real_parse(text, decimals) {
        Err(Error::Overflow) => Ok(i64::MAX),
        other => other,
    }
}

#[test]
fn parse_checker_accepts_real_and_rejects_mutants() {
    assert!(parse_check(real_parse));
    let mutants: [Parse; 4] = [
        mutant_parse_off_by_one,
        mutant_parse_accepts_extra_decimals,
        mutant_parse_accepts_trailing_dot,
        mutant_parse_ignores_overflow,
    ];
    for (index, mutant) in mutants.iter().enumerate() {
        assert!(
            !parse_check(*mutant),
            "parse mutant {index} passed the contract checker"
        );
    }
}

fn arithmetic_check(add: MoneyAdd, sub: MoneySub, neg: MoneyNeg) -> bool {
    let amount = |minor: i64, currency: Currency| Money::from_minor(minor, currency);
    let pairs = [
        (0i64, 0i64),
        (1, 2),
        (10, -10),
        (-5, 3),
        (i64::MAX, 1),
        (i64::MIN, -1),
        (i64::MAX, i64::MIN),
        (i64::MIN, i64::MIN),
        (i64::MAX, i64::MAX),
    ];
    for (left, right) in pairs {
        let usd_left = amount(left, Currency::USD);
        let usd_right = amount(right, Currency::USD);
        for (actual, expected) in [
            (add(usd_left, usd_right), spec::checked_add(left, right)),
            (sub(usd_left, usd_right), spec::checked_sub(left, right)),
        ] {
            match (actual, expected) {
                (Ok(money), Some(want)) => {
                    if money.minor() != want || money.currency() != Currency::USD {
                        return false;
                    }
                }
                (Err(Error::Overflow), None) => {}
                _ => return false,
            }
        }
        if add(usd_left, amount(right, Currency::EUR)) != Err(Error::CurrencyMismatch) {
            return false;
        }
        if sub(usd_left, amount(right, Currency::EUR)) != Err(Error::CurrencyMismatch) {
            return false;
        }
    }
    for minor in [0i64, 1, -1, i64::MAX, i64::MIN, i64::MIN + 1] {
        match (neg(amount(minor, Currency::USD)), spec::checked_neg(minor)) {
            (Ok(money), Some(want)) => {
                if money.minor() != want || money.currency() != Currency::USD {
                    return false;
                }
            }
            (Err(Error::Overflow), None) => {}
            _ => return false,
        }
    }
    true
}

fn mutant_add_wraps(left: Money, right: Money) -> Result<Money, Error> {
    if left.currency() != right.currency() {
        return Err(Error::CurrencyMismatch);
    }
    Ok(Money::from_minor(
        left.minor().wrapping_add(right.minor()),
        left.currency(),
    ))
}

fn mutant_sub_ignores_currency(left: Money, right: Money) -> Result<Money, Error> {
    Ok(Money::from_minor(
        left.minor().wrapping_sub(right.minor()),
        left.currency(),
    ))
}

fn mutant_neg_wraps(money: Money) -> Result<Money, Error> {
    Ok(Money::from_minor(
        money.minor().wrapping_neg(),
        money.currency(),
    ))
}

fn mutant_add_returns_wrong_currency(left: Money, right: Money) -> Result<Money, Error> {
    real_add(left, right).map(|money| Money::from_minor(money.minor(), Currency::EUR))
}

#[test]
fn arithmetic_checker_accepts_real_and_rejects_mutants() {
    assert!(arithmetic_check(real_add, real_sub, real_neg));
    let mutants: [(MoneyAdd, MoneySub, MoneyNeg); 4] = [
        (mutant_add_wraps, real_sub, real_neg),
        (real_add, mutant_sub_ignores_currency, real_neg),
        (real_add, real_sub, mutant_neg_wraps),
        (mutant_add_returns_wrong_currency, real_sub, real_neg),
    ];
    for (index, (add, sub, neg)) in mutants.iter().enumerate() {
        assert!(
            !arithmetic_check(*add, *sub, *neg),
            "arithmetic mutant {index} passed the contract checker"
        );
    }
}
