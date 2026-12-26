//! Auth mail has plain-text and HTML parts, uses the shared i18n catalogs,
//! and keeps the action link in both parts for every token flow.

use std::sync::Arc;

use iron_auth_core::{
    Auth, AuthConfig, CookieConfig, Email, MailTranslations, MemoryMailer, MemorySession,
    MemoryStore,
};

const PASSWORD: &str = "correct horse battery staple";
const NEW_PASSWORD: &str = "a different correct horse battery";

fn fixture(config: AuthConfig) -> (Auth, MemoryMailer) {
    let mailer = MemoryMailer::new();
    let auth = Auth::new_with_mailer(
        Arc::new(MemoryStore::new()),
        config,
        CookieConfig::default(),
        Arc::new(mailer.clone()),
    )
    .unwrap();
    (auth, mailer)
}

async fn register(auth: &Auth) {
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
}

fn token(mail: &Email) -> String {
    mail.body
        .rsplit_once("token=")
        .expect("mail contains a token link")
        .1
        .split_whitespace()
        .next()
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn polish_mail_has_text_and_html_parts_and_escaped_app_name() {
    let (auth, mailer) = fixture(AuthConfig {
        app_name: "Notatki & Co".to_string(),
        locale: "pl-PL".to_string(),
        base_url: "https://notatki.example".to_string(),
        ..AuthConfig::default()
    });
    assert_eq!(auth.config().locale, "pl");
    register(&auth).await;
    auth.request_password_reset("ada@example.com")
        .await
        .unwrap();

    let mail = mailer.last_for("reset_password").expect("reset mail");
    assert_eq!(mail.purpose, "reset_password");
    assert_eq!(mail.subject, "Zresetuj hasło");
    assert!(mail
        .body
        .contains("Użyj tego linku, aby ustawić nowe hasło dla aplikacji Notatki & Co:"));
    assert!(mail
        .body
        .contains("https://notatki.example/auth/password/reset?token="));
    assert!(mail
        .body
        .contains("Jeśli ta wiadomość nie została przez Ciebie zamówiona"));
    let html = mail.html.as_deref().expect("the reset mail has HTML");
    assert!(html.starts_with("<!doctype html>"));
    assert!(html.contains("lang=\"pl\""));
    assert!(html.contains("Notatki &amp; Co"));
    assert!(html.contains("<a href=\"https://notatki.example/auth/password/reset?token="));
    assert!(html.contains("Ustaw nowe hasło"));
    assert!(!html.contains("{{"));

    let raw = token(&mail);
    auth.reset_password(&raw, NEW_PASSWORD, NEW_PASSWORD, &mut MemorySession::new())
        .await
        .unwrap();
    let notice = mailer.last_for("security").expect("security notice");
    assert_eq!(notice.purpose, "security");
    assert_eq!(notice.subject, "Twoje hasło zostało zresetowane");
    assert!(notice
        .body
        .contains("Hasło do Twojego konta w aplikacji Notatki & Co zostało zresetowane."));
    let html = notice.html.as_deref().expect("the notice has HTML");
    assert!(html.contains("lang=\"pl\""));
    assert!(html.contains("Notatki &amp; Co"));
    assert!(!html.contains("{{"));
}

#[tokio::test]
async fn every_link_flow_builds_text_and_html() {
    let (auth, mailer) = fixture(AuthConfig {
        confirmable: true,
        maximum_attempts: 1,
        base_url: "https://notes.example".to_string(),
        ..AuthConfig::default()
    });
    register(&auth).await;

    let confirmation = mailer.last_for("confirmation").expect("confirmation mail");
    assert_eq!(confirmation.subject, "Confirm your email");
    assert!(confirmation
        .body
        .contains("Confirm your email with this link for iron:"));
    let html = confirmation
        .html
        .as_deref()
        .expect("confirmation mail has HTML");
    assert!(html.contains("lang=\"en\""));
    assert!(html.contains("<a href=\"https://notes.example/auth/confirmation?token="));
    assert!(html.contains("Confirm your email"));
    auth.confirm(&token(&confirmation)).await.unwrap();

    auth.request_magic_link("ada@example.com").await.unwrap();
    let magic = mailer.last_for("magic_link").expect("magic link mail");
    assert_eq!(magic.subject, "Sign in to your account");
    assert!(magic.body.contains("Use this link to sign in to iron:"));
    let html = magic.html.as_deref().expect("magic link mail has HTML");
    assert!(html.contains("<a href=\"https://notes.example/auth/magic?token="));
    assert!(html.contains("Sign in"));

    let mut session = MemorySession::new();
    assert!(auth
        .sign_in(
            "ada@example.com",
            "a wrong password that is long enough",
            false,
            None,
            &mut session,
        )
        .await
        .is_err());
    auth.request_unlock("ada@example.com").await.unwrap();
    let unlock = mailer.last_for("unlock").expect("unlock mail");
    assert_eq!(unlock.subject, "Unlock your account");
    assert!(unlock
        .body
        .contains("Use this link to unlock your iron account:"));
    let html = unlock.html.as_deref().expect("unlock mail has HTML");
    assert!(html.contains("<a href=\"https://notes.example/auth/unlock?token="));

    auth.admin_request_password_reset("ada@example.com")
        .await
        .unwrap();
    let admin_reset = mailer.last_for("reset_password").expect("admin reset mail");
    assert_eq!(admin_reset.subject, "Reset your password");
    assert!(admin_reset
        .body
        .contains("An administrator started a password reset for iron:"));
    let html = admin_reset
        .html
        .as_deref()
        .expect("admin reset mail has HTML");
    assert!(html.contains("Choose a new password"));
    let notice = mailer
        .last_for("security")
        .expect("admin reset security notice");
    assert_eq!(notice.subject, "An administrator started a password reset");
    assert!(notice
        .body
        .contains("An administrator started a password reset for your iron account."));
    assert!(notice.html.is_some());
}

#[tokio::test]
async fn application_catalog_translates_and_falls_back_to_built_in_text() {
    let mailer = MemoryMailer::new();
    let mut catalogs = MailTranslations::new("en");
    catalogs
        .load_str(
            "fr",
            r#"{
              "auth": {
                "mail": {
                  "reset_password": {
                    "subject": "Réinitialisez votre mot de passe",
                    "lead": "Utilisez ce lien pour choisir un nouveau mot de passe pour %{app} :",
                    "action": "Choisir un nouveau mot de passe"
                  },
                  "action_note": "Si vous n'avez pas demandé ce message, ignorez-le."
                }
              }
            }"#,
        )
        .unwrap();
    let auth = Auth::new_with_mailer(
        Arc::new(MemoryStore::new()),
        AuthConfig {
            app_name: "Notes".to_string(),
            locale: "fr-CA".to_string(),
            base_url: "https://notes.example".to_string(),
            ..AuthConfig::default()
        },
        CookieConfig::default(),
        Arc::new(mailer.clone()),
    )
    .unwrap()
    .with_mail_translations(catalogs);
    assert_eq!(auth.config().locale, "fr");
    register(&auth).await;
    auth.request_password_reset("ada@example.com")
        .await
        .unwrap();

    let mail = mailer.last_for("reset_password").expect("reset mail");
    assert_eq!(mail.subject, "Réinitialisez votre mot de passe");
    assert!(mail
        .body
        .contains("Utilisez ce lien pour choisir un nouveau mot de passe pour Notes :"));
    assert!(mail.body.contains("Choisir un nouveau mot de passe"));
    assert!(mail
        .body
        .contains("Si vous n'avez pas demandé ce message, ignorez-le."));
    let html = mail.html.as_deref().expect("the reset mail has HTML");
    assert!(html.contains("lang=\"fr\""));
    assert!(html.contains("Choisir un nouveau mot de passe"));

    let raw = token(&mail);
    auth.reset_password(&raw, NEW_PASSWORD, NEW_PASSWORD, &mut MemorySession::new())
        .await
        .unwrap();
    let notice = mailer.last_for("security").expect("security notice");
    assert_eq!(notice.subject, "Your password was reset");
    assert!(notice
        .body
        .contains("The password for your Notes account was reset."));
}

#[tokio::test]
async fn application_catalog_overrides_a_built_in_locale_through_the_service() {
    let mailer = MemoryMailer::new();
    let mut catalogs = MailTranslations::new("en");
    catalogs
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
    let auth = Auth::new_with_mailer(
        Arc::new(MemoryStore::new()),
        AuthConfig {
            app_name: "Notatki".to_string(),
            locale: "pl".to_string(),
            base_url: "https://notatki.example".to_string(),
            ..AuthConfig::default()
        },
        CookieConfig::default(),
        Arc::new(mailer.clone()),
    )
    .unwrap()
    .with_mail_translations(catalogs);
    register(&auth).await;
    auth.request_password_reset("ada@example.com")
        .await
        .unwrap();

    let mail = mailer.last_for("reset_password").expect("reset mail");
    assert_eq!(mail.subject, "Ustaw nowe hasło");
    assert!(mail
        .body
        .contains("Użyj tego linku, aby ustawić nowe hasło dla aplikacji Notatki:"));
    assert!(mail.body.contains("Ustaw nowe hasło"));
    assert!(mail
        .html
        .as_deref()
        .expect("the reset mail has HTML")
        .contains("lang=\"pl\""));
}
