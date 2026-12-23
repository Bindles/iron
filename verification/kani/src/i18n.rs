//! Kani harnesses for `iron-i18n` plural selection.
//!
//! String scanning (locale subtags and interpolation) is covered by tests;
//! the loop-free integer plural rules are checked for every `i64`.

use iron_i18n::{spec, PluralRule};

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

/// The production rule matches the independent CLDR reference for every i64
/// count and every rule, and the result is an allowed form for that rule.
#[kani::proof]
#[kani::unwind(8)]
fn plural_form_matches_the_cldr_reference() {
    let rule = any_rule();
    let count: i64 = kani::any();
    let form = PluralRule::form(rule, count);
    assert_eq!(form, spec::plural_form(rule, count));
    assert!(spec::allowed_forms(rule).contains(&form));
}

/// A missing count selects `other`; a present count selects the rule form.
#[kani::proof]
fn selected_form_follows_the_count() {
    let rule = any_rule();
    let count: Option<i64> = kani::any();
    let expected = match count {
        Some(count) => PluralRule::form(rule, count),
        None => "other",
    };
    assert_eq!(spec::selected_form(rule, count), expected);
}

/// A negative count selects the same form as its positive value.
#[kani::proof]
fn negative_counts_match_their_magnitude() {
    let rule = any_rule();
    let count: i64 = kani::any();
    if count != i64::MIN {
        assert_eq!(PluralRule::form(rule, -count), PluralRule::form(rule, count));
    }
    assert_eq!(
        PluralRule::form(rule, i64::MIN),
        spec::plural_form(rule, i64::MIN)
    );
}
