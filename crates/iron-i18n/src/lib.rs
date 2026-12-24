//! Internationalisation: JSON catalogs, interpolation and per-locale plural rules.
//!
//! A locale is a JSON object of messages, nested the way Rails nests a locale
//! file. The key is the path joined with dots (`posts.count`), and the message
//! is the string at that path. An object whose keys name plural forms is a
//! pluralised message; the locale's rule chooses the form.
//!
//! The full contract is in `I18N.md` in the repository root.
//!
//! ```
//! use iron_i18n::Translations;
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
//!
//! ## Contracts
//!
//! Public operations carry **Requires**, **Ensures**, **Panics**, **Effects**
//! and **Termination** sections. The [`spec`] module holds total, panic-free
//! reference rules for locale lookup, plural selection and interpolation.
//! Kani proves `PluralRule::form` equal to the reference for every rule over a
//! bounded count range; the filesystem loaders and the thread-local render
//! context are covered by tests, not Kani.

pub use iron_foundation::error::{Error, Result};

pub mod spec;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use serde_json::{Map as JsonMap, Value as Json};

/// The plural rule a locale uses.
///
/// The rules are CLDR's integer rules for the locales the card names. A count
/// is made positive before the rule is applied, as CLDR's integer operand is,
/// and a missing count selects the `other` form. An unsupported language uses
/// the English rule.
///
/// ```
/// use iron_i18n::PluralRule;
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
    /// `en-US`, `en_US` and `en` all select [`PluralRule::English`]. An
    /// unsupported language selects English rather than guessing.
    ///
    /// ```
    /// use iron_i18n::PluralRule;
    /// assert_eq!(PluralRule::for_locale("en-US"), PluralRule::English);
    /// assert_eq!(PluralRule::for_locale("de"), PluralRule::English);
    /// ```
    ///
    /// # Requires
    ///
    /// Any locale string. An empty string is accepted.
    ///
    /// # Ensures
    ///
    /// The language subtag is the text before the first `-` or `_`, compared
    /// without ASCII case. The nine listed languages select their rule; every
    /// other language selects [`PluralRule::English`]. The result equals
    /// [`spec::locale_rule`].
    ///
    /// # Panics
    ///
    /// Never.
    ///
    /// # Effects
    ///
    /// None.
    ///
    /// # Termination
    ///
    /// Always; it scans the locale once.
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
    /// ```
    /// use iron_i18n::PluralRule;
    /// assert_eq!(PluralRule::English.form(1), "one");
    /// assert_eq!(PluralRule::English.form(0), "other");
    /// assert_eq!(PluralRule::Russian.form(21), "one");
    /// assert_eq!(PluralRule::Arabic.form(2), "two");
    /// ```
    ///
    /// # Requires
    ///
    /// Any `i64`, including `i64::MIN` and negative counts.
    ///
    /// # Ensures
    ///
    /// The count is made positive with `unsigned_abs` before the rule runs. A
    /// negative count selects the same form as its positive value. The result
    /// is an allowed form for the rule (see [`spec::allowed_forms`]) and equals
    /// [`spec::plural_form`] for every input. Kani checks a bounded count range
    /// because CBMC's 64-bit division encoding is slow for unbounded inputs.
    ///
    /// # Panics
    ///
    /// Never.
    ///
    /// # Effects
    ///
    /// None.
    ///
    /// # Termination
    ///
    /// Always; constant-time integer arithmetic.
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
/// ```
/// use iron_i18n::Translations;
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
    /// An empty default locale becomes `en`.
    ///
    /// ```
    /// use iron_i18n::Translations;
    /// assert_eq!(Translations::new("fr").default_locale(), "fr");
    /// assert_eq!(Translations::new("").default_locale(), "en");
    /// ```
    ///
    /// # Requires
    ///
    /// Any default locale string.
    ///
    /// # Ensures
    ///
    /// The result has no loaded locales. `default_locale()` is the given value,
    /// or `"en"` when the value is empty.
    ///
    /// # Panics
    ///
    /// Never.
    ///
    /// # Effects
    ///
    /// Allocates the catalog map and default locale string.
    ///
    /// # Termination
    ///
    /// Always.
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
    pub fn default_locale(&self) -> &str {
        &self.default_locale
    }

    /// The locale tree, when the locale has been loaded.
    pub fn locale(&self, locale: &str) -> Option<&Json> {
        self.locales.get(locale)
    }

    /// Every loaded locale, in sorted order.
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
    /// ```no_run
    /// # use iron_i18n::Translations;
    /// # fn main() -> iron_i18n::Result<()> {
    /// let mut translations = Translations::new("en");
    /// translations.load_file("fr", "config/locales/fr.json")?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Requires
    ///
    /// The caller permits reading `path`.
    ///
    /// # Ensures
    ///
    /// On `Ok`, the file's JSON object tree is merged into `locale` under the
    /// rules of [`Translations::load_str`]. On `Err`, the error kind is
    /// `template`, the message names the path, and the catalog is unchanged.
    ///
    /// # Panics
    ///
    /// Never.
    ///
    /// # Effects
    ///
    /// Reads `path`; modifies the catalog for `locale` on success.
    ///
    /// # Termination
    ///
    /// Always; reads one file.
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
    /// # use iron_i18n::Translations;
    /// let mut translations = Translations::new("en");
    /// let loaded = translations.load_dir("config/locales")?;
    /// println!("loaded {loaded} locale files");
    /// # Ok::<(), iron_i18n::Error>(())
    /// ```
    ///
    /// # Requires
    ///
    /// The caller permits reading `directory`.
    ///
    /// # Ensures
    ///
    /// Only `*.json` files are read, in sorted path order, with the file stem
    /// as the locale. On `Ok`, the count is the number of files read. On `Err`,
    /// the error kind is `template` and names the directory or file; files read
    /// before the failing one stay loaded.
    ///
    /// # Panics
    ///
    /// Never.
    ///
    /// # Effects
    ///
    /// Reads the directory and its JSON files; merges each loaded file.
    ///
    /// # Termination
    ///
    /// Always; reads each directory entry once.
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
    /// # Requires
    ///
    /// Any locale name and source string.
    ///
    /// # Ensures
    ///
    /// On `Ok`, `source` was a JSON object and its messages are recursively
    /// merged into `locale`; incoming messages win and unnamed keys keep their
    /// values. On `Err`, the error kind is `template` and the catalog is
    /// unchanged.
    ///
    /// # Panics
    ///
    /// Never.
    ///
    /// # Effects
    ///
    /// On success, changes the messages stored for `locale`.
    ///
    /// # Termination
    ///
    /// Always; work is bounded by the source length.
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
    /// # Requires
    ///
    /// Any locale name, dotted key and JSON message.
    ///
    /// # Ensures
    ///
    /// The message is stored at the path formed by the non-empty key segments.
    /// A non-object parent on the path is replaced by an object. An empty key
    /// changes nothing.
    ///
    /// # Panics
    ///
    /// Never.
    ///
    /// # Effects
    ///
    /// Changes the messages stored for `locale`.
    ///
    /// # Termination
    ///
    /// Always; the key has finitely many segments.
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
    /// `locale` is the default locale when `None` or empty. A locale
    /// without the key falls back to the default locale; a key in neither
    /// is an error that names the key and the requested locale.
    ///
    /// ```
    /// use iron_i18n::Translations;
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
    ///
    /// # Requires
    ///
    /// Any key, optional locale, optional count and variable map. `None` or an
    /// empty locale selects the default locale.
    ///
    /// # Ensures
    ///
    /// Lookup tries the requested locale (or the default locale), then the
    /// default locale when the requested one differs, then fails with a
    /// `template` error naming the key and requested locale. A pluralised
    /// message selects the rule's form for a present count, or `other` for a
    /// missing count, then falls back to `other` within the object. Messages
    /// interpolate `%{name}` and `%{count}`, with `%%` as a literal percent and
    /// unknown placeholders left as written.
    ///
    /// # Panics
    ///
    /// Never.
    ///
    /// # Effects
    ///
    /// None.
    ///
    /// # Termination
    ///
    /// Always; lookup and interpolation are linear in their inputs.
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
    /// # Requires
    ///
    /// Any key, optional locale, optional count, variable map and fallback.
    ///
    /// # Ensures
    ///
    /// Lookup order is requested locale (or the default locale), default
    /// locale, per-call `default`, then a `template` error naming the key and
    /// requested locale. Every found template follows the interpolation rules
    /// of [`Translations::translate`]. Missing plural forms fall back to
    /// `other` inside the message before any locale fallback.
    ///
    /// # Panics
    ///
    /// Never.
    ///
    /// # Effects
    ///
    /// None.
    ///
    /// # Termination
    ///
    /// Always; lookup and interpolation are linear in their inputs.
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
            return Ok(spec::interpolate(default, count, variables));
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
                let form = spec::selected_form(PluralRule::for_locale(locale), count);
                forms.get(form).or_else(|| forms.get("other"))?.as_str()?
            }
            _ => return None,
        };
        Some(spec::interpolate(template, count, variables))
    }
}

/// Translate with the render in progress.
///
/// This is the function a controller or a test calls when it is not in a
/// template; a template calls the `t` helper, which has the same current
/// locale. Calling it outside a render is an error rather than silently
/// using a locale no render asked for.
///
/// ```
/// # use std::sync::Arc;
/// # use iron_i18n::{translate, with_context, Translations};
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
/// # Requires
///
/// A render context from [`with_context`] for `Ok`. Any key, count and
/// variables. An empty or missing locale uses the render's locale.
///
/// # Ensures
///
/// Outside a render it returns a `template` error that names the key. Inside a
/// render it follows [`Translations::translate`] for the current locale and
/// translations.
///
/// # Panics
///
/// Never.
///
/// # Effects
///
/// Reads the thread-local render context.
///
/// # Termination
///
/// Always; linear in the key and message.
pub fn translate(
    key: &str,
    count: Option<i64>,
    variables: &JsonMap<String, Json>,
) -> Result<String> {
    translate_in(key, count, variables, None, None)
}

/// [`translate`] with a per-call locale and default.
///
/// A locale that is `None` or empty uses the render's locale; `default` is
/// tried after the render's default locale.
///
/// # Requires
///
/// A render context from [`with_context`] for `Ok`. Any key, count, variables,
/// locale and fallback.
///
/// # Ensures
///
/// Outside a render it returns a `template` error that names the key. Inside a
/// render it follows [`Translations::translate_in`] for the selected locale,
/// with the render's translations and default locale.
///
/// # Panics
///
/// Never.
///
/// # Effects
///
/// Reads the thread-local render context.
///
/// # Termination
///
/// Always; linear in the key and message.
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
pub fn missing_marker(key: &str) -> String {
    match current() {
        Some((_, locale)) => missing_marker_in(&locale, key),
        None => format!("translation missing: {key}"),
    }
}

/// [`missing_marker`] for a locale named by the call rather than the render.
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
/// # Requires
///
/// Any shared translations, locale string and closure.
///
/// # Ensures
///
/// `work` runs with the given translations and locale as the current render
/// context. The previous context is restored on normal return and on unwind,
/// so nested calls restore in order.
///
/// # Panics
///
/// Propagates a panic from `work` after restoring the previous context.
///
/// # Effects
///
/// Pushes a context on the thread-local stack, then pops it.
///
/// # Termination
///
/// When `work` terminates.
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

    fn temp_path(label: &str, extension: &str) -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        std::env::temp_dir().join(format!(
            "iron-i18n-{}-{label}-{:x}-{}.{extension}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos() as u64)
                .unwrap_or(0),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ))
    }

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
                (22, "few"),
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
            assert_eq!(PluralRule::for_locale(locale), *rule);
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
    fn negative_counts_use_the_absolute_value() {
        assert_eq!(PluralRule::English.form(-1), "one");
        assert_eq!(PluralRule::Russian.form(-21), "one");
        assert_eq!(PluralRule::Polish.form(-22), "few");
    }

    #[test]
    fn a_per_call_locale_and_default_are_honoured() {
        let translations = translations();
        let mut variables = JsonMap::new();
        variables.insert("name".to_string(), json!("Grace"));

        assert_eq!(
            translations
                .translate_in(Some("fr"), "greeting", None, &variables, Some("Bonjour"))
                .unwrap(),
            "Hello, Grace"
        );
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
        assert!(translations
            .translate(Some("fr"), "posts.empty", None, &JsonMap::new())
            .is_err());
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
        let mut translations = translations();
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
        assert_eq!(
            translations
                .translate(Some("en"), "unknown", None, &JsonMap::new())
                .unwrap(),
            "Hi %{missing}"
        );

        let mut values = JsonMap::new();
        values.insert("flag".to_string(), json!(true));
        values.insert("number".to_string(), json!(12));
        values.insert("nothing".to_string(), json!(null));
        translations.insert(
            "en",
            "values",
            "flag=%{flag} number=%{number} nothing=%{nothing}",
        );
        assert_eq!(
            translations
                .translate(Some("en"), "values", None, &values)
                .unwrap(),
            "flag=true number=12 nothing="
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
        assert_eq!(PluralRule::for_locale("de"), PluralRule::English);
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
        let path = temp_path("locale", "json");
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
    fn load_str_rejects_invalid_json() {
        let mut translations = Translations::new("en");
        let error = translations.load_str("en", "{").unwrap_err();
        assert_eq!(error.kind(), "template");
        assert!(error.message().contains("invalid locale JSON"));
    }

    #[test]
    fn load_dir_reads_every_json_catalog_and_ignores_other_files() {
        let directory = temp_path("catalogs", "dir");
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            directory.join("en.json"),
            r#"{"greeting":"Hello","nav":{"home":"Home"}}"#,
        )
        .unwrap();
        std::fs::write(
            directory.join("pl.json"),
            r#"{"posts":{"count":{"one":"%{count} post","few":"%{count} posty","many":"%{count} postów"}},"nav":{"posts":"Wpisy"}}"#,
        )
        .unwrap();
        std::fs::write(directory.join("notes.txt"), "ignore me").unwrap();

        let mut translations = Translations::new("en");
        let loaded = translations.load_dir(&directory).unwrap();
        assert_eq!(loaded, 2);
        assert_eq!(
            translations.locales().collect::<Vec<_>>(),
            ["en", "pl"],
            "files load in name order and the file stem is the locale"
        );
        assert_eq!(
            translations
                .translate(Some("pl"), "posts.count", Some(2), &JsonMap::new())
                .unwrap(),
            "2 posty"
        );
        assert_eq!(
            translations
                .translate(Some("pl"), "nav.posts", None, &JsonMap::new())
                .unwrap(),
            "Wpisy"
        );
        assert_eq!(
            translations
                .translate(Some("pl"), "nav.home", None, &JsonMap::new())
                .unwrap(),
            "Home",
            "a missing Polish message falls back to the default locale"
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn load_dir_reports_a_missing_directory() {
        let directory = temp_path("missing-dir", "dir");
        let mut translations = Translations::new("en");
        let error = translations.load_dir(&directory).unwrap_err();
        assert_eq!(error.kind(), "template");
        assert!(error.message().contains("locale directory"));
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
            let error = translate("missing", None, &JsonMap::new()).unwrap_err();
            assert!(error.message().contains("missing"));
            assert!(error.message().contains("fr"));
        });
        assert!(translate("greeting", None, &JsonMap::new()).is_err());
    }

    #[test]
    fn missing_markers_name_the_locale_when_known() {
        assert_eq!(
            missing_marker("posts.title"),
            "translation missing: posts.title"
        );
        assert_eq!(
            missing_marker_in("fr", "posts.title"),
            "translation missing: fr.posts.title"
        );
        let translations = Arc::new(translations());
        with_context(translations, "pl", || {
            assert_eq!(
                missing_marker("posts.title"),
                "translation missing: pl.posts.title"
            );
        });
    }

    #[test]
    fn insert_splits_dotted_keys_and_replaces_a_non_object_parent() {
        let mut translations = Translations::new("en");
        translations.insert("en", "nav.home", "Home");
        translations.insert("en", "nav", "Menu");
        assert_eq!(
            translations
                .translate(Some("en"), "nav", None, &JsonMap::new())
                .unwrap(),
            "Menu"
        );
        translations.insert("en", "nav.home", "Start");
        assert_eq!(
            translations
                .translate(Some("en"), "nav.home", None, &JsonMap::new())
                .unwrap(),
            "Start"
        );
    }
}
