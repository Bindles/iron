//! Auth mail templates and translation catalogs.
//!
//! Every auth message has a plain-text body and an HTML body. The wording comes
//! from `iron-i18n` catalogs (`locales/auth/en.json` and `pl.json`), with an
//! optional application catalog laid over them; the layout comes from the
//! templates in `templates/auth/`. The language is
//! [`AuthConfig::locale`](crate::AuthConfig::locale); an unsupported built-in
//! locale falls back to English, as the shared i18n engine does.

use std::borrow::Cow;
use std::sync::OnceLock;

use iron_i18n::Translations;
use serde_json::{Map as JsonMap, Value as Json};

use crate::config::{normalize_locale, AuthConfig};
use crate::mailer::Email;
use crate::model::TokenPurpose;

const LAYOUT_HTML: &str = include_str!("../templates/auth/layout.html");
const ACTION_TEXT: &str = include_str!("../templates/auth/action.txt");
const ACTION_HTML: &str = include_str!("../templates/auth/action.html");
const NOTICE_TEXT: &str = include_str!("../templates/auth/notice.txt");
const NOTICE_HTML: &str = include_str!("../templates/auth/notice.html");
const CATALOG_EN: &str = include_str!("../locales/auth/en.json");
const CATALOG_PL: &str = include_str!("../locales/auth/pl.json");

/// The token-flow mails the service can send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinkPurpose {
    ResetPassword,
    AdminResetPassword,
    Confirmation,
    Unlock,
    MagicLink,
}

impl LinkPurpose {
    pub(crate) fn token_purpose(self) -> TokenPurpose {
        match self {
            LinkPurpose::ResetPassword | LinkPurpose::AdminResetPassword => {
                TokenPurpose::ResetPassword
            }
            LinkPurpose::Confirmation => TokenPurpose::Confirmation,
            LinkPurpose::Unlock => TokenPurpose::Unlock,
            LinkPurpose::MagicLink => TokenPurpose::MagicLink,
        }
    }

    fn email_purpose(self) -> &'static str {
        match self {
            LinkPurpose::ResetPassword | LinkPurpose::AdminResetPassword => "reset_password",
            LinkPurpose::Confirmation => "confirmation",
            LinkPurpose::Unlock => "unlock",
            LinkPurpose::MagicLink => "magic_link",
        }
    }

    const fn subject_key(self) -> &'static str {
        match self {
            LinkPurpose::ResetPassword | LinkPurpose::AdminResetPassword => {
                "auth.mail.reset_password.subject"
            }
            LinkPurpose::Confirmation => "auth.mail.confirmation.subject",
            LinkPurpose::Unlock => "auth.mail.unlock.subject",
            LinkPurpose::MagicLink => "auth.mail.magic_link.subject",
        }
    }

    const fn lead_key(self) -> &'static str {
        match self {
            LinkPurpose::ResetPassword => "auth.mail.reset_password.lead",
            LinkPurpose::AdminResetPassword => "auth.mail.reset_password.admin_lead",
            LinkPurpose::Confirmation => "auth.mail.confirmation.lead",
            LinkPurpose::Unlock => "auth.mail.unlock.lead",
            LinkPurpose::MagicLink => "auth.mail.magic_link.lead",
        }
    }

    const fn action_key(self) -> &'static str {
        match self {
            LinkPurpose::ResetPassword | LinkPurpose::AdminResetPassword => {
                "auth.mail.reset_password.action"
            }
            LinkPurpose::Confirmation => "auth.mail.confirmation.action",
            LinkPurpose::Unlock => "auth.mail.unlock.action",
            LinkPurpose::MagicLink => "auth.mail.magic_link.action",
        }
    }
}

/// The owner security notices the service can send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SecurityNotice {
    AdminResetPassword,
    PasswordReset,
    RecoveryCode,
}

impl SecurityNotice {
    const fn subject_key(self) -> &'static str {
        match self {
            SecurityNotice::AdminResetPassword => "auth.mail.security.admin_reset.subject",
            SecurityNotice::PasswordReset => "auth.mail.security.password_reset.subject",
            SecurityNotice::RecoveryCode => "auth.mail.security.recovery_code.subject",
        }
    }

    const fn body_key(self) -> &'static str {
        match self {
            SecurityNotice::AdminResetPassword => "auth.mail.security.admin_reset.body",
            SecurityNotice::PasswordReset => "auth.mail.security.password_reset.body",
            SecurityNotice::RecoveryCode => "auth.mail.security.recovery_code.body",
        }
    }
}

pub(crate) fn link_email(
    config: &AuthConfig,
    to: &str,
    link: LinkPurpose,
    url: &str,
    catalog: Option<&Translations>,
) -> Email {
    let locale = effective_locale(config, catalog);
    let variables = [("app", config.app_name.as_str())];
    let subject = translate(locale.as_ref(), catalog, link.subject_key(), &[]);
    let lead = translate(locale.as_ref(), catalog, link.lead_key(), &variables);
    let action = translate(locale.as_ref(), catalog, link.action_key(), &[]);
    let note = translate(locale.as_ref(), catalog, "auth.mail.action_note", &[]);
    let body = render_template(
        ACTION_TEXT,
        &[
            ("lead", lead.as_str()),
            ("action", action.as_str()),
            ("url", url),
            ("note", note.as_str()),
        ],
    );
    let escaped_lead = escape_html(&lead);
    let escaped_action = escape_html(&action);
    let escaped_url = escape_html(url);
    let escaped_note = escape_html(&note);
    let content = render_template(
        ACTION_HTML,
        &[
            ("lead", escaped_lead.as_ref()),
            ("action", escaped_action.as_ref()),
            ("url", escaped_url.as_ref()),
            ("note", escaped_note.as_ref()),
        ],
    );
    let html = html_message(locale.as_ref(), &subject, &content);
    Email {
        to: to.to_string(),
        subject,
        body,
        html: Some(html),
        purpose: link.email_purpose().to_string(),
    }
}

pub(crate) fn notice_email(
    config: &AuthConfig,
    to: &str,
    notice: SecurityNotice,
    catalog: Option<&Translations>,
) -> Email {
    let locale = effective_locale(config, catalog);
    let variables = [("app", config.app_name.as_str())];
    let subject = translate(locale.as_ref(), catalog, notice.subject_key(), &[]);
    let message = translate(locale.as_ref(), catalog, notice.body_key(), &variables);
    let body = render_template(NOTICE_TEXT, &[("body", message.as_str())]);
    let escaped_body = escape_html(&message);
    let escaped_app = escape_html(&config.app_name);
    let content = render_template(
        NOTICE_HTML,
        &[
            ("body", escaped_body.as_ref()),
            ("app_name", escaped_app.as_ref()),
        ],
    );
    let html = html_message(locale.as_ref(), &subject, &content);
    Email {
        to: to.to_string(),
        subject,
        body,
        html: Some(html),
        purpose: "security".to_string(),
    }
}

fn html_message(locale: &str, subject: &str, content: &str) -> String {
    let subject = escape_html(subject);
    render_template(
        LAYOUT_HTML,
        &[
            ("locale", locale),
            ("subject", subject.as_ref()),
            ("content", content),
        ],
    )
}

fn built_in() -> &'static Translations {
    static CATALOG: OnceLock<Translations> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let mut translations = Translations::new("en");
        translations
            .load_str("en", CATALOG_EN)
            .expect("the built-in auth mail English catalog is valid JSON");
        translations
            .load_str("pl", CATALOG_PL)
            .expect("the built-in auth mail Polish catalog is valid JSON");
        translations
    })
}

/// Build a catalog that starts with the built-in English and Polish mail text
/// and adds the `auth.mail` subtree of each locale in `application`.
///
/// Locales merge by language subtag (`fr-CA` under `fr`). Other application
/// messages are ignored, so a view catalog can be passed unchanged. A locale
/// without `auth.mail` messages adds no language. Keys absent from an
/// application locale fall back to the built-in text for that locale, then
/// English.
pub(crate) fn with_application_catalog(application: &Translations) -> Translations {
    let locales: Vec<String> = application.locales().map(str::to_string).collect();
    let mut merged = built_in().clone();
    for source_locale in locales {
        let Some(tree) = application.locale(&source_locale) else {
            continue;
        };
        let Some(mail) = tree
            .get("auth")
            .and_then(|auth| auth.get("mail"))
            .and_then(Json::as_object)
        else {
            continue;
        };
        if mail.is_empty() {
            continue;
        }
        let locale = normalize_locale(&source_locale);
        let mut auth = merged
            .locale(&locale)
            .and_then(|tree| tree.get("auth"))
            .and_then(Json::as_object)
            .cloned()
            .unwrap_or_default();
        let mut messages = auth
            .get("mail")
            .and_then(Json::as_object)
            .cloned()
            .unwrap_or_default();
        merge_json(&mut messages, mail);
        auth.insert("mail".to_string(), Json::Object(messages));
        merged.insert(&locale, "auth", Json::Object(auth));
    }
    merged
}

fn merge_json(target: &mut JsonMap<String, Json>, source: &JsonMap<String, Json>) {
    for (key, value) in source {
        match (target.get_mut(key), value) {
            (Some(Json::Object(existing)), Json::Object(incoming)) => {
                merge_json(existing, incoming)
            }
            _ => {
                target.insert(key.clone(), value.clone());
            }
        }
    }
}

/// The locale to use for one message: the requested locale when the catalog
/// has it, otherwise English. A language subtag already known to the catalog
/// is borrowed from the config, so the common path allocates no locale string.
fn effective_locale<'a>(config: &'a AuthConfig, catalog: Option<&Translations>) -> Cow<'a, str> {
    let requested = crate::config::normalize_locale_cow(&config.locale);
    let catalog = catalog.unwrap_or_else(|| built_in());
    if catalog.locale(&requested).is_some() {
        requested
    } else {
        Cow::Borrowed("en")
    }
}

fn translate(
    locale: &str,
    catalog: Option<&Translations>,
    key: &str,
    variables: &[(&str, &str)],
) -> String {
    let mut map = JsonMap::new();
    for (name, value) in variables {
        map.insert((*name).to_string(), Json::String((*value).to_string()));
    }
    catalog
        .unwrap_or_else(|| built_in())
        .translate(Some(locale), key, None, &map)
        .unwrap_or_else(|_| iron_i18n::missing_marker_in(locale, key))
}

fn render_template(template: &str, values: &[(&str, &str)]) -> String {
    let capacity = template.len() + values.iter().map(|(_, value)| value.len()).sum::<usize>();
    let mut rendered = String::with_capacity(capacity);
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        rendered.push_str(&rest[..start]);
        let placeholder = &rest[start + 2..];
        let Some(end) = placeholder.find("}}") else {
            rendered.push_str(&rest[start..]);
            return rendered;
        };
        let name = &placeholder[..end];
        match values.iter().find(|(key, _)| *key == name) {
            Some((_, value)) => rendered.push_str(value),
            None => {
                rendered.push_str("{{");
                rendered.push_str(name);
                rendered.push_str("}}");
            }
        }
        rest = &placeholder[end + 2..];
    }
    rendered.push_str(rest);
    rendered
}

fn escape_html(value: &str) -> Cow<'_, str> {
    if !value
        .bytes()
        .any(|byte| matches!(byte, b'&' | b'<' | b'>' | b'"' | b'\''))
    {
        return Cow::Borrowed(value);
    }
    let mut escaped = String::with_capacity(value.len() + 8);
    for character in value.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            other => escaped.push(other),
        }
    }
    Cow::Owned(escaped)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINKS: [LinkPurpose; 5] = [
        LinkPurpose::ResetPassword,
        LinkPurpose::AdminResetPassword,
        LinkPurpose::Confirmation,
        LinkPurpose::Unlock,
        LinkPurpose::MagicLink,
    ];
    const NOTICES: [SecurityNotice; 3] = [
        SecurityNotice::AdminResetPassword,
        SecurityNotice::PasswordReset,
        SecurityNotice::RecoveryCode,
    ];

    fn config(locale: &str, app_name: &str) -> AuthConfig {
        AuthConfig {
            app_name: app_name.to_string(),
            locale: locale.to_string(),
            ..AuthConfig::default()
        }
    }

    #[test]
    fn link_mail_has_text_and_html_with_escaped_app_name() {
        let url = "https://notes.example/auth/password/reset?token=abc&next=1";
        let email = link_email(
            &config("en", "Notes <&>"),
            "ada@example.com",
            LinkPurpose::ResetPassword,
            url,
            None,
        );
        assert_eq!(email.to, "ada@example.com");
        assert_eq!(email.subject, "Reset your password");
        assert_eq!(email.purpose, "reset_password");
        assert!(email
            .body
            .contains("Use this link to choose a new password for Notes <&>:"));
        assert!(email.body.contains(url));
        let html = email.html.as_deref().expect("an HTML part");
        assert!(html.starts_with("<!doctype html>"));
        assert!(html.contains("lang=\"en\""));
        assert!(html.contains("Notes &lt;&amp;&gt;"));
        assert!(html
            .contains("href=\"https://notes.example/auth/password/reset?token=abc&amp;next=1\""));
        assert!(html.contains("Choose a new password"));
        assert!(!html.contains("{{"));
        assert!(!email.body.contains("{{"));
    }

    #[test]
    fn admin_reset_link_keeps_the_admin_wording() {
        let email = link_email(
            &config("en", "Notes"),
            "ada@example.com",
            LinkPurpose::AdminResetPassword,
            "https://notes.example/auth/password/reset?token=abc",
            None,
        );
        assert_eq!(email.purpose, "reset_password");
        assert!(email
            .body
            .contains("An administrator started a password reset for Notes:"));
    }

    #[test]
    fn polish_catalog_translates_subject_and_both_parts() {
        let email = link_email(
            &config("pl-PL", "Notatki"),
            "ada@example.com",
            LinkPurpose::ResetPassword,
            "https://notatki.example/auth/password/reset?token=abc",
            None,
        );
        assert_eq!(email.subject, "Zresetuj hasło");
        assert!(email
            .body
            .contains("Użyj tego linku, aby ustawić nowe hasło dla aplikacji Notatki:"));
        assert!(email.body.contains("Ustaw nowe hasło:"));
        let html = email.html.as_deref().expect("an HTML part");
        assert!(html.contains("lang=\"pl\""));
        assert!(html.contains("Ustaw nowe hasło"));
        assert!(html.contains("Jeśli ta wiadomość nie została przez Ciebie zamówiona"));
    }

    #[test]
    fn every_built_in_message_renders_in_english_and_polish() {
        let url = "https://notes.example/auth/path?token=abc&x=1";
        for locale in ["en", "pl"] {
            for link in LINKS {
                let email = link_email(
                    &config(locale, "Notes & Co"),
                    "ada@example.com",
                    link,
                    url,
                    None,
                );
                let html = email.html.as_deref().expect("an HTML part");
                assert!(
                    !email.subject.contains("translation missing"),
                    "{locale} {link:?} subject"
                );
                assert!(
                    !email.body.contains("translation missing"),
                    "{locale} {link:?} body"
                );
                assert!(
                    !html.contains("translation missing"),
                    "{locale} {link:?} html"
                );
                assert!(email.body.contains("token=abc"), "{locale} {link:?}");
                assert!(
                    html.contains("href=\"https://notes.example/auth/path?token=abc&amp;x=1\""),
                    "{locale} {link:?} html link"
                );
                assert!(
                    html.contains(&format!("lang=\"{locale}\"")),
                    "{locale} {link:?}"
                );
                assert!(!html.contains("{{"), "{locale} {link:?}");
                assert!(html.contains("Notes &amp; Co"), "{locale} {link:?}");
            }
            for notice in NOTICES {
                let email = notice_email(
                    &config(locale, "Notes & Co"),
                    "ada@example.com",
                    notice,
                    None,
                );
                let html = email.html.as_deref().expect("an HTML part");
                assert!(
                    !email.subject.contains("translation missing"),
                    "{locale} {notice:?} subject"
                );
                assert!(
                    !email.body.contains("translation missing"),
                    "{locale} {notice:?} body"
                );
                assert!(
                    !html.contains("translation missing"),
                    "{locale} {notice:?} html"
                );
                assert_eq!(email.purpose, "security");
                assert!(email.body.contains("Notes & Co"), "{locale} {notice:?}");
                assert!(html.contains("Notes &amp; Co"), "{locale} {notice:?}");
                assert!(
                    html.contains(&format!("lang=\"{locale}\"")),
                    "{locale} {notice:?}"
                );
                assert!(!html.contains("{{"), "{locale} {notice:?}");
            }
        }
    }

    #[test]
    fn locale_spellings_share_the_same_language_subtag() {
        for (input, html_lang, subject) in [
            ("PL", "pl", "Zresetuj hasło"),
            ("pl-PL", "pl", "Zresetuj hasło"),
            (" pl ", "pl", "Zresetuj hasło"),
            ("", "en", "Reset your password"),
        ] {
            let email = link_email(
                &config(input, "Notatki"),
                "ada@example.com",
                LinkPurpose::ResetPassword,
                "https://notatki.example/auth/password/reset?token=abc",
                None,
            );
            assert_eq!(email.subject, subject, "locale {input:?}");
            let html = email.html.as_deref().expect("an HTML part");
            assert!(
                html.contains(&format!("lang=\"{html_lang}\"")),
                "locale {input:?}"
            );
        }
    }

    #[test]
    fn an_unsupported_locale_falls_back_to_english() {
        let email = link_email(
            &config("de", "Notizen"),
            "ada@example.com",
            LinkPurpose::Confirmation,
            "https://notizen.example/auth/confirmation?token=abc",
            None,
        );
        assert_eq!(email.subject, "Confirm your email");
        assert!(email
            .body
            .contains("Confirm your email with this link for Notizen:"));
        assert!(email
            .html
            .as_deref()
            .expect("an HTML part")
            .contains("lang=\"en\""));
    }

    #[test]
    fn custom_catalog_translates_its_locale_and_missing_keys_fall_back() {
        let mut custom = Translations::new("en");
        custom
            .load_str(
                "fr-CA",
                r#"{
                  "nav": {"home": "Accueil"},
                  "auth": {
                    "mail": {
                      "reset_password": {
                        "subject": "Réinitialisez votre mot de passe",
                        "lead": "Utilisez ce lien pour choisir un nouveau mot de passe pour %{app} :",
                        "action": "Choisir un nouveau mot de passe"
                      }
                    }
                  }
                }"#,
            )
            .unwrap();
        let catalog = with_application_catalog(&custom);
        let french = catalog.locale("fr").expect("the French catalog is merged");
        assert!(french.get("nav").is_none());
        let email = link_email(
            &config("fr", "Notes & Co"),
            "ada@example.com",
            LinkPurpose::ResetPassword,
            "https://notes.example/reset?token=abc",
            Some(&catalog),
        );
        assert_eq!(email.subject, "Réinitialisez votre mot de passe");
        assert!(email
            .body
            .contains("Utilisez ce lien pour choisir un nouveau mot de passe pour Notes & Co :"));
        assert!(email.body.contains("Choisir un nouveau mot de passe"));
        assert!(email
            .body
            .contains("If you did not ask for this message, you can ignore it."));
        let html = email.html.as_deref().expect("an HTML part");
        assert!(html.contains("lang=\"fr\""));
        assert!(html.contains("Choisir un nouveau mot de passe"));
        assert!(html.contains("Notes &amp; Co"));

        let notice = notice_email(
            &config("fr", "Notes & Co"),
            "ada@example.com",
            SecurityNotice::PasswordReset,
            Some(&catalog),
        );
        assert_eq!(notice.subject, "Your password was reset");
    }

    #[test]
    fn application_catalog_overlays_one_built_in_locale_key_at_a_time() {
        let mut custom = Translations::new("en");
        custom
            .load_str(
                "pl",
                r#"{
                  "auth": {
                    "mail": {
                      "reset_password": {
                        "subject": "Ustaw nowe hasło"
                      }
                    }
                  }
                }"#,
            )
            .unwrap();
        let catalog = with_application_catalog(&custom);
        let email = link_email(
            &config("pl", "Notatki"),
            "ada@example.com",
            LinkPurpose::ResetPassword,
            "https://notatki.example/reset?token=abc",
            Some(&catalog),
        );
        assert_eq!(email.subject, "Ustaw nowe hasło");
        assert!(email
            .body
            .contains("Użyj tego linku, aby ustawić nowe hasło dla aplikacji Notatki:"));
        assert!(email.body.contains("Ustaw nowe hasło"));
        assert!(email
            .body
            .contains("Jeśli ta wiadomość nie została przez Ciebie zamówiona"));

        let untouched = link_email(
            &config("pl", "Notatki"),
            "ada@example.com",
            LinkPurpose::ResetPassword,
            "https://notatki.example/reset?token=abc",
            None,
        );
        assert_eq!(untouched.subject, "Zresetuj hasło");
    }

    #[test]
    fn regional_and_base_application_locales_merge_under_one_subtag() {
        let mut custom = Translations::new("en");
        custom
            .load_str(
                "fr",
                r#"{"auth":{"mail":{"reset_password":{"subject":"Sujet"}}}}"#,
            )
            .unwrap();
        custom
            .load_str(
                "fr-CA",
                r#"{"auth":{"mail":{"confirmation":{"subject":"Confirmer"}}}}"#,
            )
            .unwrap();
        let catalog = with_application_catalog(&custom);
        let reset = link_email(
            &config("fr", "Notes"),
            "ada@example.com",
            LinkPurpose::ResetPassword,
            "https://notes.example/reset?token=abc",
            Some(&catalog),
        );
        assert_eq!(reset.subject, "Sujet");
        assert!(reset
            .body
            .contains("Use this link to choose a new password for Notes:"));
        let confirmation = link_email(
            &config("fr", "Notes"),
            "ada@example.com",
            LinkPurpose::Confirmation,
            "https://notes.example/confirmation?token=abc",
            Some(&catalog),
        );
        assert_eq!(confirmation.subject, "Confirmer");
    }

    #[test]
    fn a_locale_without_auth_mail_messages_adds_no_language() {
        let mut custom = Translations::new("en");
        custom
            .load_str(
                "de",
                r#"{
                  "nav": {"home": "Start"},
                  "auth": {"views": {"login": "Anmelden"}}
                }"#,
            )
            .unwrap();
        let catalog = with_application_catalog(&custom);
        assert!(catalog.locale("de").is_none());
        let email = link_email(
            &config("de", "Notizen"),
            "ada@example.com",
            LinkPurpose::ResetPassword,
            "https://notizen.example/reset?token=abc",
            Some(&catalog),
        );
        assert_eq!(email.subject, "Reset your password");
        assert!(email
            .body
            .contains("Use this link to choose a new password for Notizen:"));
        assert!(!email.body.contains("translation missing"));
        assert!(email
            .html
            .as_deref()
            .expect("an HTML part")
            .contains("lang=\"en\""));
    }

    #[test]
    fn security_notice_has_html_and_escapes_the_app_name() {
        let email = notice_email(
            &config("en", "<Notes>"),
            "ada@example.com",
            SecurityNotice::PasswordReset,
            None,
        );
        assert_eq!(email.subject, "Your password was reset");
        assert_eq!(email.purpose, "security");
        assert!(email
            .body
            .contains("The password for your <Notes> account was reset."));
        let html = email.html.as_deref().expect("an HTML part");
        assert!(html.contains("&lt;Notes&gt;"));
        assert!(html.contains("Your password was reset"));
        assert!(!html.contains("<Notes>"));
        assert!(!html.contains("{{"));
    }

    #[test]
    fn debug_redacts_both_bodies() {
        let email = link_email(
            &config("en", "Notes"),
            "ada@example.com",
            LinkPurpose::MagicLink,
            "https://notes.example/auth/magic?token=secret-token",
            None,
        );
        let debug = format!("{email:?}");
        assert!(!debug.contains("secret-token"));
        assert!(debug.contains("[redacted]"));
    }

    #[test]
    fn escape_html_handles_every_entity() {
        assert_eq!(
            escape_html("&<>\"' plain").as_ref(),
            "&amp;&lt;&gt;&quot;&#39; plain"
        );
        assert!(matches!(escape_html("plain text"), Cow::Borrowed(_)));
    }

    #[test]
    fn render_template_does_not_expand_placeholders_from_values() {
        let rendered = render_template(
            "{{lead}}",
            &[("lead", "{{action}}"), ("action", "expanded")],
        );
        assert_eq!(rendered, "{{action}}");
    }

    /// Manual release microbenchmark of one reset link and one security notice.
    ///
    /// Run with:
    /// `cargo test --release -p iron-auth-core --lib benchmark_auth_mail_render -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn benchmark_auth_mail_render() {
        let config = config("en", "Notes & Co");
        let url = "https://notes.example/auth/password/reset?token=abcdef0123456789";
        let iterations = 300_000;
        for round in 0..3 {
            let start = std::time::Instant::now();
            for _ in 0..iterations {
                std::hint::black_box(link_email(
                    &config,
                    "ada@example.com",
                    LinkPurpose::ResetPassword,
                    url,
                    None,
                ));
            }
            println!(
                "link round {round}: {:.1} ns/op",
                start.elapsed().as_nanos() as f64 / f64::from(iterations)
            );
            let start = std::time::Instant::now();
            for _ in 0..iterations {
                std::hint::black_box(notice_email(
                    &config,
                    "ada@example.com",
                    SecurityNotice::PasswordReset,
                    None,
                ));
            }
            println!(
                "notice round {round}: {:.1} ns/op",
                start.elapsed().as_nanos() as f64 / f64::from(iterations)
            );
        }
    }
}
