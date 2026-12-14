//! One-time tokens are accepted exactly once, only before they expire, and
//! only for the purpose that minted them.
//!
//! These are properties, not flow tests: the same rules run through the public
//! service and the store for every purpose that mints a link.

use std::sync::Arc;
use std::time::Duration;

use iron_auth_core::{
    Auth, AuthConfig, AuthStore, AuthToken, CookieConfig, Email, MemoryMailer, MemorySession,
    MemoryStore, TokenPurpose,
};

const PASSWORD: &str = "correct horse battery staple";
const NEW_PASSWORD: &str = "a different correct horse battery";

fn fixture(config: AuthConfig) -> (Auth, MemoryMailer) {
    let store = Arc::new(MemoryStore::new());
    let mailer = MemoryMailer::new();
    let auth = Auth::new_with_mailer(
        store,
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
async fn a_reset_token_is_accepted_exactly_once() {
    let (auth, mailer) = fixture(AuthConfig::default());
    register(&auth).await;
    auth.request_password_reset("ada@example.com")
        .await
        .unwrap();
    let raw = token(&mailer.last_for("reset_password").expect("reset mail"));

    auth.reset_password(&raw, NEW_PASSWORD, NEW_PASSWORD, &mut MemorySession::new())
        .await
        .unwrap();
    let replay = auth
        .reset_password(&raw, NEW_PASSWORD, NEW_PASSWORD, &mut MemorySession::new())
        .await
        .unwrap_err();
    assert_eq!(replay.status().as_u16(), 422);
}

#[tokio::test]
async fn a_confirmation_token_is_accepted_exactly_once() {
    let (auth, mailer) = fixture(AuthConfig {
        confirmable: true,
        ..AuthConfig::default()
    });
    register(&auth).await;
    let raw = token(&mailer.last_for("confirmation").expect("confirmation mail"));

    let user = auth.confirm(&raw).await.unwrap();
    assert!(user.confirmed);

    let replay = auth.confirm(&raw).await.unwrap_err();
    assert_eq!(replay.status().as_u16(), 422);
}

#[tokio::test]
async fn a_magic_link_is_accepted_exactly_once() {
    let (auth, mailer) = fixture(AuthConfig::default());
    register(&auth).await;
    auth.request_magic_link("ada@example.com").await.unwrap();
    let raw = token(&mailer.last_for("magic_link").expect("magic mail"));

    auth.magic_sign_in(&raw, false, None, &mut MemorySession::new())
        .await
        .unwrap();
    let replay = auth
        .magic_sign_in(&raw, false, None, &mut MemorySession::new())
        .await
        .unwrap_err();
    assert_eq!(replay.status().as_u16(), 422);
}

#[tokio::test]
async fn an_expired_token_is_refused() {
    let (auth, mailer) = fixture(AuthConfig {
        reset_within: Duration::ZERO,
        ..AuthConfig::default()
    });
    register(&auth).await;
    auth.request_password_reset("ada@example.com")
        .await
        .unwrap();
    let raw = token(&mailer.last_for("reset_password").expect("reset mail"));

    let expired = auth
        .reset_password(&raw, NEW_PASSWORD, NEW_PASSWORD, &mut MemorySession::new())
        .await
        .unwrap_err();
    assert_eq!(expired.status().as_u16(), 422);
}

#[tokio::test]
async fn a_token_is_bound_to_its_purpose() {
    let (auth, mailer) = fixture(AuthConfig {
        confirmable: true,
        ..AuthConfig::default()
    });
    register(&auth).await;

    auth.request_password_reset("ada@example.com")
        .await
        .unwrap();
    let reset = token(&mailer.last_for("reset_password").expect("reset mail"));

    // A reset link is not a confirmation link and not a magic link.
    let as_confirmation = auth.confirm(&reset).await.unwrap_err();
    assert_eq!(as_confirmation.status().as_u16(), 422);
    let as_magic = auth
        .magic_sign_in(&reset, false, None, &mut MemorySession::new())
        .await
        .unwrap_err();
    assert_eq!(as_magic.status().as_u16(), 422);

    let confirmation = token(&mailer.last_for("confirmation").expect("confirmation mail"));
    let as_reset = auth
        .reset_password(
            &confirmation,
            NEW_PASSWORD,
            NEW_PASSWORD,
            &mut MemorySession::new(),
        )
        .await
        .unwrap_err();
    assert_eq!(as_reset.status().as_u16(), 422);
}

#[tokio::test]
async fn two_concurrent_consumes_have_one_winner() {
    let (auth, mailer) = fixture(AuthConfig::default());
    register(&auth).await;
    auth.request_password_reset("ada@example.com")
        .await
        .unwrap();
    let raw = token(&mailer.last_for("reset_password").expect("reset mail"));

    let mut first = MemorySession::new();
    let mut second = MemorySession::new();
    let (first, second) = tokio::join!(
        auth.reset_password(&raw, NEW_PASSWORD, NEW_PASSWORD, &mut first),
        auth.reset_password(&raw, NEW_PASSWORD, NEW_PASSWORD, &mut second),
    );
    assert!(
        first.is_ok() ^ second.is_ok(),
        "exactly one concurrent reset must win"
    );
}

#[tokio::test]
async fn every_one_time_purpose_consumes_once_in_the_store() {
    let store = MemoryStore::new();
    let far_future = "9999-12-31 23:59:59".to_string();
    for purpose in [
        TokenPurpose::ResetPassword,
        TokenPurpose::Confirmation,
        TokenPurpose::Unlock,
        TokenPurpose::MagicLink,
    ] {
        let digest = format!("digest-{}", purpose.as_str());
        store
            .replace_tokens(
                1,
                purpose,
                &[AuthToken::new(
                    1,
                    purpose,
                    digest.clone(),
                    far_future.clone(),
                )],
            )
            .await
            .unwrap();
        assert!(
            store
                .consume_token(&digest, purpose)
                .await
                .unwrap()
                .is_some(),
            "the first consume of {purpose:?} wins"
        );
        assert!(
            store
                .consume_token(&digest, purpose)
                .await
                .unwrap()
                .is_none(),
            "the second consume of {purpose:?} loses"
        );
    }
}

#[tokio::test]
async fn a_digest_is_invisible_to_another_purpose() {
    let store = MemoryStore::new();
    store
        .replace_tokens(
            1,
            TokenPurpose::ResetPassword,
            &[AuthToken::new(
                1,
                TokenPurpose::ResetPassword,
                "shared-digest".to_string(),
                "9999-12-31 23:59:59".to_string(),
            )],
        )
        .await
        .unwrap();

    assert!(store
        .consume_token("shared-digest", TokenPurpose::Confirmation)
        .await
        .unwrap()
        .is_none());
    assert!(store
        .consume_token("shared-digest", TokenPurpose::ResetPassword)
        .await
        .unwrap()
        .is_some());
}
