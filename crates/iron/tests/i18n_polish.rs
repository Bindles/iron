//! Polish from a locale file: loading, plural forms and plain messages.

use iron::view::i18n::{PluralRule, Translations};
use serde_json::Map as JsonMap;

fn translations() -> Translations {
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/locales");
    let mut translations = Translations::new("en");
    let loaded = translations.load_dir(directory).unwrap();
    assert!(loaded >= 1, "the Polish file loaded");
    translations
}

#[test]
fn polish_uses_its_own_plural_rule() {
    assert_eq!(PluralRule::for_locale("pl"), PluralRule::Polish);
    assert_eq!(PluralRule::for_locale("pl-PL"), PluralRule::Polish);
}

#[test]
fn a_polish_file_selects_one_few_and_many() {
    let translations = translations();
    let variables = JsonMap::new();
    let count = |count| {
        translations
            .translate(Some("pl"), "posts.count", Some(count), &variables)
            .unwrap()
    };

    assert_eq!(count(1), "1 post");
    assert_eq!(count(2), "2 posty");
    assert_eq!(count(4), "4 posty");
    assert_eq!(count(5), "5 postów");
    assert_eq!(count(12), "12 postów");
    assert_eq!(count(22), "22 posty");
}

#[test]
fn a_missing_polish_key_falls_back_to_the_default_locale() {
    let mut translations = translations();
    translations
        .load_str("en", r#"{"nav":{"home":"Home"}}"#)
        .unwrap();
    assert_eq!(
        translations
            .translate(Some("pl"), "nav.home", None, &JsonMap::new())
            .unwrap(),
        "Home"
    );
    assert_eq!(
        translations
            .translate(Some("pl"), "nav.posts", None, &JsonMap::new())
            .unwrap(),
        "Wpisy"
    );
}
