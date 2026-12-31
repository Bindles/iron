//! Pure CLDR integer plural rules and locale lookup.

/// The plural rule a locale uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluralRule {
    /// `one` for 1, `other` otherwise.
    English,
    /// `one` for 0 and 1, `other` otherwise.
    French,
    /// `one` for 1, 21, 31, ...; `few` for 2-4, 22-24, ...; `many` for
    /// 0, 5-20, 25-30, ...
    Russian,
    /// `zero`, `one`, `two`, `few`, `many` and `other`, per CLDR.
    Arabic,
    /// `other` only.
    Japanese,
    /// `one` for 1; `few` for 2-4, 22-24, ...; `many` for every other
    /// integer, 0 and 5-21 included.
    Polish,
    /// `one` for 1; `few` for 2-4; `other` otherwise.
    Czech,
    /// The same integer forms as Russian.
    Ukrainian,
    /// `other` only, because Chinese has no plural distinction.
    Chinese,
}

/// The first language subtag of `locale`, before the first `-` or `_`.
fn language_subtag_slice(locale: &str) -> &str {
    let bytes = locale.as_bytes();
    let mut end = bytes.len();
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'-' || bytes[index] == b'_' {
            end = index;
            break;
        }
        index += 1;
    }
    &locale[..end]
}

impl PluralRule {
    /// The rule for a locale, from its language subtag.
    ///
    /// The language subtag is the text before the first `-` or `_`, compared
    /// without ASCII case. The nine listed languages select their rule; every
    /// other language selects [`PluralRule::English`].
    pub fn for_locale(locale: &str) -> PluralRule {
        let language = language_subtag_slice(locale);
        if language.eq_ignore_ascii_case("fr") {
            PluralRule::French
        } else if language.eq_ignore_ascii_case("ru") {
            PluralRule::Russian
        } else if language.eq_ignore_ascii_case("ar") {
            PluralRule::Arabic
        } else if language.eq_ignore_ascii_case("ja") {
            PluralRule::Japanese
        } else if language.eq_ignore_ascii_case("pl") {
            PluralRule::Polish
        } else if language.eq_ignore_ascii_case("cs") {
            PluralRule::Czech
        } else if language.eq_ignore_ascii_case("uk") {
            PluralRule::Ukrainian
        } else if language.eq_ignore_ascii_case("zh") {
            PluralRule::Chinese
        } else {
            PluralRule::English
        }
    }

    /// The form key this rule selects for `count`.
    ///
    /// The count is made positive with `unsigned_abs` before the rule runs.
    pub fn form(self, count: i64) -> &'static str {
        plural_form(self, count)
    }
}

/// The categories `plural_form(rule, count)` can return for an integer count.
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

/// The CLDR integer plural category for `rule` and `count`.
pub fn plural_form(rule: PluralRule, count: i64) -> &'static str {
    let count = count.unsigned_abs();
    let last_two = count % 100;
    let last = count % 10;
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
