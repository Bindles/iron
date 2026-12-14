//! A valid authenticator code is one-use, even inside its clock window.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use iron_auth_core::{totp_code, Auth, AuthConfig, CookieConfig, MemorySession, MemoryStore};

const PASSWORD: &str = "correct horse battery staple";

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

/// Register an account and confirm TOTP with a real current code.
async fn enrolled() -> (Auth, String, Vec<String>) {
    let auth = Auth::new(
        Arc::new(MemoryStore::new()),
        AuthConfig::default(),
        CookieConfig::default(),
    )
    .unwrap();
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let (secret, _uri) = auth.begin_totp(1).await.unwrap();
    let code = totp_code(&secret, now()).unwrap();
    let recovery = auth.confirm_totp(1, &code).await.unwrap();
    (auth, secret, recovery)
}

/// A fresh session that has passed the password step and is waiting for TOTP.
async fn challenge(auth: &Auth) -> MemorySession {
    let mut session = MemorySession::new();
    let sign_in = auth
        .sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();
    assert!(
        sign_in.totp_required,
        "the password step starts a challenge"
    );
    session
}

#[tokio::test]
async fn the_same_code_cannot_sign_in_twice() {
    let (auth, secret, _recovery) = enrolled().await;
    let code = totp_code(&secret, now()).unwrap();

    let mut first = challenge(&auth).await;
    auth.sign_in_totp(&code, None, &mut first).await.unwrap();

    let mut second = challenge(&auth).await;
    let error = auth
        .sign_in_totp(&code, None, &mut second)
        .await
        .unwrap_err();
    assert_eq!(
        error.status().as_u16(),
        422,
        "a replay is answered like a wrong code"
    );
    assert!(
        auth.current_user(&second).await.unwrap().is_none(),
        "the replay must not start a session"
    );
}

#[tokio::test]
async fn a_replay_costs_a_challenge_attempt() {
    let (auth, secret, _recovery) = enrolled().await;
    let code = totp_code(&secret, now()).unwrap();

    let mut first = challenge(&auth).await;
    auth.sign_in_totp(&code, None, &mut first).await.unwrap();

    let mut second = challenge(&auth).await;
    for _ in 0..5 {
        if let Err(error) = auth.sign_in_totp(&code, None, &mut second).await {
            if error.status().as_u16() == 429 {
                return;
            }
        }
    }
    panic!("a replayed code must spend the five-attempt challenge budget");
}

#[tokio::test]
async fn a_recovery_code_still_works_after_a_replay() {
    let (auth, secret, recovery) = enrolled().await;
    let code = totp_code(&secret, now()).unwrap();

    let mut first = challenge(&auth).await;
    auth.sign_in_totp(&code, None, &mut first).await.unwrap();

    let mut second = challenge(&auth).await;
    let error = auth
        .sign_in_totp(&code, None, &mut second)
        .await
        .unwrap_err();
    assert_eq!(error.status().as_u16(), 422);

    let mut third = challenge(&auth).await;
    auth.sign_in_totp(&recovery[0], None, &mut third)
        .await
        .unwrap();
    assert!(auth.current_user(&third).await.unwrap().is_some());
}

#[tokio::test]
async fn two_concurrent_replays_have_one_winner() {
    let (auth, secret, _recovery) = enrolled().await;
    let code = totp_code(&secret, now()).unwrap();
    let mut first = challenge(&auth).await;
    let mut second = challenge(&auth).await;

    let (left, right) = tokio::join!(
        auth.sign_in_totp(&code, None, &mut first),
        auth.sign_in_totp(&code, None, &mut second),
    );
    assert_eq!(
        usize::from(left.is_ok()) + usize::from(right.is_ok()),
        1,
        "one code, one session"
    );
}

#[tokio::test]
async fn a_used_code_cannot_disable_the_second_factor() {
    let (auth, secret, _recovery) = enrolled().await;
    let code = totp_code(&secret, now()).unwrap();

    let mut session = challenge(&auth).await;
    auth.sign_in_totp(&code, None, &mut session).await.unwrap();

    let error = auth.disable_totp(1, &code).await.unwrap_err();
    assert_eq!(error.status().as_u16(), 422);

    // The factor is still on: a fresh sign-in still asks for a code.
    let still_on = challenge(&auth).await;
    assert!(auth.current_user(&still_on).await.unwrap().is_none());
}
