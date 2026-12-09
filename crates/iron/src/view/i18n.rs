//! Internationalisation: `t()` with per-locale plural rules.
//!
//! | Rails | iron |
//! |---|---|
//! | `config/locales/en.yml` | [`Translations::load_file`] (JSON) |
//! | `I18n.t("posts.count", count: 3)` | [`Translations::translate`] / [`translate`] |
//! | `t(".title")` in a view | the `t` helper in [`super::helpers`] |
//! | plural forms `one:` / `other:` | [`PluralRule`] and the same form keys |
//!
//! A locale is a JSON object of messages, nested the way Rails nests a
//! locale file:
//!
//! ```json
//! {
//!   "posts": {
//!     "count": {
//!       "one": "1 post",
//!       "other": "%{count} posts"
//!     }
//!   },
//!   "greeting": "Hello, %{name}"
//! }
//! ```
//!
//! The key is the path joined with dots (`posts.count`), and the message
//! is the string at that path. An object whose keys name plural forms is a
//! pluralised message; the locale's rule chooses the form.
//!
//! # What is added, and what is not
//!
//! - Locale files are JSON, not Rails' YAML. The tree is the same; only
//!   the syntax differs, so a project can keep the YAML as the source and
//!   convert it (`ruby -ryaml -rjson -e 'puts JSON.pretty_generate(YAML.load_file(ARGV[0]))' config/locales/en.yml`),
//!   or keep its translations in JSON. Parsing YAML would be a new
//!   dependency for a format the tree does not need, so the answer is JSON
//!   only rather than a partial YAML reader.
//! - Plural rules are implemented for English, French, Russian, Arabic,
//!   Japanese, Polish, Czech, Ukrainian and Chinese ([`PluralRule`]);
//!   another locale uses the English rule, which is documented rather than
//!   guessed. The rules are CLDR's integer cardinal rules, so a decimal
//!   count is rounded by the caller before it gets here.
//! - An unsupported locale falls back to the default locale's message, then
//!   to a per-call default, then reports a missing translation. Unlike
//!   Rails' optional `default:`, the key is never silently used as its own
//!   translation.
//! - The helper takes its variables as an explicit JSON object (the third
//!   argument) because the view engine has positional arguments, not
//!   keyword arguments. A per-call locale is the fourth argument and a
//!   default the fifth: `t("posts.title", 0, @vars, "fr", "Posts")`.
//!   `scope:` is not implemented; a key is the full path, as in Rails.
//! - The `t` helper's missing translation is Rails' visible
//!   `translation missing: locale.key` marker, because a helper returns a
//!   value rather than an error; [`Translations::translate`] itself
//!   returns an error that names the key and the locale. A template that
//!   wants the error can call the module function from a controller.
//!
//! # Examples
//!
//! ```
//! # use iron::view::i18n::Translations;
//! let mut translations = Translations::new("en");
//! translations
//!     .load_str("en", r#"{"greeting": "Hello, %{name}"}"#)
//!     .unwrap();
//! let mut variables = serde_json::Map::new();
//! variables.insert("name".to_string(), serde_json::json!("Grace"));
//! assert_eq!(
//!     translations
//!         .translate(Some("en"), "greeting", None, &variables)
//!         .unwrap(),
//!     "Hello, Grace"
//! );
//! ```

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use serde_json::{Map as JsonMap, Value as Json};

use super::engine::display;
use crate::error::{Error, Result};

/// The plural rule a locale uses.
///
/// The rules are CLDR's integer rules for the locales the card names.
/// A count is made positive before the rule is applied, as CLDR's integer
/// operand is, and a missing count selects the `other` form.
///
/// The enum is exhaustive: a new locale is a new variant, so a downstream
/// `match` that lists every rule must add it. That is deliberate at 0.1 —
/// the implemented set is part of the API, not an open-ended list.
///
/// # Examples
///
/// ```
/// # use iron::view::i18n::PluralRule;
/// let rule = PluralRule::Russian;
/// assert_eq!(rule, PluralRule::for_locale("ru"));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluralRule {
    /// `one` for 1, `other` otherwise.
    English,
    /// `one` for 0 and 1, `other` otherwise.
    French,
    /// `one` for 1, 21, 31, ...; `few` for 2–4, 22–24, ...; `many`
    /// for 0, 5–20, 25–30, ...
    Russian,
    /// `zero`, `one`, `two`, `few`, `many` and `other`, per CLDR.
    Arabic,
    /// `other` only.
    Japanese,
    /// `one` for 1; `few` for 2–4, 22–24, …; `many` for every other
    /// integer, 0 and 5–21 included.
    Polish,
    /// `one` for 1; `few` for 2–4; `other` otherwise.
    Czech,
    /// The same integer forms as Russian: `one` for 1, 21, …; `few` for
    /// 2–4, 22–24, …; `many` for 0, 5–20, 25–30, …
    Ukrainian,
    /// `other` only, because Chinese has no plural distinction.
    Chinese,
}

impl PluralRule {
    /// The rule for a locale, from its language subtag.
    ///
    /// `en-US`, `en_US` and `en` all select [`PluralRule::English`].
    /// An unsupported language selects English, because there is no rule
    /// to apply and guessing one would be worse; that is documented.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::view::i18n::PluralRule;
    /// assert_eq!(PluralRule::for_locale("en-US"), PluralRule::English);
    /// // An unsupported language falls back to English rather than guessing.
    /// assert_eq!(PluralRule::for_locale("de"), PluralRule::English);
    /// ```
    pub fn for_locale(locale: &str) -> PluralRule {
        let language = locale
            .split(['-', '_'])
            .next()
            .unwrap_or(locale)
            .to_ascii_lowercase();
        match language.as_str() {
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

    /// The form key this rule selects for `count`.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::view::i18n::PluralRule;
    /// assert_eq!(PluralRule::English.form(1), "one");
    /// assert_eq!(PluralRule::English.form(0), "other");
    /// assert_eq!(PluralRule::Russian.form(21), "one");
    /// assert_eq!(PluralRule::Arabic.form(2), "two");
    /// ```
    pub fn form(self, count: i64) -> &'static str {
        let count = count.unsigned_abs();
        match self {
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
            // Russian and Ukrainian share their integer forms; one arm keeps
            // them from drifting apart.
            PluralRule::Russian | PluralRule::Ukrainian => {
                let last_two = count % 100;
                let last = count % 10;
                if last == 1 && last_two != 11 {
                    "one"
                } else if (2..=4).contains(&last) && !(12..=14).contains(&last_two) {
                    "few"
                } else {
                    "many"
                }
            }
            PluralRule::Arabic => match count {
                0 => "zero",
                1 => "one",
                2 => "two",
                _ if (3..=10).contains(&(count % 100)) => "few",
                _ if (11..=99).contains(&(count % 100)) => "many",
                _ => "other",
            },
            PluralRule::Japanese | PluralRule::Chinese => "other",
            PluralRule::Polish => {
                let last_two = count % 100;
                let last = count % 10;
                if count == 1 {
                    "one"
                } else if (2..=4).contains(&last) && !(12..=14).contains(&last_two) {
                    "few"
                } else {
                    "many"
                }
            }
            PluralRule::Czech => match count {
                1 => "one",
                2..=4 => "few",
                _ => "other",
            },
        }
    }
}

/// A locale's messages, and the locale a lookup falls back to.
///
/// The messages are kept as the JSON tree the locale file declared, so a
/// pluralised message stays an object of forms rather than a flattened
/// set of keys.
///
/// # Examples
///
/// ```
/// # use iron::view::i18n::Translations;
/// let translations = Translations::new("en");
/// assert_eq!(translations.default_locale(), "en");
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Translations {
    default_locale: String,
    locales: BTreeMap<String, Json>,
}

impl Default for Translations {
    fn default() -> Translations {
        Translations::new("en")
    }
}

impl Translations {
    /// An empty set of translations whose fallback locale is `default`.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::view::i18n::Translations;
    /// assert_eq!(Translations::new("fr").default_locale(), "fr");
    /// // An empty locale is not a fallback anyone can use.
    /// assert_eq!(Translations::new("").default_locale(), "en");
    /// ```
    pub fn new(default_locale: impl Into<String>) -> Translations {
        let default_locale = default_locale.into();
        Translations {
            default_locale: if default_locale.is_empty() {
                "en".to_string()
            } else {
                default_locale
            },
            locales: BTreeMap::new(),
        }
    }

    /// The locale a missing message falls back to.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::view::i18n::Translations;
    /// assert_eq!(Translations::new("fr").default_locale(), "fr");
    /// ```
    pub fn default_locale(&self) -> &str {
        &self.default_locale
    }

    /// The locale tree, when the locale has been loaded.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::view::i18n::Translations;
    /// let mut translations = Translations::new("en");
    /// translations.insert("en", "greeting", "Hello");
    /// assert!(translations.locale("en").is_some());
    /// assert!(translations.locale("fr").is_none());
    /// ```
    pub fn locale(&self, locale: &str) -> Option<&Json> {
        self.locales.get(locale)
    }

    /// Every loaded locale, in sorted order.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::view::i18n::Translations;
    /// let mut translations = Translations::new("en");
    /// translations.insert("en", "greeting", "Hello");
    /// translations.insert("fr", "greeting", "Bonjour");
    /// assert_eq!(translations.locales().collect::<Vec<_>>(), ["en", "fr"]);
    /// ```
    pub fn locales(&self) -> impl Iterator<Item = &str> {
        self.locales.keys().map(String::as_str)
    }

    /// Load a locale's JSON tree from a file.
    ///
    /// The file holds the locale's messages, not a wrapper keyed by
    /// locale: `{"greeting": "Hello"}` for `en`, loaded as
    /// `load_file("en", "config/locales/en.json")`. A file that is not
    /// an object, or is not valid JSON, is a template error.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use iron::view::i18n::Translations;
    /// # fn main() -> iron::Result<()> {
    /// let mut translations = Translations::new("en");
    /// translations.load_file("fr", "config/locales/fr.json")?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn load_file(&mut self, locale: &str, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();
        let source = std::fs::read_to_string(path).map_err(|error| {
            Error::template(format!(
                "could not read locale file {}: {error}",
                path.display()
            ))
        })?;
        self.load_str(locale, &source).map_err(|error| {
            Error::template(format!(
                "could not load locale file {} for `{locale}`: {}",
                path.display(),
                error.message()
            ))
        })
    }

    /// Load every `<locale>.json` file in a directory.
    ///
    /// Files are read in name order, so two runs load the same way, and the
    /// file stem is the locale (`pl.json` is `pl`). A missing directory or a
    /// bad file is an error. The count is the number of files read.
    ///
    /// ```no_run
    /// # use iron::view::i18n::Translations;
    /// let mut translations = Translations::new("en");
    /// let loaded = translations.load_dir("config/locales")?;
    /// println!("loaded {loaded} locale files");
    /// # Ok::<(), iron::Error>(())
    /// ```
    pub fn load_dir(&mut self, directory: impl AsRef<Path>) -> Result<usize> {
        let directory = directory.as_ref();
        let entries = std::fs::read_dir(directory).map_err(|error| {
            Error::template(format!(
                "could not read locale directory {}: {error}",
                directory.display()
            ))
        })?;
        let mut paths = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| {
                Error::template(format!(
                    "could not read an entry in {}: {error}",
                    directory.display()
                ))
            })?;
            let path = entry.path();
            if path
                .extension()
                .is_some_and(|extension| extension == "json")
            {
                paths.push(path);
            }
        }
        paths.sort();
        let count = paths.len();
        for path in paths {
            let locale = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .ok_or_else(|| {
                    Error::template(format!("locale file {} has no name", path.display()))
                })?;
            self.load_file(locale, &path)?;
        }
        Ok(count)
    }

    /// Load a locale's JSON tree from a string.
    ///
    /// Loading the same locale twice merges the trees, so an application
    /// can keep one file per area the way Rails keeps several locale
    /// files; a later file replaces a message it names and leaves the
    /// others alone.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::view::i18n::Translations;
    /// let mut translations = Translations::new("en");
    /// translations.load_str("en", r#"{"greeting": "Hello"}"#).unwrap();
    /// assert_eq!(
    ///     translations
    ///         .translate(Some("en"), "greeting", None, &serde_json::Map::new())
    ///         .unwrap(),
    ///     "Hello"
    /// );
    /// ```
    pub fn load_str(&mut self, locale: &str, source: &str) -> Result<()> {
        let tree: Json = serde_json::from_str(source)
            .map_err(|error| Error::template(format!("invalid locale JSON: {error}")))?;
        let Json::Object(tree) = tree else {
            return Err(Error::template(
                "a locale file must be a JSON object of messages",
            ));
        };
        let entry = self
            .locales
            .entry(locale.to_string())
            .or_insert_with(|| Json::Object(JsonMap::new()));
        if !entry.is_object() {
            *entry = Json::Object(JsonMap::new());
        }
        if let Json::Object(existing) = entry {
            merge_into(existing, tree);
        }
        Ok(())
    }

    /// Insert one message, splitting `key` on dots.
    ///
    /// This is the programmatic form of a locale file, used by tests and
    /// by an application that builds its own translations. A key whose
    /// parent is a string replaces that string with an object.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::view::i18n::Translations;
    /// let mut translations = Translations::new("en");
    /// translations.insert("en", "posts.title", "Posts");
    /// assert!(translations.locale("en").unwrap().get("posts").is_some());
    /// ```
    pub fn insert(&mut self, locale: &str, key: &str, message: impl Into<Json>) {
        let tree = self
            .locales
            .entry(locale.to_string())
            .or_insert_with(|| Json::Object(JsonMap::new()));
        if !tree.is_object() {
            *tree = Json::Object(JsonMap::new());
        }
        if let Json::Object(object) = tree {
            insert_path(object, key, message.into());
        }
    }

    /// Translate `key` for `locale`, selecting a plural form from
    /// `count` and interpolating `variables`.
    ///
    /// `locale` is the default locale when `None`. A locale without the
    /// key falls back to the default locale; a key in neither is an
    /// error that names the key and the requested locale.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::view::i18n::Translations;
    /// let mut translations = Translations::new("en");
    /// translations
    ///     .load_str(
    ///         "en",
    ///         r#"{"posts": {"count": {"one": "1 post", "other": "%{count} posts"}}}"#,
    ///     )
    ///     .unwrap();
    /// assert_eq!(
    ///     translations
    ///         .translate(Some("en"), "posts.count", Some(3), &serde_json::Map::new())
    ///         .unwrap(),
    ///     "3 posts"
    /// );
    /// assert!(translations
    ///     .translate(Some("en"), "posts.missing", None, &serde_json::Map::new())
    ///     .is_err());
    /// ```
    pub fn translate(
        &self,
        locale: Option<&str>,
        key: &str,
        count: Option<i64>,
        variables: &JsonMap<String, Json>,
    ) -> Result<String> {
        self.translate_in(locale, key, count, variables, None)
    }

    /// [`translate`](Translations::translate) with a per-call fallback.
    ///
    /// The lookup order is the requested locale, then the default locale,
    /// then `default`; only when all three miss is the missing-translation
    /// error returned. `default` is a translation in its own right, so it
    /// interpolates `%{count}` and the variables like a locale message.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::view::i18n::Translations;
    /// let translations = Translations::new("en");
    /// let empty = serde_json::Map::new();
    /// // Both locales miss, so the per-call default is the message.
    /// assert_eq!(
    ///     translations
    ///         .translate_in(Some("fr"), "missing", Some(0), &empty, Some("Rien"))
    ///         .unwrap(),
    ///     "Rien"
    /// );
    /// ```
    pub fn translate_in(
        &self,
        locale: Option<&str>,
        key: &str,
        count: Option<i64>,
        variables: &JsonMap<String, Json>,
        default: Option<&str>,
    ) -> Result<String> {
        let requested = locale
            .filter(|locale| !locale.is_empty())
            .unwrap_or(&self.default_locale);
        if let Some(text) = self.message(requested, key, count, variables) {
            return Ok(text);
        }
        if requested != self.default_locale {
            if let Some(text) = self.message(&self.default_locale, key, count, variables) {
                return Ok(text);
            }
        }
        if let Some(default) = default {
            return Ok(interpolate(default, count, variables));
        }
        Err(Error::template(format!(
            "missing translation `{key}` for locale `{requested}`"
        )))
    }

    fn message(
        &self,
        locale: &str,
        key: &str,
        count: Option<i64>,
        variables: &JsonMap<String, Json>,
    ) -> Option<String> {
        let value = lookup(self.locales.get(locale)?, key)?;
        let template = match value {
            Json::String(text) => text.as_str(),
            Json::Object(forms) => {
                let form = match count {
                    Some(count) => PluralRule::for_locale(locale).form(count),
                    None => "other",
                };
                forms.get(form).or_else(|| forms.get("other"))?.as_str()?
            }
            _ => return None,
        };
        Some(interpolate(template, count, variables))
    }
}

/// Translate with the render in progress.
///
/// This is the function a controller or a test calls when it is not in a
/// template; a template calls the `t` helper, which has the same current
/// locale. Calling it outside a render is an error rather than silently
/// using a locale no render asked for.
///
/// # Examples
///
/// ```
/// # use std::sync::Arc;
/// # use iron::view::i18n::{translate, with_context, Translations};
/// let mut translations = Translations::new("en");
/// translations.insert("en", "greeting", "Hello");
/// let translations = Arc::new(translations);
/// let greeting = with_context(translations, "en", || {
///     translate("greeting", None, &serde_json::Map::new())
/// })
/// .unwrap();
/// assert_eq!(greeting, "Hello");
/// ```
///
/// Outside a render there is no locale, so the call is an error:
///
/// ```
/// # use iron::view::i18n::translate;
/// assert!(translate("greeting", None, &serde_json::Map::new()).is_err());
/// ```
pub fn translate(
    key: &str,
    count: Option<i64>,
    variables: &JsonMap<String, Json>,
) -> Result<String> {
    translate_in(key, count, variables, None, None)
}

/// [`translate`] with a per-call locale and default.
///
/// The `t` helper reaches this when a template passes a fourth or fifth
/// argument. A locale that is `None` or empty uses the render's locale;
/// `default` is tried after the render's default locale, as in Rails.
///
/// # Examples
///
/// ```
/// # use std::sync::Arc;
/// # use iron::view::i18n::{translate_in, with_context, Translations};
/// let translations = Arc::new(Translations::new("en"));
/// let word = with_context(translations, "en", || {
///     translate_in(
///         "missing",
///         None,
///         &serde_json::Map::new(),
///         Some("fr"),
///         Some("Rien"),
///     )
/// })
/// .unwrap();
/// assert_eq!(word, "Rien");
/// ```
pub fn translate_in(
    key: &str,
    count: Option<i64>,
    variables: &JsonMap<String, Json>,
    locale: Option<&str>,
    default: Option<&str>,
) -> Result<String> {
    let (translations, current_locale) = current().ok_or_else(|| {
        Error::template(format!(
            "`translate` for `{key}` was called outside a render; use Translations::translate"
        ))
    })?;
    let locale = locale
        .filter(|locale| !locale.is_empty())
        .unwrap_or(&current_locale);
    translations.translate_in(Some(locale), key, count, variables, default)
}

/// The visible marker the `t` helper returns for a missing message.
///
/// Rails' default `t` renders `translation missing: en.key` rather than
/// failing a page; the helper keeps that behaviour so a typo is visible
/// without turning every page into a 500. [`Translations::translate`]
/// still returns the error, so a test can assert it.
///
/// # Examples
///
/// ```
/// # use iron::view::i18n::missing_marker;
/// // Outside a render there is no locale to name.
/// assert_eq!(
///     missing_marker("posts.title"),
///     "translation missing: posts.title"
/// );
/// ```
pub fn missing_marker(key: &str) -> String {
    match current() {
        Some((_, locale)) => missing_marker_in(&locale, key),
        None => format!("translation missing: {key}"),
    }
}

/// [`missing_marker`] for a locale named by the call rather than the
/// render.
///
/// # Examples
///
/// ```
/// # use iron::view::i18n::missing_marker_in;
/// assert_eq!(
///     missing_marker_in("fr", "posts.title"),
///     "translation missing: fr.posts.title"
/// );
/// ```
pub fn missing_marker_in(locale: &str, key: &str) -> String {
    format!("translation missing: {locale}.{key}")
}

/// The translations and locale of the render in progress.
fn current() -> Option<(Arc<Translations>, String)> {
    CONTEXTS.with(|contexts| {
        contexts
            .borrow()
            .last()
            .map(|context| (context.translations.clone(), context.locale.clone()))
    })
}

/// Run `work` with the render's translations and locale.
///
/// The previous context is restored even if `work` panics, and nested
/// calls restore in order, so a partial rendered inside a page sees the
/// page's locale and a failed render cannot leak its locale into the next
/// one.
///
/// # Examples
///
/// ```
/// # use std::sync::Arc;
/// # use iron::view::i18n::{translate, with_context, Translations};
/// let translations = Arc::new(Translations::new("en"));
/// let missing = with_context(translations, "en", || {
///     translate("missing", None, &serde_json::Map::new()).is_err()
/// });
/// assert!(missing);
/// // The context is gone after the call.
/// assert!(translate("missing", None, &serde_json::Map::new()).is_err());
/// ```
pub fn with_context<R>(
    translations: Arc<Translations>,
    locale: impl Into<String>,
    work: impl FnOnce() -> R,
) -> R {
    CONTEXTS.with(|contexts| {
        contexts.borrow_mut().push(Context {
            translations,
            locale: locale.into(),
        })
    });
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            CONTEXTS.with(|contexts| {
                contexts.borrow_mut().pop();
            });
        }
    }
    let _restore = Restore;
    work()
}

#[derive(Debug, Clone)]
struct Context {
    translations: Arc<Translations>,
    locale: String,
}

thread_local! {
    /// The renders in progress on this thread. The last one is the
    /// current render.
    static CONTEXTS: RefCell<Vec<Context>> = RefCell::new(Vec::with_capacity(4));
}

/// Merge `source` into `target`, recursing through objects.
///
/// A message from `source` wins, as a later locale file does in Rails;
/// the keys only it does not name keep their values.
fn merge_into(target: &mut JsonMap<String, Json>, source: JsonMap<String, Json>) {
    for (key, value) in source {
        match (target.get_mut(&key), value) {
            (Some(Json::Object(existing)), Json::Object(incoming)) => {
                merge_into(existing, incoming);
            }
            (_, value) => {
                target.insert(key, value);
            }
        }
    }
}

fn insert_path(object: &mut JsonMap<String, Json>, key: &str, message: Json) {
    let mut segments = key.split('.').filter(|segment| !segment.is_empty());
    let Some(first) = segments.next() else {
        return;
    };
    let Some(second) = segments.next() else {
        object.insert(first.to_string(), message);
        return;
    };
    let entry = object
        .entry(first.to_string())
        .or_insert_with(|| Json::Object(JsonMap::new()));
    if !entry.is_object() {
        *entry = Json::Object(JsonMap::new());
    }
    if let Json::Object(child) = entry {
        let rest = segments.fold(second.to_string(), |path, segment| {
            format!("{path}.{segment}")
        });
        insert_path(child, &rest, message);
    }
}

fn lookup<'a>(tree: &'a Json, key: &str) -> Option<&'a Json> {
    let mut current = tree;
    for segment in key.split('.') {
        if segment.is_empty() {
            return None;
        }
        current = current.as_object()?.get(segment)?;
    }
    Some(current)
}

/// Rails' `%{name}` interpolation, with `%%` as a literal percent.
///
/// A placeholder with no value is left as written, so a typo shows up on
/// the page instead of disappearing; that is documented in the module.
fn interpolate(message: &str, count: Option<i64>, variables: &JsonMap<String, Json>) -> String {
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

    fn translations() -> Translations {
        let mut translations = Translations::new("en");
        translations
            .load_str(
                "en",
                r#"{
                "greeting": "Hello, %{name}",
                "percent": "100%% done",
                "unknown": "Hi %{missing}",
                "posts": {
                    "count": {
                        "one": "1 post",
                        "other": "%{count} posts"
                    }
                }
            }"#,
            )
            .unwrap();
        translations
    }

    /// Every locale and the form each of these counts selects.
    ///
    /// The expected form is also the message loaded for it, so one table
    /// checks the CLDR rule, the locale's rule selection and the message
    /// lookup together. A new locale is one more row, which is the same
    /// test the five original locales pass.
    type PluralCases = &'static [(i64, &'static str)];

    const PLURAL_TABLE: &[(&str, PluralRule, PluralCases)] = &[
        (
            "en",
            PluralRule::English,
            &[(0, "other"), (1, "one"), (2, "other"), (11, "other")],
        ),
        (
            "fr",
            PluralRule::French,
            &[(0, "one"), (1, "one"), (2, "other"), (11, "other")],
        ),
        (
            "ru",
            PluralRule::Russian,
            &[
                (0, "many"),
                (1, "one"),
                (2, "few"),
                (5, "many"),
                (11, "many"),
                (21, "one"),
                (22, "few"),
                (25, "many"),
            ],
        ),
        (
            "ar",
            PluralRule::Arabic,
            &[
                (0, "zero"),
                (1, "one"),
                (2, "two"),
                (3, "few"),
                (10, "few"),
                (11, "many"),
                (99, "many"),
                (100, "other"),
                (103, "few"),
            ],
        ),
        (
            "ja",
            PluralRule::Japanese,
            &[(0, "other"), (1, "other"), (5, "other")],
        ),
        (
            "pl",
            PluralRule::Polish,
            &[
                (0, "many"),
                (1, "one"),
                (2, "few"),
                (4, "few"),
                (5, "many"),
                (12, "many"),
                (21, "many"),
                (22, "few"),
                (25, "many"),
            ],
        ),
        (
            "cs",
            PluralRule::Czech,
            &[
                (0, "other"),
                (1, "one"),
                (2, "few"),
                (4, "few"),
                (5, "other"),
            ],
        ),
        (
            "uk",
            PluralRule::Ukrainian,
            &[
                (0, "many"),
                (1, "one"),
                (2, "few"),
                (5, "many"),
                (11, "many"),
                (21, "one"),
                (22, "few"),
            ],
        ),
        (
            "zh",
            PluralRule::Chinese,
            &[(0, "other"), (1, "other"), (5, "other")],
        ),
    ];

    #[test]
    fn plural_rules_select_the_locale_form() {
        let mut translations = Translations::new("en");
        for (locale, _, _) in PLURAL_TABLE {
            translations
                .load_str(
                    locale,
                    r#"{"items": {
                        "zero": "zero",
                        "one": "one",
                        "two": "two",
                        "few": "few",
                        "many": "many",
                        "other": "other"
                    }}"#,
                )
                .unwrap();
        }

        for (locale, rule, cases) in PLURAL_TABLE {
            assert_eq!(
                PluralRule::for_locale(locale),
                *rule,
                "{locale} uses its own rule"
            );
            for (count, expected) in *cases {
                assert_eq!(
                    translations
                        .translate(Some(locale), "items", Some(*count), &JsonMap::new())
                        .unwrap(),
                    *expected,
                    "{locale} selects `{expected}` for {count}"
                );
            }
        }
    }

    #[test]
    fn plural_rules_cover_zero_one_two_few_many_and_other() {
        assert_eq!(PluralRule::English.form(0), "other");
        assert_eq!(PluralRule::English.form(1), "one");
        assert_eq!(PluralRule::English.form(2), "other");

        assert_eq!(PluralRule::French.form(0), "one");
        assert_eq!(PluralRule::French.form(1), "one");
        assert_eq!(PluralRule::French.form(2), "other");

        assert_eq!(PluralRule::Russian.form(1), "one");
        assert_eq!(PluralRule::Russian.form(21), "one");
        assert_eq!(PluralRule::Russian.form(11), "many");
        assert_eq!(PluralRule::Russian.form(2), "few");
        assert_eq!(PluralRule::Russian.form(5), "many");

        assert_eq!(PluralRule::Arabic.form(0), "zero");
        assert_eq!(PluralRule::Arabic.form(1), "one");
        assert_eq!(PluralRule::Arabic.form(2), "two");
        assert_eq!(PluralRule::Arabic.form(5), "few");
        assert_eq!(PluralRule::Arabic.form(11), "many");
        assert_eq!(PluralRule::Arabic.form(100), "other");
        assert_eq!(PluralRule::Arabic.form(103), "few");

        assert_eq!(PluralRule::Japanese.form(1), "other");
        assert_eq!(PluralRule::Japanese.form(5), "other");

        assert_eq!(PluralRule::Polish.form(1), "one");
        assert_eq!(PluralRule::Polish.form(2), "few");
        assert_eq!(PluralRule::Polish.form(5), "many");
        assert_eq!(PluralRule::Polish.form(0), "many");
        assert_eq!(PluralRule::Polish.form(12), "many");
        assert_eq!(PluralRule::Polish.form(21), "many");
        assert_eq!(PluralRule::Polish.form(22), "few");

        assert_eq!(PluralRule::Czech.form(0), "other");
        assert_eq!(PluralRule::Czech.form(1), "one");
        assert_eq!(PluralRule::Czech.form(3), "few");
        assert_eq!(PluralRule::Czech.form(5), "other");

        assert_eq!(PluralRule::Ukrainian.form(1), "one");
        assert_eq!(PluralRule::Ukrainian.form(21), "one");
        assert_eq!(PluralRule::Ukrainian.form(2), "few");
        assert_eq!(PluralRule::Ukrainian.form(11), "many");
        assert_eq!(PluralRule::Ukrainian.form(0), "many");

        assert_eq!(PluralRule::Chinese.form(1), "other");
        assert_eq!(PluralRule::Chinese.form(5), "other");
    }

    #[test]
    fn a_per_call_locale_and_default_are_honoured() {
        let translations = translations();
        let mut variables = JsonMap::new();
        variables.insert("name".to_string(), json!("Grace"));

        // A locale with no message falls back to the default locale first.
        assert_eq!(
            translations
                .translate_in(Some("fr"), "greeting", None, &variables, Some("Bonjour"))
                .unwrap(),
            "Hello, Grace"
        );

        // The per-call default is used only when both locales miss, and it
        // interpolates like a message.
        assert_eq!(
            translations
                .translate_in(
                    Some("fr"),
                    "posts.empty",
                    Some(0),
                    &JsonMap::new(),
                    Some("No posts, %{count}")
                )
                .unwrap(),
            "No posts, 0"
        );
        assert!(
            translations
                .translate(Some("fr"), "posts.empty", None, &JsonMap::new())
                .is_err(),
            "without a default the miss is still an error"
        );
    }

    #[test]
    fn a_module_translation_can_name_its_locale_and_default() {
        let translations = Arc::new(translations());
        with_context(translations, "en", || {
            assert_eq!(
                translate_in("greeting", None, &JsonMap::new(), Some("en"), None).unwrap(),
                "Hello, %{name}"
            );
            assert_eq!(
                translate_in(
                    "posts.empty",
                    None,
                    &JsonMap::new(),
                    Some("fr"),
                    Some("Rien")
                )
                .unwrap(),
                "Rien"
            );
        });
    }

    #[test]
    fn interpolates_count_and_variables() {
        let translations = translations();
        let mut variables = JsonMap::new();
        variables.insert("name".to_string(), json!("Grace"));

        assert_eq!(
            translations
                .translate(Some("en"), "greeting", None, &variables)
                .unwrap(),
            "Hello, Grace"
        );
        assert_eq!(
            translations
                .translate(Some("en"), "posts.count", Some(3), &JsonMap::new())
                .unwrap(),
            "3 posts"
        );
        assert_eq!(
            translations
                .translate(Some("en"), "percent", None, &JsonMap::new())
                .unwrap(),
            "100% done"
        );
        // A placeholder with no value stays visible rather than vanishing.
        assert_eq!(
            translations
                .translate(Some("en"), "unknown", None, &JsonMap::new())
                .unwrap(),
            "Hi %{missing}"
        );
    }

    #[test]
    fn a_missing_key_names_the_key_and_locale() {
        let translations = translations();
        let error = translations
            .translate(Some("en"), "posts.missing", None, &JsonMap::new())
            .unwrap_err();
        assert_eq!(error.kind(), "template");
        assert!(error.message().contains("posts.missing"));
        assert!(error.message().contains("en"));
    }

    #[test]
    fn an_unknown_locale_falls_back_to_the_default_locale() {
        let translations = translations();
        assert_eq!(
            translations
                .translate(Some("de"), "greeting", None, &JsonMap::new())
                .unwrap(),
            "Hello, %{name}"
        );
        assert_eq!(
            PluralRule::for_locale("de"),
            PluralRule::English,
            "an unsupported locale uses the documented English rule"
        );
    }

    #[test]
    fn a_missing_locale_file_falls_back_to_the_default() {
        let translations = translations();
        let mut variables = JsonMap::new();
        variables.insert("name".to_string(), json!("Grace"));
        assert_eq!(
            translations
                .translate(Some("fr"), "greeting", None, &variables)
                .unwrap(),
            "Hello, Grace"
        );
    }

    #[test]
    fn loading_the_same_locale_twice_merges_messages() {
        let mut translations = Translations::new("en");
        translations
            .load_str("en", r#"{"greeting":"Hello","pages":{"home":"Home"}}"#)
            .unwrap();
        translations
            .load_str("en", r#"{"greeting":"Hi","pages":{"about":"About"}}"#)
            .unwrap();

        assert_eq!(
            translations
                .translate(Some("en"), "greeting", None, &JsonMap::new())
                .unwrap(),
            "Hi"
        );
        assert_eq!(
            translations
                .translate(Some("en"), "pages.home", None, &JsonMap::new())
                .unwrap(),
            "Home"
        );
        assert_eq!(
            translations
                .translate(Some("en"), "pages.about", None, &JsonMap::new())
                .unwrap(),
            "About"
        );
    }

    #[test]
    fn load_file_accepts_a_json_tree_and_rejects_a_non_object() {
        let path = std::env::temp_dir().join(format!(
            "iron-locale-{}.json",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::write(&path, r#"{"greeting":"Bonjour"}"#).unwrap();
        let mut translations = Translations::new("en");
        translations.load_file("fr", &path).unwrap();
        assert_eq!(
            translations
                .translate(Some("fr"), "greeting", None, &JsonMap::new())
                .unwrap(),
            "Bonjour"
        );

        std::fs::write(&path, r#"["not", "an", "object"]"#).unwrap();
        let error = translations.load_file("fr", &path).unwrap_err();
        assert!(error.message().contains("JSON object"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn nested_context_restores_the_outer_locale() {
        let translations = Arc::new(translations());
        with_context(translations.clone(), "fr", || {
            with_context(translations.clone(), "en", || {
                assert_eq!(
                    translate("greeting", None, &JsonMap::new()).unwrap(),
                    "Hello, %{name}"
                );
            });
            // The inner English context is gone; the outer French context
            // is still current. French has no greeting, so it falls back
            // to the English default locale.
            let error = translate("missing", None, &JsonMap::new()).unwrap_err();
            assert!(error.message().contains("missing"));
            assert!(error.message().contains("fr"));
        });
        assert!(translate("greeting", None, &JsonMap::new()).is_err());
    }
}
