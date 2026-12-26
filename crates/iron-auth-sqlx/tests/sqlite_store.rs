#![cfg(feature = "sqlite")]

//! The store contract and SQLite-specific rollback checks.

mod support;

use iron_auth_sqlx::sqlite::{SqliteStore, MIGRATOR};
use sqlx::sqlite::SqlitePoolOptions;

use support::contract_suite;

async fn fresh() -> Option<(SqliteStore, ())> {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    MIGRATOR.run(&pool).await.unwrap();
    Some((SqliteStore::new(pool), ()))
}

contract_suite!(fresh);

#[tokio::test]
async fn record_sign_in_rolls_back_the_user_update_when_the_token_insert_fails() {
    let (store, ()) = fresh().await.unwrap();
    let id = store
        .insert_user(support::user("ada@example.com"))
        .await
        .unwrap()
        .id
        .unwrap();
    store
        .record_sign_in(
            id,
            UserPatch {
                sign_in_count: Some(1),
                ..UserPatch::default()
            },
            Some(support::token(id, TokenPurpose::Remember, "remember-1")),
        )
        .await
        .unwrap();

    sqlx::query(
        "CREATE TRIGGER fail_remember_insert BEFORE INSERT ON auth_tokens \
         WHEN NEW.purpose = 'remember' BEGIN SELECT RAISE(ABORT, 'forced token failure'); END",
    )
    .execute(store.pool())
    .await
    .unwrap();

    let error = store
        .record_sign_in(
            id,
            UserPatch {
                sign_in_count: Some(99),
                ..UserPatch::default()
            },
            Some(support::token(id, TokenPurpose::Remember, "remember-2")),
        )
        .await
        .unwrap_err();
    assert!(matches!(error, iron_auth_core::StoreError::Backend(_)));

    sqlx::query("DROP TRIGGER fail_remember_insert")
        .execute(store.pool())
        .await
        .unwrap();

    let user = store.find_user_by_id(id).await.unwrap().unwrap();
    assert_eq!(user.sign_in_count, 1, "the tracking update rolled back");
    assert_eq!(
        store
            .count_tokens(id, TokenPurpose::Remember)
            .await
            .unwrap(),
        1
    );
    assert!(store
        .find_token("remember-1", TokenPurpose::Remember)
        .await
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn set_password_and_lock_account_roll_back_on_a_failed_token_delete() {
    let (store, ()) = fresh().await.unwrap();
    let id = store
        .insert_user(support::user("ada@example.com"))
        .await
        .unwrap()
        .id
        .unwrap();
    store
        .replace_tokens(
            id,
            TokenPurpose::Remember,
            &[support::token(id, TokenPurpose::Remember, "remember-1")],
        )
        .await
        .unwrap();

    sqlx::query(
        "CREATE TRIGGER fail_remember_delete BEFORE DELETE ON auth_tokens \
         WHEN OLD.purpose = 'remember' BEGIN SELECT RAISE(ABORT, 'forced delete failure'); END",
    )
    .execute(store.pool())
    .await
    .unwrap();

    let error = store
        .set_password(
            id,
            UserPatch {
                encrypted_password: Some("new-hash".to_string()),
                session_version: Some(2),
                ..UserPatch::default()
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(error, iron_auth_core::StoreError::Backend(_)));
    let unchanged = store.find_user_by_id(id).await.unwrap().unwrap();
    assert_eq!(unchanged.encrypted_password, "argon2-hash");
    assert_eq!(unchanged.session_version, 0);

    let error = store
        .lock_account(
            id,
            UserPatch {
                failed_attempts: Some(5),
                locked_at: Some(support::WHEN.to_string()),
                ..UserPatch::default()
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(error, iron_auth_core::StoreError::Backend(_)));
    assert!(!store.find_user_by_id(id).await.unwrap().unwrap().locked());

    sqlx::query("DROP TRIGGER fail_remember_delete")
        .execute(store.pool())
        .await
        .unwrap();
    assert_eq!(
        store
            .count_tokens(id, TokenPurpose::Remember)
            .await
            .unwrap(),
        1
    );
}
