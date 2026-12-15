//! Internationalisation: `t()` with per-locale plural rules.
//!
//! This module re-exports the shared engine in the `iron-i18n` crate. The
//! contract is in `I18N.md` in the repository root.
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
//! ```
//! use iron_view::i18n::Translations;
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

pub use iron_i18n::{
    missing_marker, missing_marker_in, translate, translate_in, with_context, PluralRule,
    Translations,
};
