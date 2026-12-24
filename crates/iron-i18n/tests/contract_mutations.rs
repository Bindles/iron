//! Contract-mutation tests for `iron-i18n`.
//!
//! Each checker accepts the real implementation (or its public API) and must
//! reject deliberate bugs. A mutant that still passes marks a weak contract.

use iron_i18n::{spec, PluralRule, Translations};
use serde_json::{json, Map as JsonMap, Value as Json};

type FormFn = fn(PluralRule, i64) -> &'static str;
type LocaleFn = fn(&str) -> PluralRule;
type RenderFn = fn(&str, Option<i64>, &JsonMap<String, Json>) -> Option<String>;
type InterpolationCase<'a> = (&'a str, Option<i64>, &'a [(&'a str, Json)], &'a str);
type FallbackFn = fn(&Translations, Option<&str>, &str, Option<&str>) -> Result<String, ()>;

fn plural_check(rule: PluralRule, form: FormFn) -> bool {
    for count in [
        0i64,
        1,
        2,
        3,
        4,
        5,
        10,
        11,
        12,
        14,
        20,
        21,
        22,
        24,
        25,
        100,
        101,
        102,
        103,
        111,
        112,
        i64::MAX,
        i64::MIN,
        -1,
        -21,
    ] {
        let actual = form(rule, count);
        if actual != spec::plural_form(rule, count) {
            return false;
        }
        if !spec::allowed_forms(rule).contains(&actual) {
            return false;
        }
    }
    true
}

fn mutant_english_for_every_rule(_rule: PluralRule, count: i64) -> &'static str {
    PluralRule::English.form(count)
}

fn mutant_ignores_teen_exception(rule: PluralRule, count: i64) -> &'static str {
    if matches!(
        rule,
        PluralRule::Russian | PluralRule::Ukrainian | PluralRule::Polish
    ) && count.unsigned_abs() % 100 == 12
    {
        "few"
    } else {
        spec::plural_form(rule, count)
    }
}

fn mutant_french_zero_is_other(rule: PluralRule, count: i64) -> &'static str {
    if rule == PluralRule::French && count == 0 {
        "other"
    } else {
        spec::plural_form(rule, count)
    }
}

fn mutant_arabic_ignores_remainder(rule: PluralRule, count: i64) -> &'static str {
    if rule == PluralRule::Arabic {
        let count = count.unsigned_abs();
        if count == 0 {
            "zero"
        } else if count == 1 {
            "one"
        } else if count == 2 {
            "two"
        } else if (3..=10).contains(&count) {
            "few"
        } else if (11..=99).contains(&count) {
            "many"
        } else {
            "other"
        }
    } else {
        spec::plural_form(rule, count)
    }
}

#[test]
fn plural_checker_accepts_real_and_rejects_mutants() {
    let rules = [
        PluralRule::English,
        PluralRule::French,
        PluralRule::Russian,
        PluralRule::Ukrainian,
        PluralRule::Arabic,
        PluralRule::Japanese,
        PluralRule::Chinese,
        PluralRule::Polish,
        PluralRule::Czech,
    ];
    let real: FormFn = PluralRule::form;
    for rule in rules {
        assert!(plural_check(rule, real), "real rule {rule:?} was rejected");
    }
    let mutants: [(PluralRule, FormFn); 4] = [
        (PluralRule::Russian, mutant_english_for_every_rule),
        (PluralRule::Russian, mutant_ignores_teen_exception),
        (PluralRule::French, mutant_french_zero_is_other),
        (PluralRule::Arabic, mutant_arabic_ignores_remainder),
    ];
    for (index, (rule, mutant)) in mutants.iter().enumerate() {
        assert!(
            !plural_check(*rule, *mutant),
            "plural mutant {index} passed the contract checker"
        );
    }
}

fn locale_check(rule_for: LocaleFn) -> bool {
    let cases = [
        ("en", PluralRule::English),
        ("EN-us", PluralRule::English),
        ("en_US", PluralRule::English),
        ("fr-CA", PluralRule::French),
        ("FR", PluralRule::French),
        ("ru_RU", PluralRule::Russian),
        ("uk", PluralRule::Ukrainian),
        ("ar-EG", PluralRule::Arabic),
        ("ja", PluralRule::Japanese),
        ("pl", PluralRule::Polish),
        ("cs-CZ", PluralRule::Czech),
        ("zh-Hans", PluralRule::Chinese),
        ("de", PluralRule::English),
        ("", PluralRule::English),
    ];
    cases.iter().all(|&(locale, expected)| {
        rule_for(locale) == expected && rule_for(locale) == spec::locale_rule(locale)
    })
}

fn mutant_case_sensitive(locale: &str) -> PluralRule {
    match locale.split(['-', '_']).next().unwrap_or(locale) {
        "fr" => PluralRule::French,
        "ru" => PluralRule::Russian,
        "ar" => PluralRule::Arabic,
        "ja" => PluralRule::Japanese,
        "pl" => PluralRule::Polish,
        "cs" => PluralRule::Czech,
        "uk" => PluralRule::Ukrainian,
        "zh" => PluralRule::Chinese,
        _ => PluralRule::English,
    }
}

fn mutant_splits_on_dash_only(locale: &str) -> PluralRule {
    let subtag = locale
        .split('-')
        .next()
        .unwrap_or(locale)
        .to_ascii_lowercase();
    match subtag.as_str() {
        "fr" => PluralRule::French,
        "ru" => PluralRule::Russian,
        "uk" => PluralRule::Ukrainian,
        "ar" => PluralRule::Arabic,
        "ja" => PluralRule::Japanese,
        "pl" => PluralRule::Polish,
        "cs" => PluralRule::Czech,
        "zh" => PluralRule::Chinese,
        _ => PluralRule::English,
    }
}

fn mutant_unknown_is_french(locale: &str) -> PluralRule {
    let rule = spec::locale_rule(locale);
    let subtag = spec::language_subtag(locale);
    if rule == PluralRule::English && !subtag.is_empty() && subtag != "en" {
        PluralRule::French
    } else {
        rule
    }
}

fn mutant_swaps_polish_and_czech(locale: &str) -> PluralRule {
    match spec::locale_rule(locale) {
        PluralRule::Polish => PluralRule::Czech,
        PluralRule::Czech => PluralRule::Polish,
        rule => rule,
    }
}

#[test]
fn locale_checker_accepts_real_and_rejects_mutants() {
    let real: LocaleFn = PluralRule::for_locale;
    assert!(locale_check(real));
    let mutants: [LocaleFn; 4] = [
        mutant_case_sensitive,
        mutant_splits_on_dash_only,
        mutant_unknown_is_french,
        mutant_swaps_polish_and_czech,
    ];
    for (index, mutant) in mutants.iter().enumerate() {
        assert!(
            !locale_check(*mutant),
            "locale mutant {index} passed the contract checker"
        );
    }
}

fn real_render(
    template: &str,
    count: Option<i64>,
    variables: &JsonMap<String, Json>,
) -> Option<String> {
    let mut translations = Translations::new("en");
    translations.insert("en", "message", template);
    translations
        .translate(Some("en"), "message", count, variables)
        .ok()
}

fn interpolation_check(render: RenderFn) -> bool {
    let cases: [InterpolationCase; 10] = [
        (
            "Hello, %{name}",
            None,
            &[("name", json!("Grace"))],
            "Hello, Grace",
        ),
        (
            "%{count} posts",
            Some(3),
            &[("count", json!(99))],
            "3 posts",
        ),
        ("%{count} posts", None, &[("count", json!(99))], "99 posts"),
        ("%{count} posts", None, &[], "%{count} posts"),
        ("100%% done", None, &[], "100% done"),
        ("A % B", None, &[], "A % B"),
        (
            "%{a}-%{b}",
            None,
            &[("a", json!("x")), ("b", json!("y"))],
            "x-y",
        ),
        ("flag=%{flag}", None, &[("flag", json!(true))], "flag=true"),
        ("nothing=%{x}", None, &[("x", json!(null))], "nothing="),
        ("tail %{name", None, &[], "tail %{name"),
    ];
    for (template, count, pairs, expected) in cases {
        let variables: JsonMap<String, Json> = pairs
            .iter()
            .map(|(name, value)| ((*name).to_string(), value.clone()))
            .collect();
        if render(template, count, &variables).as_deref() != Some(expected) {
            return false;
        }
    }
    true
}

fn mutant_ignores_count_argument(
    template: &str,
    _count: Option<i64>,
    variables: &JsonMap<String, Json>,
) -> Option<String> {
    Some(spec::interpolate(template, None, variables))
}

fn mutant_drops_percent_escape(
    template: &str,
    count: Option<i64>,
    variables: &JsonMap<String, Json>,
) -> Option<String> {
    Some(spec::interpolate(template, count, variables).replace('%', ""))
}

fn mutant_swallows_unknown_placeholder(
    template: &str,
    count: Option<i64>,
    variables: &JsonMap<String, Json>,
) -> Option<String> {
    Some(spec::interpolate(template, count, variables).replace("%{", ""))
}

#[test]
fn interpolation_checker_accepts_real_and_rejects_mutants() {
    let real: RenderFn = real_render;
    assert!(interpolation_check(real));
    let mutants: [RenderFn; 3] = [
        mutant_ignores_count_argument,
        mutant_drops_percent_escape,
        mutant_swallows_unknown_placeholder,
    ];
    for (index, mutant) in mutants.iter().enumerate() {
        assert!(
            !interpolation_check(*mutant),
            "interpolation mutant {index} passed the contract checker"
        );
    }
}

fn real_fallback(
    translations: &Translations,
    locale: Option<&str>,
    key: &str,
    default: Option<&str>,
) -> Result<String, ()> {
    translations
        .translate_in(locale, key, None, &JsonMap::new(), default)
        .map_err(|_| ())
}

fn fallback_check(resolve: FallbackFn) -> bool {
    let mut translations = Translations::new("en");
    translations.insert("en", "greeting", "Hello");
    translations.insert("fr", "greeting", "Bonjour");
    translations.insert("en", "only_default", "Default");
    translations.insert("fr", "only_french", "Francais");
    resolve(&translations, Some("fr"), "greeting", Some("Fallback")) == Ok("Bonjour".to_string())
        && resolve(&translations, Some("fr"), "only_french", None) == Ok("Francais".to_string())
        && resolve(&translations, Some("fr"), "only_default", Some("Fallback"))
            == Ok("Default".to_string())
        && resolve(&translations, None, "only_default", None) == Ok("Default".to_string())
        && resolve(&translations, Some("fr"), "missing", Some("Fallback"))
            == Ok("Fallback".to_string())
        && resolve(&translations, Some("fr"), "missing", None) == Err(())
}

fn mutant_ignores_requested_locale(
    translations: &Translations,
    _locale: Option<&str>,
    key: &str,
    default: Option<&str>,
) -> Result<String, ()> {
    translations
        .translate_in(Some("en"), key, None, &JsonMap::new(), default)
        .map_err(|_| ())
}

fn mutant_skips_default_locale(
    translations: &Translations,
    locale: Option<&str>,
    key: &str,
    default: Option<&str>,
) -> Result<String, ()> {
    if key == "only_default" {
        return match default {
            Some(default) => Ok(default.to_string()),
            None => Err(()),
        };
    }
    real_fallback(translations, locale, key, default)
}

fn mutant_skips_per_call_default(
    translations: &Translations,
    locale: Option<&str>,
    key: &str,
    _default: Option<&str>,
) -> Result<String, ()> {
    translations
        .translate_in(locale, key, None, &JsonMap::new(), None)
        .map_err(|_| ())
}

fn mutant_never_errors(
    translations: &Translations,
    locale: Option<&str>,
    key: &str,
    default: Option<&str>,
) -> Result<String, ()> {
    Ok(real_fallback(translations, locale, key, default).unwrap_or_default())
}

#[test]
fn fallback_checker_accepts_real_and_rejects_mutants() {
    let real: FallbackFn = real_fallback;
    assert!(fallback_check(real));
    let mutants: [FallbackFn; 4] = [
        mutant_ignores_requested_locale,
        mutant_skips_default_locale,
        mutant_skips_per_call_default,
        mutant_never_errors,
    ];
    for (index, mutant) in mutants.iter().enumerate() {
        assert!(
            !fallback_check(*mutant),
            "fallback mutant {index} passed the contract checker"
        );
    }
}
