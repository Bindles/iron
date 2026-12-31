//! Kani harnesses for `iron-i18n` plural selection.
//!
//! String scanning (locale subtags and interpolation) is covered by tests;
//! the integer plural rules are checked over bounded counts so CBMC's
//! 64-bit division encoding stays fast.

use iron_rules::i18n::{self as spec, PluralRule};

fn any_rule() -> PluralRule {
    match kani::any::<u8>() % 9 {
        0 => PluralRule::English,
        1 => PluralRule::French,
        2 => PluralRule::Russian,
        3 => PluralRule::Arabic,
        4 => PluralRule::Japanese,
        5 => PluralRule::Polish,
        6 => PluralRule::Czech,
        7 => PluralRule::Ukrainian,
        _ => PluralRule::Chinese,
    }
}

/// The production rule matches the independent CLDR reference over all rules
/// and counts in `-1000..=1000`, and the result is an allowed form.
///
/// Unwind 8 bounds the `memcmp` loop over the longest form (5 bytes) plus the
/// scan of the longest allowed-form list (6 entries).
#[kani::proof]
#[kani::unwind(8)]
fn plural_form_matches_the_cldr_reference() {
    let rule = any_rule();
    let count: i64 = kani::any();
    kani::assume(count >= -1_000 && count <= 1_000);
    let form = PluralRule::form(rule, count);
    assert_eq!(form, spec::plural_form(rule, count));
    assert!(spec::allowed_forms(rule).contains(&form));
}

/// A missing count selects `other`; a present count selects the rule form.
/// Unwind 8 bounds the `memcmp` loop over the longest form (5 bytes).
#[kani::proof]
#[kani::unwind(8)]
fn selected_form_follows_the_count() {
    let rule = any_rule();
    let count: Option<i64> = kani::any();
    if let Some(value) = count {
        kani::assume(value >= -1_000 && value <= 1_000);
    }
    let expected = match count {
        Some(count) => PluralRule::form(rule, count),
        None => "other",
    };
    assert_eq!(spec::selected_form(rule, count), expected);
}

/// A negative count in `-1..=-1000` selects the same form as its positive value.
/// Unwind 8 bounds the `memcmp` loop over the longest form (5 bytes).
#[kani::proof]
#[kani::unwind(8)]
fn negative_counts_match_their_magnitude() {
    let rule = any_rule();
    let positive: i64 = kani::any();
    kani::assume(positive > 0);
    kani::assume(positive <= 1_000);
    let negative = -positive;
    assert_eq!(
        PluralRule::form(rule, negative),
        PluralRule::form(rule, positive)
    );
}
