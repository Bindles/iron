//! The demo's locale switch: `?locale=en` or `?locale=pl`.
//!
//! The list of locales is the catalog the view engine loaded at boot, so a
//! file added to `config/locales` is offered without a code change. The
//! choice is stored in the session, so every later page of the visit is in
//! that language. English is the default, and a locale the catalog does not
//! have leaves the current one alone rather than switching to a page of
//! missing translations.

use iron::prelude::*;

/// The locale a visitor starts in, and the one every lookup falls back to.
pub const DEFAULT: &str = "en";

/// Apply the request's locale to `ctx`, and store a valid choice.
///
/// A filter calls this once per action, before the action assigns anything,
/// so the page and the layout translate the same way. It also assigns the
/// switch's links, each with its display name and whether it is current.
pub fn apply(ctx: &mut Context) -> Result<()> {
    // Copy the name out of the params: the session write needs `ctx` mutably.
    let requested = ctx.param("locale").map(str::to_string);
    if let Some(requested) = requested {
        if is_supported(ctx, &requested) {
            ctx.session_mut().set("locale", requested);
        }
    }
    let locale = ctx
        .session()
        .get("locale")
        .map(str::to_string)
        .filter(|locale| is_supported(ctx, locale))
        .unwrap_or_else(|| DEFAULT.to_string());
    ctx.set_locale(locale.clone());

    let mut locales = Vec::new();
    for code in catalog(ctx) {
        locales.push(json!({
            "code": code,
            "label": label(&code),
            "active": code == locale,
        }));
    }
    ctx.assign("locales", json!(locales));
    Ok(())
}

/// Translate a message outside a render, for a flash message.
///
/// A message that is missing in the current locale falls back to the default
/// locale. A key that neither has returns the key, because a flash is not a
/// reason to fail a request that already succeeded.
pub fn translate(ctx: &Context, key: &str) -> String {
    let variables = serde_json::Map::new();
    ctx.state()
        .views
        .i18n()
        .translate(Some(ctx.locale()), key, None, &variables)
        .unwrap_or_else(|_| key.to_string())
}

/// Whether the engine loaded `locale`, or it is the default.
fn is_supported(ctx: &Context, locale: &str) -> bool {
    locale == DEFAULT
        || ctx
            .state()
            .views
            .i18n()
            .locales()
            .any(|loaded| loaded == locale)
}

/// The loaded locales, in name order, with the default always present.
fn catalog(ctx: &Context) -> Vec<String> {
    let mut codes: Vec<String> = ctx
        .state()
        .views
        .i18n()
        .locales()
        .map(str::to_string)
        .collect();
    if !codes.iter().any(|code| code == DEFAULT) {
        codes.push(DEFAULT.to_string());
    }
    codes.sort();
    codes
}

/// The name a switch link shows. A locale without a name shows its code.
fn label(code: &str) -> String {
    match code {
        "en" => "English".to_string(),
        "pl" => "Polski".to_string(),
        other => other.to_ascii_uppercase(),
    }
}
