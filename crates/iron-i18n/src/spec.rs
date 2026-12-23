//! Executable specification views for [`crate`].
//!
//! The functions here are total, panic-free reference calculations over plain
//! values. Contracts, tests and Kani harnesses use them to state what plural
//! selection, form selection and interpolation must do.

use serde_json::{Map as JsonMap, Value as Json};

use crate::PluralRule;

/// Every plural category name the CLDR integer rules can select.
pub const FORMS: [&str; 6] = ["zero", "one", "two", "few", "many", "other"];

/// The categories `rule` can return for an integer count.
///
/// A missing count selects `other` even for a rule whose list here has no
/// `other`; that is the documented fallback for an omitted count.
pub fn allowed_forms(rule: PluralRule) -> &'static [&'static str] {
    match rule {
        PluralRule::English | PluralRule::French => &["one", "other"],
        PluralRule::Russian | PluralRule::Ukrainian => &["one", "few", "many"],
        PluralRule::Arabic => &["zero", "one", "two", "few", "many", "other"],
        PluralRule::Japanese | PluralRule::Chinese => &["other"],
        PluralRule::Polish => &["one", "few", "many"],
        PluralRule::Czech => &["one", "few", "other"],
    }
}

/// The language subtag used for rule lookup.
///
/// The subtag is the text before the first `-` or `_`, in ASCII lowercase.
pub fn language_subtag(locale: &str) -> String {
    let subtag = locale.split(['-', '_']).next().unwrap_or(locale);
    subtag.to_ascii_lowercase()
}

/// The reference rule for `locale`'s language subtag.
///
/// The nine listed languages select their CLDR rule. Every other language,
/// including an empty locale, selects [`PluralRule::English`].
pub fn locale_rule(locale: &str) -> PluralRule {
    match language_subtag(locale).as_str() {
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

/// The CLDR integer plural category for `rule` and `count`.
///
/// This is the reference table written directly from `I18N.md`. The count is
/// made positive before any rule runs; `i64::MIN` is included.
pub fn plural_form(rule: PluralRule, count: i64) -> &'static str {
    let count = count.unsigned_abs();
    let last_two = count % 100;
    let last = last_two % 10;
    let has_one = last == 1 && last_two != 11;
    let has_few = (2..=4).contains(&last) && !(12..=14).contains(&last_two);
    match rule {
        PluralRule::English => {
            if count == 1 {
                "one"
            } else {
                "other"
            }
        }
        PluralRule::French => {
            if count <= 1 {
                "one"
            } else {
                "other"
            }
        }
        PluralRule::Russian | PluralRule::Ukrainian => {
            if has_one {
                "one"
            } else if has_few {
                "few"
            } else {
                "many"
            }
        }
        PluralRule::Arabic => {
            if count == 0 {
                "zero"
            } else if count == 1 {
                "one"
            } else if count == 2 {
                "two"
            } else if (3..=10).contains(&last_two) {
                "few"
            } else if (11..=99).contains(&last_two) {
                "many"
            } else {
                "other"
            }
        }
        PluralRule::Japanese | PluralRule::Chinese => "other",
        PluralRule::Polish => {
            if count == 1 {
                "one"
            } else if has_few {
                "few"
            } else {
                "many"
            }
        }
        PluralRule::Czech => {
            if count == 1 {
                "one"
            } else if (2..=4).contains(&count) {
                "few"
            } else {
                "other"
            }
        }
    }
}

/// The form chosen for a count; `None` selects `"other"`.
pub fn selected_form(rule: PluralRule, count: Option<i64>) -> &'static str {
    match count {
        Some(count) => plural_form(rule, count),
        None => "other",
    }
}

/// The position of `form` in [`FORMS`], or `None` for an unknown name.
pub fn form_index(form: &str) -> Option<usize> {
    FORMS.iter().position(|candidate| *candidate == form)
}

/// How an interpolated value is written.
///
/// Strings are used as written, booleans and numbers use their JSON text,
/// `null` is empty and other values use compact JSON.
fn display(value: &Json) -> String {
    match value {
        Json::Null => String::new(),
        Json::String(text) => text.clone(),
        Json::Bool(flag) => flag.to_string(),
        Json::Number(number) => number.to_string(),
        other => other.to_string(),
    }
}

/// Reference `%{name}` interpolation with `%%` as a literal percent.
///
/// A placeholder with no value stays as written. A `%{count}` placeholder
/// uses the `count` argument when it is present, then the `count` variable.
/// The scan is linear and total for every template and variable map.
pub fn interpolate(message: &str, count: Option<i64>, variables: &JsonMap<String, Json>) -> String {
    let mut out = String::with_capacity(message.len());
    let mut rest = message;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start..];
        if let Some(after) = after.strip_prefix("%%") {
            out.push('%');
            rest = after;
            continue;
        }
        if let Some(after) = after.strip_prefix("%{") {
            if let Some(end) = after.find('}') {
                let name = &after[..end];
                let value = if name == "count" {
                    count
                        .map(|count| count.to_string())
                        .or_else(|| variables.get(name).map(display))
                } else {
                    variables.get(name).map(display)
                };
                match value {
                    Some(value) => out.push_str(&value),
                    None => {
                        out.push_str("%{");
                        out.push_str(&after[..end + 1]);
                    }
                }
                rest = &after[end + 1..];
                continue;
            }
        }
        out.push('%');
        rest = &after[1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn reference_plural_table_covers_boundaries() {
        let cases = [
            (PluralRule::English, 0, "other"),
            (PluralRule::English, 1, "one"),
            (PluralRule::English, 2, "other"),
            (PluralRule::French, 0, "one"),
            (PluralRule::French, 1, "one"),
            (PluralRule::French, 2, "other"),
            (PluralRule::Russian, 0, "many"),
            (PluralRule::Russian, 1, "one"),
            (PluralRule::Russian, 2, "few"),
            (PluralRule::Russian, 11, "many"),
            (PluralRule::Russian, 21, "one"),
            (PluralRule::Russian, 22, "few"),
            (PluralRule::Russian, 25, "many"),
            (PluralRule::Ukrainian, 112, "many"),
            (PluralRule::Arabic, 0, "zero"),
            (PluralRule::Arabic, 1, "one"),
            (PluralRule::Arabic, 2, "two"),
            (PluralRule::Arabic, 10, "few"),
            (PluralRule::Arabic, 11, "many"),
            (PluralRule::Arabic, 99, "many"),
            (PluralRule::Arabic, 100, "other"),
            (PluralRule::Arabic, 103, "few"),
            (PluralRule::Japanese, 1, "other"),
            (PluralRule::Chinese, 0, "other"),
            (PluralRule::Polish, 1, "one"),
            (PluralRule::Polish, 2, "few"),
            (PluralRule::Polish, 5, "many"),
            (PluralRule::Polish, 12, "many"),
            (PluralRule::Polish, 22, "few"),
            (PluralRule::Czech, 0, "other"),
            (PluralRule::Czech, 1, "one"),
            (PluralRule::Czech, 4, "few"),
            (PluralRule::Czech, 5, "other"),
        ];
        for (rule, count, expected) in cases {
            assert_eq!(plural_form(rule, count), expected, "{rule:?} count {count}");
        }
        assert_eq!(plural_form(PluralRule::Russian, -21), "one");
        assert_eq!(plural_form(PluralRule::Polish, -22), "few");
        assert_eq!(
            plural_form(PluralRule::Czech, i64::MIN),
            plural_form(PluralRule::Czech, i64::MIN.unsigned_abs() as i64)
        );
    }

    #[test]
    fn allowed_forms_contain_every_reference_result() {
        let rules = [
            PluralRule::English,
            PluralRule::French,
            PluralRule::Russian,
            PluralRule::Arabic,
            PluralRule::Japanese,
            PluralRule::Polish,
            PluralRule::Czech,
            PluralRule::Ukrainian,
            PluralRule::Chinese,
        ];
        for rule in rules {
            let allowed = allowed_forms(rule);
            assert!(allowed.iter().all(|form| form_index(form).is_some()));
            for count in [0i64, 1, 2, 3, 4, 5, 10, 11, 12, 21, 22, 25, 100, 103, 111] {
                let form = plural_form(rule, count);
                assert!(
                    allowed.contains(&form),
                    "{form} is not allowed for {rule:?}"
                );
            }
            assert!(form_index("unknown").is_none());
        }
    }

    #[test]
    fn locale_rule_matches_the_production_lookup() {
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
        for (locale, expected) in cases {
            assert_eq!(locale_rule(locale), expected, "{locale}");
            assert_eq!(PluralRule::for_locale(locale), expected, "{locale}");
        }
        assert_eq!(language_subtag("en_US"), "en");
        assert_eq!(language_subtag("FR-ca"), "fr");
        assert_eq!(language_subtag(""), "");
    }

    #[test]
    fn selected_form_uses_other_for_a_missing_count() {
        assert_eq!(selected_form(PluralRule::Russian, None), "other");
        assert_eq!(selected_form(PluralRule::Russian, Some(21)), "one");
        assert_eq!(selected_form(PluralRule::French, Some(0)), "one");
        assert_eq!(selected_form(PluralRule::Japanese, Some(1)), "other");
    }

    #[test]
    fn interpolation_reference_cases() {
        let variables = JsonMap::from_iter([
            ("name".to_string(), json!("Grace")),
            ("count".to_string(), json!(99)),
            ("flag".to_string(), json!(true)),
            ("nothing".to_string(), json!(null)),
            ("list".to_string(), json!([1, 2])),
        ]);
        assert_eq!(
            interpolate("Hello, %{name}", None, &variables),
            "Hello, Grace"
        );
        assert_eq!(
            interpolate("%{count} posts", Some(3), &variables),
            "3 posts"
        );
        assert_eq!(interpolate("%{count} posts", None, &variables), "99 posts");
        assert_eq!(interpolate("100%% done", None, &variables), "100% done");
        assert_eq!(
            interpolate("Hi %{missing}", None, &variables),
            "Hi %{missing}"
        );
        assert_eq!(interpolate("50% off", None, &variables), "50% off");
        assert_eq!(
            interpolate("%{flag} %{nothing} %{list}", None, &variables),
            "true  [1,2]"
        );
        assert_eq!(interpolate("end %{name", None, &variables), "end %{name");
        assert_eq!(interpolate("", None, &variables), "");
    }
}
