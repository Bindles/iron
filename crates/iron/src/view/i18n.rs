//! Internationalisation: `t()` with per-locale plural rules.
//!
//! The engine lives in the `iron-i18n` crate; this module exposes it through
//! iron's error type so existing applications keep the same API. The contract
//! is in `I18N.md` in the repository root.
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
//! ```
//! use iron::view::i18n::Translations;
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

use std::path::Path;
use std::sync::Arc;

use serde_json::{Map as JsonMap, Value as Json};

use crate::error::{Error, Result};

pub use iron_i18n::{missing_marker, missing_marker_in, PluralRule};

/// Convert a shared i18n error to iron's template error.
///
/// Every error `iron-i18n` produces is a template error (bad locale JSON,
/// unreadable catalog, or a missing message).
fn map_error(error: iron_i18n::Error) -> Error {
    Error::template(error.message())
}

/// A locale's messages, and the locale a lookup falls back to.
///
/// This is a handle to the shared `iron_i18n::Translations` engine. The
/// messages are kept as the JSON tree the locale file declared, so a
/// pluralised message stays an object of forms rather than a flattened set of
/// keys.
///
/// ```
/// use iron::view::i18n::Translations;
/// let translations = Translations::new("en");
/// assert_eq!(translations.default_locale(), "en");
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Translations {
    inner: Arc<iron_i18n::Translations>,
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
    /// use iron::view::i18n::Translations;
    /// assert_eq!(Translations::new("fr").default_locale(), "fr");
    /// assert_eq!(Translations::new("").default_locale(), "en");
    /// ```
    pub fn new(default_locale: impl Into<String>) -> Translations {
        Translations {
            inner: Arc::new(iron_i18n::Translations::new(default_locale)),
        }
    }

    /// The locale a missing message falls back to.
    pub fn default_locale(&self) -> &str {
        self.inner.default_locale()
    }

    /// The shared engine, for a subsystem that reads catalogs through `iron-i18n`.
    #[cfg(feature = "auth")]
    pub(crate) fn shared(&self) -> Arc<iron_i18n::Translations> {
        self.inner.clone()
    }

    /// The locale tree, when the locale has been loaded.
    pub fn locale(&self, locale: &str) -> Option<&Json> {
        self.inner.locale(locale)
    }

    /// Every loaded locale, in sorted order.
    pub fn locales(&self) -> impl Iterator<Item = &str> {
        self.inner.locales()
    }

    /// Load a locale's JSON tree from a file.
    ///
    /// The file holds the locale's messages, not a wrapper keyed by
    /// locale: `{"greeting": "Hello"}` for `en`, loaded as
    /// `load_file("en", "config/locales/en.json")`. A file that is not
    /// an object, or is not valid JSON, is a template error.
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
        Arc::make_mut(&mut self.inner)
            .load_file(locale, path)
            .map_err(map_error)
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
        Arc::make_mut(&mut self.inner)
            .load_dir(directory)
            .map_err(map_error)
    }

    /// Load a locale's JSON tree from a string.
    ///
    /// Loading the same locale twice merges the trees, so an application
    /// can keep one file per area the way Rails keeps several locale
    /// files; a later file replaces a message it names and leaves the
    /// others alone.
    pub fn load_str(&mut self, locale: &str, source: &str) -> Result<()> {
        Arc::make_mut(&mut self.inner)
            .load_str(locale, source)
            .map_err(map_error)
    }

    /// Insert one message, splitting `key` on dots.
    ///
    /// This is the programmatic form of a locale file, used by tests and
    /// by an application that builds its own translations. A key whose
    /// parent is a string replaces that string with an object.
    pub fn insert(&mut self, locale: &str, key: &str, message: impl Into<Json>) {
        Arc::make_mut(&mut self.inner).insert(locale, key, message);
    }

    /// Translate `key` for `locale`, selecting a plural form from
    /// `count` and interpolating `variables`.
    ///
    /// `locale` is the default locale when `None` or empty. A locale
    /// without the key falls back to the default locale; a key in neither
    /// is an error that names the key and the requested locale.
    ///
    /// ```
    /// use iron::view::i18n::Translations;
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
        self.inner
            .translate(locale, key, count, variables)
            .map_err(map_error)
    }

    /// [`translate`](Translations::translate) with a per-call fallback.
    ///
    /// The lookup order is the requested locale, then the default locale,
    /// then `default`; only when all three miss is the missing-translation
    /// error returned. `default` is a translation in its own right, so it
    /// interpolates `%{count}` and the variables like a locale message.
    pub fn translate_in(
        &self,
        locale: Option<&str>,
        key: &str,
        count: Option<i64>,
        variables: &JsonMap<String, Json>,
        defaults: &[&str],
        scopes: &[&str],
    ) -> Result<String> {
        self.inner
            .translate_in(locale, key, count, variables, defaults, scopes)
            .map_err(map_error)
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
pub fn translate(
    key: &str,
    count: Option<i64>,
    variables: &JsonMap<String, Json>,
) -> Result<String> {
    iron_i18n::translate(key, count, variables).map_err(map_error)
}

/// [`translate`] with a per-call locale and default.
///
/// A locale that is `None` or empty uses the render's locale; `default` is
/// tried after the render's default locale.
pub fn translate_in(
    key: &str,
    count: Option<i64>,
    variables: &JsonMap<String, Json>,
    locale: Option<&str>,
    defaults: &[&str],
    scopes: &[&str],
) -> Result<String> {
    iron_i18n::translate_in(key, count, variables, locale, defaults, scopes).map_err(map_error)
}

/// Run `work` with the render's translations and locale.
///
/// The previous context is restored even if `work` panics, and nested
/// calls restore in order, so a partial rendered inside a page sees the
/// page's locale and a failed render cannot leak its locale into the next
/// one.
///
/// ```
/// # use std::sync::Arc;
/// # use iron::view::i18n::{translate, with_context, Translations};
/// let translations = Arc::new(Translations::new("en"));
/// let missing = with_context(translations, "en", || {
///     translate("missing", None, &serde_json::Map::new()).is_err()
/// });
/// assert!(missing);
/// assert!(translate("missing", None, &serde_json::Map::new()).is_err());
/// ```
pub fn with_context<R>(
    translations: Arc<Translations>,
    locale: impl Into<String>,
    work: impl FnOnce() -> R,
) -> R {
    iron_i18n::with_context(translations.inner.clone(), locale, work)
}
