//! The core store contract over iron's `Database`.
//!
//! These checks run against the public `IronStore`, not the old auth service.
//! They prove the compound rules the core relies on: duplicate emails fail,
//! remember tokens are revoked with a password or a lockout, an email change
//! revokes address proofs but keeps remembered browsers, and a token can be
//! consumed exactly once.

use iron::auth::{migrations, IronStore};
use iron::orm::Database;
use iron_auth_core::{AuthStore, AuthToken, AuthUser, StoreError, TokenPurpose, Totp, UserPatch};

const WHEN: &str = "2026-12-10 00:00:00";
const NEVER: &str = "2999-01-01 00:00:00";

async fn migrated() -> IronStore {
    let db = Database::memory();
    db.migrate(&migrations()).await.unwrap();
    IronStore::new(db)
}

fn user(email: &str) -> AuthUser {
    AuthUser {
        email: email.to_string(),
        encrypted_password: "argon2-hash".to_string(),
        confirmed_at: WHEN.to_string(),
        created_at: WHEN.to_string(),
        updated_at: WHEN.to_string(),
        ..AuthUser::default()
    }
}

fn token(purpose: TokenPurpose, digest: &str) -> AuthToken {
    AuthToken::new(1, purpose, digest.to_string(), NEVER.to_string())
}

#[tokio::test]
async fn users_round_trip_and_duplicate_emails_fail() {
    let store = migrated().await;
    let saved = store.insert_user(user("ada@example.com")).await.unwrap();
    assert_eq!(saved.id, Some(1));
    assert_eq!(saved.email, "ada@example.com");

    let found = store.find_user_by_id(1).await.unwrap().unwrap();
    assert_eq!(found.email, "ada@example.com");
    assert_eq!(
        store
            .find_user_by_email("ada@example.com")
            .await
            .unwrap()
            .unwrap()
            .id,
        Some(1)
    );
    assert_eq!(
        store
            .insert_user(user("ada@example.com"))
            .await
            .unwrap_err(),
        StoreError::DuplicateEmail
    );

    store
        .update_user(
            1,
            UserPatch {
                session_version: Some(2),
                failed_attempts: Some(3),
                ..UserPatch::default()
            },
        )
        .await
        .unwrap();
    let updated = store.find_user_by_id(1).await.unwrap().unwrap();
    assert_eq!(updated.session_version, 2);
    assert_eq!(updated.failed_attempts, 3);

    let rejected = store
        .update_user(
            1,
            UserPatch {
                encrypted_password: Some("other-hash".to_string()),
                ..UserPatch::default()
            },
        )
        .await
        .unwrap_err();
    assert_eq!(
        rejected,
        StoreError::Conflict("use set_password for password changes")
    );
    assert_eq!(
        store
            .find_user_by_id(1)
            .await
            .unwrap()
            .unwrap()
            .encrypted_password,
        "argon2-hash"
    );
}

#[tokio::test]
async fn tokens_are_found_counted_and_consumed_once() {
    let store = migrated().await;
    store.insert_user(user("ada@example.com")).await.unwrap();
    let reset = token(TokenPurpose::ResetPassword, "reset-digest");
    store
        .replace_tokens(
            1,
            TokenPurpose::ResetPassword,
            &[reset.clone(), token(TokenPurpose::ResetPassword, "reset-2")],
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .count_tokens(1, TokenPurpose::ResetPassword)
            .await
            .unwrap(),
        2
    );
    assert_eq!(
        store
            .find_token("reset-digest", TokenPurpose::ResetPassword)
            .await
            .unwrap()
            .unwrap()
            .user_id,
        1
    );
    assert!(store
        .consume_token("reset-digest", TokenPurpose::ResetPassword)
        .await
        .unwrap()
        .is_some());
    assert!(store
        .consume_token("reset-digest", TokenPurpose::ResetPassword)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        store
            .count_tokens(1, TokenPurpose::ResetPassword)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        store
            .delete_tokens(1, TokenPurpose::ResetPassword)
            .await
            .unwrap(),
        1
    );
    store
        .replace_tokens(1, TokenPurpose::ResetPassword, &[reset])
        .await
        .unwrap();
    store
        .replace_tokens(1, TokenPurpose::ResetPassword, &[])
        .await
        .unwrap();
    assert_eq!(
        store
            .count_tokens(1, TokenPurpose::ResetPassword)
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn sign_in_password_and_lockout_manage_remember_tokens() {
    let store = migrated().await;
    store.insert_user(user("ada@example.com")).await.unwrap();
    store
        .record_sign_in(
            1,
            UserPatch {
                sign_in_count: Some(1),
                current_sign_in_at: Some(WHEN.to_string()),
                current_sign_in_ip: Some("203.0.113.7".to_string()),
                ..UserPatch::default()
            },
            Some(token(TokenPurpose::Remember, "remember-1")),
        )
        .await
        .unwrap();
    let signed_in = store.find_user_by_id(1).await.unwrap().unwrap();
    assert_eq!(signed_in.sign_in_count, 1);
    assert_eq!(signed_in.current_sign_in_ip, "203.0.113.7");
    assert_eq!(
        store.count_tokens(1, TokenPurpose::Remember).await.unwrap(),
        1
    );

    store
        .set_password(
            1,
            UserPatch {
                encrypted_password: Some("new-hash".to_string()),
                session_version: Some(2),
                ..UserPatch::default()
            },
        )
        .await
        .unwrap();
    let changed = store.find_user_by_id(1).await.unwrap().unwrap();
    assert_eq!(changed.encrypted_password, "new-hash");
    assert_eq!(changed.session_version, 2);
    assert_eq!(
        store.count_tokens(1, TokenPurpose::Remember).await.unwrap(),
        0
    );

    store
        .record_sign_in(
            1,
            UserPatch {
                sign_in_count: Some(2),
                ..UserPatch::default()
            },
            Some(token(TokenPurpose::Remember, "remember-2")),
        )
        .await
        .unwrap();
    store
        .lock_account(
            1,
            UserPatch {
                failed_attempts: Some(5),
                locked_at: Some(WHEN.to_string()),
                ..UserPatch::default()
            },
        )
        .await
        .unwrap();
    assert!(store.find_user_by_id(1).await.unwrap().unwrap().locked());
    assert_eq!(
        store.count_tokens(1, TokenPurpose::Remember).await.unwrap(),
        0
    );
}

#[tokio::test]
async fn email_change_revokes_address_proofs_but_keeps_remember_tokens() {
    let store = migrated().await;
    store.insert_user(user("ada@example.com")).await.unwrap();
    store
        .replace_tokens(
            1,
            TokenPurpose::ResetPassword,
            &[token(TokenPurpose::ResetPassword, "reset-digest")],
        )
        .await
        .unwrap();
    store
        .replace_tokens(
            1,
            TokenPurpose::Remember,
            &[token(TokenPurpose::Remember, "remember-digest")],
        )
        .await
        .unwrap();
    store
        .change_email(
            1,
            UserPatch {
                email: Some("grace@example.com".to_string()),
                ..UserPatch::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        store.find_user_by_id(1).await.unwrap().unwrap().email,
        "grace@example.com"
    );
    assert_eq!(
        store
            .count_tokens(1, TokenPurpose::ResetPassword)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        store.count_tokens(1, TokenPurpose::Remember).await.unwrap(),
        1
    );
}

#[cfg(feature = "sqlite")]
#[tokio::test]
async fn a_failed_token_replace_rolls_back_the_first_insert() {
    let db = Database::sqlite_memory().unwrap();
    db.migrate(&migrations()).await.unwrap();
    let store = IronStore::new(db);
    store.insert_user(user("ada@example.com")).await.unwrap();

    let first = token(TokenPurpose::ResetPassword, "same-digest");
    let second = token(TokenPurpose::ResetPassword, "same-digest");
    let error = store
        .replace_tokens(1, TokenPurpose::ResetPassword, &[first, second])
        .await
        .unwrap_err();
    assert!(matches!(error, StoreError::Conflict(_)));
    assert_eq!(
        store
            .count_tokens(1, TokenPurpose::ResetPassword)
            .await
            .unwrap(),
        0,
        "the first insert rolled back"
    );
}

#[tokio::test]
async fn totp_rows_upsert_by_user() {
    let store = migrated().await;
    store.insert_user(user("ada@example.com")).await.unwrap();
    assert!(store.find_totp(1).await.unwrap().is_none());
    store
        .upsert_totp(Totp {
            user_id: 1,
            secret: "FIRST".to_string(),
            ..Totp::default()
        })
        .await
        .unwrap();
    assert_eq!(store.find_totp(1).await.unwrap().unwrap().secret, "FIRST");
    store
        .upsert_totp(Totp {
            user_id: 1,
            secret: "SECOND".to_string(),
            enabled_at: WHEN.to_string(),
            ..Totp::default()
        })
        .await
        .unwrap();
    let row = store.find_totp(1).await.unwrap().unwrap();
    assert_eq!(row.secret, "SECOND");
    assert!(row.enabled());
}

#[tokio::test]
async fn a_totp_step_is_recorded_once_and_only_forward() {
    let store = migrated().await;
    store.insert_user(user("ada@example.com")).await.unwrap();
    assert!(
        !store.consume_totp_step(1, 100).await.unwrap(),
        "an account without a TOTP row accepts no step"
    );
    store
        .upsert_totp(Totp {
            user_id: 1,
            secret: "SECRET".to_string(),
            enabled_at: WHEN.to_string(),
            ..Totp::default()
        })
        .await
        .unwrap();

    assert!(store.consume_totp_step(1, 100).await.unwrap());
    assert!(!store.consume_totp_step(1, 100).await.unwrap(), "a replay");
    assert!(!store.consume_totp_step(1, 99).await.unwrap(), "older step");
    assert!(store.consume_totp_step(1, 101).await.unwrap());
    assert_eq!(
        store.find_totp(1).await.unwrap().unwrap().last_used_step,
        Some(101)
    );
}
