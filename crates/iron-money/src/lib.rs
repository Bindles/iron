//! Integer minor-unit money with exact parsing and allocation.
//!
//! The contract is framework-neutral: an invoice, a job or an API can share it.
//! An amount is always an integer number of the currency's smallest unit, so
//! arithmetic never rounds through a floating-point value.
//!
//! ```
//! use iron_money::{Currency, Money};
//!
//! let price = Money::from_decimal("12.34", Currency::USD).unwrap();
//! assert_eq!(price.minor(), 1_234);
//! assert_eq!(price.to_string(), "12.34 USD");
//!
//! let parts = price.allocate(&[1, 1, 1]).unwrap();
//! assert_eq!(parts.iter().map(|part| part.minor()).sum::<i64>(), 1_234);
//! ```
//!
//! ## Contracts
//!
//! Fallible operations list **Requires**, **Ensures**, **Panics**, **Effects**
//! and **Termination** sections. The [`spec`] module holds total, panic-free
//! reference views and predicates that tests and Kani harnesses use to check
//! these claims.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod spec;

use std::fmt;

/// The largest number of decimal places this crate accepts.
///
/// ISO 4217 uses zero to four decimal places. A larger value is rejected
/// because it would make exact minor-unit arithmetic ambiguous.
pub const MAX_DECIMAL_PLACES: u8 = 4;

/// A currency code and its number of decimal places.
///
/// The code is exactly three uppercase ASCII letters. The decimal count is
/// the number of digits after the decimal separator in a display value.
///
/// ```
/// use iron_money::Currency;
///
/// let currency = Currency::new("USD", 2).unwrap();
/// assert_eq!(currency.code(), "USD");
/// assert_eq!(currency.decimals(), 2);
/// assert!(Currency::new("usd", 2).is_err());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Currency {
    code: [u8; 3],
    decimals: u8,
}

impl Currency {
    /// US dollar, two decimal places.
    pub const USD: Currency = Currency::from_parts(*b"USD", 2);
    /// Euro, two decimal places.
    pub const EUR: Currency = Currency::from_parts(*b"EUR", 2);
    /// Pound sterling, two decimal places.
    pub const GBP: Currency = Currency::from_parts(*b"GBP", 2);
    /// Japanese yen, zero decimal places.
    pub const JPY: Currency = Currency::from_parts(*b"JPY", 0);
    /// Swiss franc, two decimal places.
    pub const CHF: Currency = Currency::from_parts(*b"CHF", 2);
    /// Canadian dollar, two decimal places.
    pub const CAD: Currency = Currency::from_parts(*b"CAD", 2);
    /// Australian dollar, two decimal places.
    pub const AUD: Currency = Currency::from_parts(*b"AUD", 2);
    /// Chinese yuan, two decimal places.
    pub const CNY: Currency = Currency::from_parts(*b"CNY", 2);
    /// Indian rupee, two decimal places.
    pub const INR: Currency = Currency::from_parts(*b"INR", 2);
    /// Brazilian real, two decimal places.
    pub const BRL: Currency = Currency::from_parts(*b"BRL", 2);
    /// Kuwaiti dinar, three decimal places.
    pub const KWD: Currency = Currency::from_parts(*b"KWD", 3);
    /// Bahraini dinar, three decimal places.
    pub const BHD: Currency = Currency::from_parts(*b"BHD", 3);
    /// Chilean peso, zero decimal places.
    pub const CLP: Currency = Currency::from_parts(*b"CLP", 0);

    const fn from_parts(code: [u8; 3], decimals: u8) -> Currency {
        Currency { code, decimals }
    }

    /// Build a currency from an ISO-style code and a decimal count.
    ///
    /// The code must be three uppercase ASCII letters. The decimal count must
    /// be at most [`MAX_DECIMAL_PLACES`].
    ///
    /// # Requires
    ///
    /// None. Any string and any `u8` are accepted as input.
    ///
    /// # Ensures
    ///
    /// Returns `Ok` exactly when `code` is three uppercase ASCII letters and
    /// `decimals` is at most [`MAX_DECIMAL_PLACES`]; the result reports that
    /// code and decimal count. A bad code is reported before a bad decimal
    /// count.
    ///
    /// # Panics
    ///
    /// Never panics.
    ///
    /// # Effects
    ///
    /// None. The result is pure.
    ///
    /// # Termination
    ///
    /// Always terminates in constant time.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidCurrencyCode`] for a bad code and
    /// [`Error::InvalidDecimalPlaces`] for a bad decimal count.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_money::Currency;
    ///
    /// assert!(Currency::new("USD", 2).is_ok());
    /// assert!(Currency::new("US", 2).is_err());
    /// assert!(Currency::new("USD", 5).is_err());
    /// ```
    pub fn new(code: &str, decimals: u8) -> Result<Currency, Error> {
        let bytes = code.as_bytes();
        if bytes.len() != 3 || !bytes.iter().all(u8::is_ascii_uppercase) {
            return Err(Error::InvalidCurrencyCode);
        }
        if decimals > MAX_DECIMAL_PLACES {
            return Err(Error::InvalidDecimalPlaces);
        }
        Ok(Currency::from_parts(
            [bytes[0], bytes[1], bytes[2]],
            decimals,
        ))
    }

    /// The three-letter currency code.
    ///
    /// # Examples
    ///
    /// ```
    /// assert_eq!(iron_money::Currency::USD.code(), "USD");
    /// ```
    pub fn code(&self) -> &str {
        std::str::from_utf8(&self.code).unwrap_or("???")
    }

    /// The number of digits after the decimal separator.
    ///
    /// # Examples
    ///
    /// ```
    /// assert_eq!(iron_money::Currency::JPY.decimals(), 0);
    /// ```
    pub fn decimals(&self) -> u8 {
        self.decimals
    }
}

impl fmt::Display for Currency {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.code())
    }
}

/// An amount in integer minor units and the currency it belongs to.
///
/// Two amounts can be added or subtracted only when their currencies match.
/// The type deliberately has no `Ord` implementation: an amount in one
/// currency is not comparable with an amount in another.
///
/// ```
/// use iron_money::{Currency, Money};
///
/// let total = Money::from_minor(1_234, Currency::USD);
/// assert_eq!(total.to_string(), "12.34 USD");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Money {
    minor: i64,
    currency: Currency,
}

impl Money {
    /// Build an amount from its minor units.
    ///
    /// # Requires
    ///
    /// None. Every `i64` value is a valid minor-unit amount.
    ///
    /// # Ensures
    ///
    /// The result reports `minor` and `currency` unchanged.
    ///
    /// # Panics
    ///
    /// Never panics.
    ///
    /// # Effects
    ///
    /// None.
    ///
    /// # Termination
    ///
    /// Always terminates in constant time.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_money::{Currency, Money};
    ///
    /// assert_eq!(Money::from_minor(1_234, Currency::USD).minor(), 1_234);
    /// ```
    pub const fn from_minor(minor: i64, currency: Currency) -> Money {
        Money { minor, currency }
    }

    /// Parse an exact decimal string in the given currency.
    ///
    /// The string may have a leading `-` or `+`, an integer part and at most
    /// one decimal point. The number of fraction digits must not exceed the
    /// currency's decimal count. Surrounding whitespace is ignored.
    ///
    /// # Requires
    ///
    /// None. Any string is accepted; malformed input returns an error.
    ///
    /// # Ensures
    ///
    /// On `Ok(money)`, `money.minor()` is the exact signed value of the
    /// decimal text scaled to the currency's decimal count and
    /// `money.currency() == currency`. Leading and trailing whitespace is
    /// ignored; the whole part needs at least one digit; the fraction needs at
    /// most `currency.decimals()` digits. On `Err`, no amount is returned and
    /// the error names the first violated rule: [`Error::EmptyAmount`],
    /// [`Error::InvalidAmount`], [`Error::TooManyDecimals`] or
    /// [`Error::Overflow`].
    ///
    /// Round-trip law: for every `i64` amount and every accepted decimal
    /// count, parsing the text from [`spec::canonical_amount`] returns that
    /// amount.
    ///
    /// # Panics
    ///
    /// Never panics.
    ///
    /// # Effects
    ///
    /// None. The result is pure.
    ///
    /// # Termination
    ///
    /// Always terminates in time linear in the input length.
    ///
    /// # Errors
    ///
    /// Returns [`Error::EmptyAmount`] for an empty value,
    /// [`Error::InvalidAmount`] for a malformed value,
    /// [`Error::TooManyDecimals`] when the fraction is too long and
    /// [`Error::Overflow`] when the amount does not fit in an `i64` minor
    /// unit.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_money::{Currency, Money};
    ///
    /// let price = Money::from_decimal("-0.05", Currency::USD).unwrap();
    /// assert_eq!(price.minor(), -5);
    /// assert_eq!(price.to_string(), "-0.05 USD");
    /// ```
    pub fn from_decimal(value: &str, currency: Currency) -> Result<Money, Error> {
        let value = value.trim();
        if value.is_empty() {
            return Err(Error::EmptyAmount);
        }

        let bytes = value.as_bytes();
        let (negative, rest) = match bytes.first() {
            Some(b'-') => (true, &bytes[1..]),
            Some(b'+') => (false, &bytes[1..]),
            _ => (false, bytes),
        };
        if rest.is_empty() || rest[rest.len() - 1] == b'.' {
            return Err(Error::InvalidAmount);
        }

        let mut dot = None;
        let mut index = 0;
        while index < rest.len() {
            let byte = rest[index];
            if byte == b'.' {
                if dot.is_some() {
                    return Err(Error::InvalidAmount);
                }
                dot = Some(index);
            } else if !byte.is_ascii_digit() {
                return Err(Error::InvalidAmount);
            }
            index += 1;
        }
        let whole_end = dot.unwrap_or(rest.len());
        if whole_end == 0 {
            return Err(Error::InvalidAmount);
        }
        let fraction_start = if dot.is_some() {
            whole_end + 1
        } else {
            rest.len()
        };
        let fraction = &rest[fraction_start..];
        if fraction.len() > usize::from(currency.decimals()) {
            return Err(Error::TooManyDecimals);
        }

        let mut minor: i128 = 0;
        for byte in &rest[..whole_end] {
            minor = minor
                .checked_mul(10)
                .and_then(|value| value.checked_add(i128::from(byte - b'0')))
                .ok_or(Error::Overflow)?;
        }
        for _ in fraction.len()..usize::from(currency.decimals()) {
            minor = minor.checked_mul(10).ok_or(Error::Overflow)?;
        }
        for byte in fraction {
            minor = minor
                .checked_mul(10)
                .and_then(|value| value.checked_add(i128::from(byte - b'0')))
                .ok_or(Error::Overflow)?;
        }
        if negative {
            minor = -minor;
        }

        let minor = i64::try_from(minor).map_err(|_| Error::Overflow)?;
        Ok(Money { minor, currency })
    }

    /// Parse an exact decimal string. This is an alias for
    /// [`Money::from_decimal`].
    ///
    /// # Ensures
    ///
    /// Identical to [`Money::from_decimal`]; this method adds no other
    /// behavior. Requires, panics, effects and termination are the same.
    ///
    /// # Errors
    ///
    /// See [`Money::from_decimal`].
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_money::{Currency, Money};
    ///
    /// assert_eq!(Money::parse("1.00", Currency::USD).unwrap().minor(), 100);
    /// ```
    pub fn parse(value: &str, currency: Currency) -> Result<Money, Error> {
        Money::from_decimal(value, currency)
    }

    /// The amount in minor units.
    ///
    /// # Examples
    ///
    /// ```
    /// assert_eq!(iron_money::Money::from_minor(99, iron_money::Currency::USD).minor(), 99);
    /// ```
    pub const fn minor(&self) -> i64 {
        self.minor
    }

    /// The amount's currency.
    ///
    /// # Examples
    ///
    /// ```
    /// assert_eq!(iron_money::Money::from_minor(1, iron_money::Currency::USD).currency(), iron_money::Currency::USD);
    /// ```
    pub const fn currency(&self) -> Currency {
        self.currency
    }

    /// Whether the amount is below zero.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_money::{Currency, Money};
    ///
    /// assert!(Money::from_minor(-1, Currency::USD).is_negative());
    /// assert!(!Money::from_minor(0, Currency::USD).is_negative());
    /// ```
    pub const fn is_negative(&self) -> bool {
        self.minor < 0
    }

    /// Whether the amount is exactly zero.
    ///
    /// # Examples
    ///
    /// ```
    /// assert!(iron_money::Money::from_minor(0, iron_money::Currency::USD).is_zero());
    /// ```
    pub const fn is_zero(&self) -> bool {
        self.minor == 0
    }

    /// Add two amounts in the same currency.
    ///
    /// # Requires
    ///
    /// None. A currency mismatch or an out-of-range result is reported as an
    /// error.
    ///
    /// # Ensures
    ///
    /// On `Ok(money)`, the currencies match, `money.currency()` is
    /// `self.currency()`, and `money.minor()` is the exact mathematical sum of
    /// the two minor units (no wrapping or rounding). On `Err`, nothing is
    /// changed: [`Error::CurrencyMismatch`] when the currencies differ
    /// (checked before arithmetic) or [`Error::Overflow`] when the sum does
    /// not fit in an `i64`.
    ///
    /// # Panics
    ///
    /// Never panics.
    ///
    /// # Effects
    ///
    /// None.
    ///
    /// # Termination
    ///
    /// Always terminates in constant time.
    ///
    /// # Errors
    ///
    /// Returns [`Error::CurrencyMismatch`] when the currencies differ and
    /// [`Error::Overflow`] when the result does not fit in an `i64`.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_money::{Currency, Money};
    ///
    /// let total = Money::from_minor(1_00, Currency::USD)
    ///     .checked_add(Money::from_minor(50, Currency::USD))
    ///     .unwrap();
    /// assert_eq!(total.minor(), 150);
    /// ```
    pub fn checked_add(self, other: Money) -> Result<Money, Error> {
        self.check_same_currency(other)?;
        let minor = self.minor.checked_add(other.minor).ok_or(Error::Overflow)?;
        Ok(Money {
            minor,
            currency: self.currency,
        })
    }

    /// Subtract two amounts in the same currency.
    ///
    /// # Requires
    ///
    /// None. A currency mismatch or an out-of-range result is reported as an
    /// error.
    ///
    /// # Ensures
    ///
    /// On `Ok(money)`, the currencies match, `money.currency()` is
    /// `self.currency()`, and `money.minor()` is the exact mathematical
    /// difference of the two minor units (no wrapping or rounding). On `Err`,
    /// nothing is changed: [`Error::CurrencyMismatch`] when the currencies
    /// differ (checked before arithmetic) or [`Error::Overflow`] when the
    /// difference does not fit in an `i64`.
    ///
    /// # Panics
    ///
    /// Never panics.
    ///
    /// # Effects
    ///
    /// None.
    ///
    /// # Termination
    ///
    /// Always terminates in constant time.
    ///
    /// # Errors
    ///
    /// Returns [`Error::CurrencyMismatch`] when the currencies differ and
    /// [`Error::Overflow`] when the result does not fit in an `i64`.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_money::{Currency, Money};
    ///
    /// let change = Money::from_minor(1_00, Currency::USD)
    ///     .checked_sub(Money::from_minor(25, Currency::USD))
    ///     .unwrap();
    /// assert_eq!(change.minor(), 75);
    /// ```
    pub fn checked_sub(self, other: Money) -> Result<Money, Error> {
        self.check_same_currency(other)?;
        let minor = self.minor.checked_sub(other.minor).ok_or(Error::Overflow)?;
        Ok(Money {
            minor,
            currency: self.currency,
        })
    }

    /// Negate the amount, or report overflow for the smallest `i64`.
    ///
    /// # Requires
    ///
    /// None.
    ///
    /// # Ensures
    ///
    /// On `Ok(money)`, the currency is unchanged and `money.minor()` is the
    /// exact negation of `self.minor()`. On `Err(Error::Overflow)`, the amount
    /// was `i64::MIN`, whose positive value does not fit in an `i64`.
    ///
    /// # Panics
    ///
    /// Never panics.
    ///
    /// # Effects
    ///
    /// None.
    ///
    /// # Termination
    ///
    /// Always terminates in constant time.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Overflow`] for `i64::MIN`, whose positive value does
    /// not fit in an `i64`.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_money::{Currency, Money};
    ///
    /// assert_eq!(Money::from_minor(5, Currency::USD).checked_neg().unwrap().minor(), -5);
    /// ```
    pub fn checked_neg(self) -> Result<Money, Error> {
        let minor = self.minor.checked_neg().ok_or(Error::Overflow)?;
        Ok(Money {
            minor,
            currency: self.currency,
        })
    }

    /// Split the amount across weights without losing a minor unit.
    ///
    /// Each part is the amount's share rounded toward zero by largest
    /// remainder, so the parts always sum to the original amount. Weights may
    /// be zero. An empty slice or a total weight of zero is an error.
    ///
    /// # Requires
    ///
    /// None. Empty weights or a zero total weight return
    /// [`Error::ZeroWeight`].
    ///
    /// # Ensures
    ///
    /// On `Err(Error::ZeroWeight)`, `weights` is empty or every weight is
    /// zero. Otherwise, on `Ok(parts)`: `parts.len() == weights.len()`, every
    /// part has `self.currency()`, the parts sum exactly to `self.minor()` in
    /// exact integer arithmetic, and the parts equal
    /// [`spec::allocate_reference`]: each part is the trunc-toward-zero share
    /// `total * weight / sum(weights)` plus one unit in the sign of the
    /// leftover for the `|leftover|` largest absolute remainders (lower index
    /// first on a tie). On `Err(Error::Overflow)`, a part or intermediate does
    /// not fit the supported range; no partial result is returned.
    ///
    /// # Panics
    ///
    /// Never panics.
    ///
    /// # Effects
    ///
    /// Allocates the returned vector only; `self` and `weights` are unchanged.
    ///
    /// # Termination
    ///
    /// Terminates in `O(n log n)` time and `O(n)` extra space for `n` weights.
    ///
    /// # Errors
    ///
    /// Returns [`Error::ZeroWeight`] when there are no weights or all weights
    /// are zero, and [`Error::Overflow`] if a part cannot fit in an `i64`.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_money::{Currency, Money};
    ///
    /// let parts = Money::from_minor(100, Currency::USD)
    ///     .allocate(&[1, 1, 1])
    ///     .unwrap();
    /// assert_eq!(parts.iter().map(|part| part.minor()).collect::<Vec<_>>(), vec![34, 33, 33]);
    /// ```
    pub fn allocate(&self, weights: &[u32]) -> Result<Vec<Money>, Error> {
        if weights.is_empty() {
            return Err(Error::ZeroWeight);
        }
        let weight_sum: u128 = weights.iter().map(|weight| u128::from(*weight)).sum();
        if weight_sum == 0 {
            return Err(Error::ZeroWeight);
        }

        let total = i128::from(self.minor);
        let denominator = i128::try_from(weight_sum).map_err(|_| Error::Overflow)?;
        let mut parts = Vec::with_capacity(weights.len());
        let mut remainders = Vec::with_capacity(weights.len());
        let mut allocated = 0i128;

        for weight in weights {
            let numerator = total
                .checked_mul(i128::from(*weight))
                .ok_or(Error::Overflow)?;
            let part = numerator / denominator;
            let remainder = numerator % denominator;
            parts.push(part);
            remainders.push(remainder.unsigned_abs());
            allocated = allocated.checked_add(part).ok_or(Error::Overflow)?;
        }

        let leftover = total - allocated;
        if leftover != 0 {
            let count = usize::try_from(leftover.unsigned_abs()).map_err(|_| Error::Overflow)?;
            let step: i128 = if leftover > 0 { 1 } else { -1 };
            for (index, (part, &current)) in parts.iter_mut().zip(remainders.iter()).enumerate() {
                let mut rank = 0usize;
                for (other, &remainder) in remainders.iter().enumerate() {
                    if other != index
                        && (remainder > current || (remainder == current && other < index))
                    {
                        rank += 1;
                    }
                }
                if rank < count {
                    *part += step;
                }
            }
        }

        parts
            .into_iter()
            .map(|part| {
                let minor = i64::try_from(part).map_err(|_| Error::Overflow)?;
                Ok(Money {
                    minor,
                    currency: self.currency,
                })
            })
            .collect()
    }

    fn check_same_currency(self, other: Money) -> Result<(), Error> {
        if self.currency != other.currency {
            return Err(Error::CurrencyMismatch);
        }
        Ok(())
    }
}

impl fmt::Display for Money {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.minor < 0 { "-" } else { "" };
        let absolute = u128::from(self.minor.unsigned_abs());
        let scale = 10u128.pow(u32::from(self.currency.decimals()));
        let whole = absolute / scale;
        let fraction = absolute % scale;
        if self.currency.decimals() == 0 {
            write!(formatter, "{sign}{whole} {}", self.currency.code())
        } else {
            write!(
                formatter,
                "{sign}{whole}.{fraction:0width$} {}",
                self.currency.code(),
                width = usize::from(self.currency.decimals())
            )
        }
    }
}

/// A money error.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// A currency code is not three uppercase ASCII letters.
    InvalidCurrencyCode,
    /// A currency has more than [`MAX_DECIMAL_PLACES`] decimal places.
    InvalidDecimalPlaces,
    /// A decimal amount is empty or only whitespace.
    EmptyAmount,
    /// A decimal amount is malformed.
    InvalidAmount,
    /// A decimal amount has more fractional digits than its currency allows.
    TooManyDecimals,
    /// An amount or arithmetic result does not fit in an `i64` minor unit.
    Overflow,
    /// Two amounts use different currencies.
    CurrencyMismatch,
    /// An allocation has no weights, or every weight is zero.
    ZeroWeight,
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::InvalidCurrencyCode => {
                formatter.write_str("currency code must be three uppercase ASCII letters")
            }
            Error::InvalidDecimalPlaces => formatter.write_str("currency has too many decimals"),
            Error::EmptyAmount => formatter.write_str("amount is empty"),
            Error::InvalidAmount => formatter.write_str("amount is not a valid decimal"),
            Error::TooManyDecimals => formatter.write_str("amount has too many decimals"),
            Error::Overflow => formatter.write_str("amount overflow"),
            Error::CurrencyMismatch => formatter.write_str("currency mismatch"),
            Error::ZeroWeight => formatter.write_str("allocation needs a positive weight"),
        }
    }
}

impl std::error::Error for Error {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn currency_validates_code_and_decimals() {
        assert_eq!(Currency::new("USD", 2).unwrap().code(), "USD");
        assert_eq!(Currency::new("JPY", 0).unwrap().decimals(), 0);
        assert_eq!(Currency::new("usd", 2), Err(Error::InvalidCurrencyCode));
        assert_eq!(Currency::new("US", 2), Err(Error::InvalidCurrencyCode));
        assert_eq!(Currency::new("USD", 5), Err(Error::InvalidDecimalPlaces));
    }

    #[test]
    fn parses_and_formats_usd() {
        let amount = Money::from_decimal("12.34", Currency::USD).unwrap();
        assert_eq!(amount.minor(), 1_234);
        assert_eq!(amount.to_string(), "12.34 USD");

        let negative = Money::parse("-0.05", Currency::USD).unwrap();
        assert_eq!(negative.minor(), -5);
        assert_eq!(negative.to_string(), "-0.05 USD");
        assert!(negative.is_negative());
        assert!(!negative.is_zero());
    }

    #[test]
    fn three_decimal_currency_round_trips() {
        let amount = Money::from_decimal("1.234", Currency::KWD).unwrap();
        assert_eq!(amount.minor(), 1_234);
        assert_eq!(amount.to_string(), "1.234 KWD");
    }

    #[test]
    fn jpy_has_no_decimal_places() {
        let amount = Money::from_decimal("500", Currency::JPY).unwrap();
        assert_eq!(amount.minor(), 500);
        assert_eq!(amount.to_string(), "500 JPY");
        assert_eq!(
            Money::from_decimal("500.0", Currency::JPY),
            Err(Error::TooManyDecimals)
        );
    }

    #[test]
    fn rejects_too_many_decimals() {
        assert_eq!(
            Money::from_decimal("1.234", Currency::USD),
            Err(Error::TooManyDecimals)
        );
        assert_eq!(
            Money::from_decimal("0.0001", Currency::KWD),
            Err(Error::TooManyDecimals)
        );
    }

    #[test]
    fn rejects_malformed_amounts() {
        for value in ["", " ", ".", "1.", "1.2.3", "abc", "-", "+"] {
            assert!(
                Money::from_decimal(value, Currency::USD).is_err(),
                "{value:?} should be rejected"
            );
        }
        assert_eq!(
            Money::from_decimal("1,00", Currency::USD),
            Err(Error::InvalidAmount)
        );
    }

    #[test]
    fn detects_parse_overflow_and_the_i64_limits() {
        assert_eq!(
            Money::from_decimal("92233720368547758.08", Currency::USD),
            Err(Error::Overflow)
        );
        assert_eq!(
            Money::from_decimal("92233720368547758.07", Currency::USD)
                .unwrap()
                .minor(),
            i64::MAX
        );
        assert_eq!(
            Money::from_decimal("-92233720368547758.08", Currency::USD)
                .unwrap()
                .minor(),
            i64::MIN
        );
    }

    #[test]
    fn checked_arithmetic_is_exact_and_checks_currency() {
        let ten = Money::from_minor(1_000, Currency::USD);
        let five = Money::from_minor(500, Currency::USD);
        assert_eq!(ten.checked_add(five).unwrap().minor(), 1_500);
        assert_eq!(ten.checked_sub(five).unwrap().minor(), 500);
        assert_eq!(
            ten.checked_add(Money::from_minor(1, Currency::EUR)),
            Err(Error::CurrencyMismatch)
        );
        assert_eq!(
            Money::from_minor(i64::MAX, Currency::USD)
                .checked_add(Money::from_minor(1, Currency::USD)),
            Err(Error::Overflow)
        );
        assert_eq!(
            Money::from_minor(i64::MIN, Currency::USD).checked_neg(),
            Err(Error::Overflow)
        );
    }

    #[test]
    fn allocates_remainders_without_losing_a_minor_unit() {
        let parts = Money::from_minor(100, Currency::USD)
            .allocate(&[1, 1, 1])
            .unwrap();
        assert_eq!(
            parts.iter().map(Money::minor).collect::<Vec<_>>(),
            vec![34, 33, 33]
        );
        assert_eq!(parts.iter().map(Money::minor).sum::<i64>(), 100);

        let parts = Money::from_minor(1_000, Currency::USD)
            .allocate(&[1, 2, 3])
            .unwrap();
        assert_eq!(
            parts.iter().map(Money::minor).collect::<Vec<_>>(),
            vec![167, 333, 500]
        );
        assert_eq!(parts.iter().map(Money::minor).sum::<i64>(), 1_000);
    }

    #[test]
    fn allocates_negative_amounts_and_zero_weights() {
        let parts = Money::from_minor(-100, Currency::USD)
            .allocate(&[1, 1, 1])
            .unwrap();
        assert_eq!(
            parts.iter().map(Money::minor).collect::<Vec<_>>(),
            vec![-34, -33, -33]
        );
        assert_eq!(parts.iter().map(Money::minor).sum::<i64>(), -100);

        let parts = Money::from_minor(100, Currency::USD)
            .allocate(&[0, 1, 3])
            .unwrap();
        assert_eq!(parts[0].minor(), 0);
        assert_eq!(parts.iter().map(Money::minor).sum::<i64>(), 100);
    }

    #[test]
    fn rejects_empty_and_zero_weight_allocations() {
        let amount = Money::from_minor(100, Currency::USD);
        assert_eq!(amount.allocate(&[]), Err(Error::ZeroWeight));
        assert_eq!(amount.allocate(&[0, 0]), Err(Error::ZeroWeight));
    }
}
