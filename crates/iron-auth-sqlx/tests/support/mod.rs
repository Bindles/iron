//! Shared store-contract tests for the SQLx backends.
//!
//! Each backend calls [`contract_suite!`] with a factory that returns a fresh,
//! migrated store (and a guard that keeps backend tests from sharing tables).

#![allow(dead_code)]

use iron_auth_core::{AuthToken, AuthUser, TokenPurpose, Totp};

pub(crate) const WHEN: &str = "2026-12-10 00:00:00";
pub(crate) const NEVER: &str = "2999-01-01 00:00:00";

pub(crate) fn user(email: &str) -> AuthUser {
    AuthUser {
        email: email.to_string(),
        encrypted_password: "argon2-hash".to_string(),
        confirmed_at: WHEN.to_string(),
        created_at: WHEN.to_string(),
        updated_at: WHEN.to_string(),
        ..AuthUser::default()
    }
}

pub(crate) fn token(user_id: i64, purpose: TokenPurpose, digest: &str) -> AuthToken {
    AuthToken {
        user_id,
        purpose,
        digest: digest.to_string(),
        expires_at: NEVER.to_string(),
        created_at: WHEN.to_string(),
        updated_at: WHEN.to_string(),
        ..AuthToken::default()
    }
}

pub(crate) fn totp(user_id: i64, secret: &str) -> Totp {
    Totp {
        user_id,
        secret: secret.to_string(),
        enabled_at: WHEN.to_string(),
        created_at: WHEN.to_string(),
        updated_at: WHEN.to_string(),
        ..Totp::default()
    }
}

macro_rules! contract_suite {
    ($make:path) => {
        use std::sync::Arc;

        use iron_auth_core::{ApiToken, AuthStore, StoreError, TokenPurpose, UserPatch};

        use crate::support::{token, totp, user, WHEN};

        #[tokio::test]
        async fn users_round_trip_and_duplicate_emails_fail() {
            let Some((store, _guard)) = $make().await else {
                return;
            };
            let mut linked = user("linked@example.com");
            linked.oauth_subject = Some("google-123".to_string());
            let saved = store.insert_user(linked).await.unwrap();
            let id = saved.id.unwrap();
            assert_eq!(saved.email, "linked@example.com");
            let found = store.find_user_by_id(id).await.unwrap().unwrap();
            assert_eq!(found.email, "linked@example.com");
            assert_eq!(found.oauth_subject.as_deref(), Some("google-123"));
            assert_eq!(
                store
                    .find_user_by_email("linked@example.com")
                    .await
                    .unwrap()
                    .unwrap()
                    .id,
                Some(id)
            );
            assert_eq!(
                store
                    .find_user_by_oauth_subject("google-123")
                    .await
                    .unwrap()
                    .unwrap()
                    .id,
                Some(id)
            );
            assert_eq!(
                store
                    .insert_user(user("linked@example.com"))
                    .await
                    .unwrap_err(),
                StoreError::DuplicateEmail
            );
            let mut second = user("other@example.com");
            second.oauth_subject = Some("google-123".to_string());
            assert!(matches!(
                store.insert_user(second).await.unwrap_err(),
                StoreError::Conflict(_)
            ));
        }

        #[tokio::test]
        async fn update_changes_only_the_patch() {
            let Some((store, _guard)) = $make().await else {
                return;
            };
            let id = store
                .insert_user(user("ada@example.com"))
                .await
                .unwrap()
                .id
                .unwrap();
            store
                .update_user(
                    id,
                    UserPatch {
                        session_version: Some(2),
                        failed_attempts: Some(3),
                        ..UserPatch::default()
                    },
                )
                .await
                .unwrap();
            let updated = store.find_user_by_id(id).await.unwrap().unwrap();
            assert_eq!(updated.session_version, 2);
            assert_eq!(updated.failed_attempts, 3);
            assert_eq!(updated.email, "ada@example.com");
            assert_eq!(updated.encrypted_password, "argon2-hash");

            let rejected = store
                .update_user(
                    id,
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
                    .find_user_by_id(id)
                    .await
                    .unwrap()
                    .unwrap()
                    .encrypted_password,
                "argon2-hash"
            );
        }

        #[tokio::test]
        async fn tokens_are_found_counted_and_consumed_once() {
            let Some((store, _guard)) = $make().await else {
                return;
            };
            let id = store
                .insert_user(user("ada@example.com"))
                .await
                .unwrap()
                .id
                .unwrap();
            store
                .replace_tokens(
                    id,
                    TokenPurpose::ResetPassword,
                    &[
                        token(id, TokenPurpose::ResetPassword, "reset-1"),
                        token(id, TokenPurpose::ResetPassword, "reset-2"),
                    ],
                )
                .await
                .unwrap();
            assert_eq!(
                store
                    .count_tokens(id, TokenPurpose::ResetPassword)
                    .await
                    .unwrap(),
                2
            );
            assert_eq!(
                store
                    .find_token("reset-1", TokenPurpose::ResetPassword)
                    .await
                    .unwrap()
                    .unwrap()
                    .user_id,
                id
            );
            assert!(store
                .consume_token("reset-1", TokenPurpose::ResetPassword)
                .await
                .unwrap()
                .is_some());
            assert!(store
                .consume_token("reset-1", TokenPurpose::ResetPassword)
                .await
                .unwrap()
                .is_none());
            assert_eq!(
                store
                    .delete_tokens(id, TokenPurpose::ResetPassword)
                    .await
                    .unwrap(),
                1
            );
            store
                .replace_tokens(id, TokenPurpose::ResetPassword, &[])
                .await
                .unwrap();
            assert_eq!(
                store
                    .count_tokens(id, TokenPurpose::ResetPassword)
                    .await
                    .unwrap(),
                0
            );
        }

        #[tokio::test]
        async fn replace_tokens_rolls_back_a_failed_insert() {
            let Some((store, _guard)) = $make().await else {
                return;
            };
            let id = store
                .insert_user(user("ada@example.com"))
                .await
                .unwrap()
                .id
                .unwrap();
            store
                .replace_tokens(
                    id,
                    TokenPurpose::ResetPassword,
                    &[token(id, TokenPurpose::ResetPassword, "old")],
                )
                .await
                .unwrap();
            let duplicate = token(id, TokenPurpose::ResetPassword, "same");
            let error = store
                .replace_tokens(
                    id,
                    TokenPurpose::ResetPassword,
                    &[duplicate.clone(), duplicate],
                )
                .await
                .unwrap_err();
            assert!(matches!(error, StoreError::Conflict(_)));
            assert_eq!(
                store
                    .count_tokens(id, TokenPurpose::ResetPassword)
                    .await
                    .unwrap(),
                1,
                "the old token survives and the first new insert rolled back"
            );
            assert!(store
                .find_token("old", TokenPurpose::ResetPassword)
                .await
                .unwrap()
                .is_some());
        }

        #[tokio::test]
        async fn concurrent_consume_has_one_winner() {
            let Some((store, _guard)) = $make().await else {
                return;
            };
            let store = Arc::new(store);
            let id = store
                .insert_user(user("ada@example.com"))
                .await
                .unwrap()
                .id
                .unwrap();
            store
                .replace_tokens(
                    id,
                    TokenPurpose::TotpRecovery,
                    &[token(id, TokenPurpose::TotpRecovery, "recovery-1")],
                )
                .await
                .unwrap();
            let barrier = Arc::new(tokio::sync::Barrier::new(2));
            let first = {
                let store = Arc::clone(&store);
                let barrier = Arc::clone(&barrier);
                tokio::spawn(async move {
                    barrier.wait().await;
                    store
                        .consume_token("recovery-1", TokenPurpose::TotpRecovery)
                        .await
                        .unwrap()
                })
            };
            let second = {
                let store = Arc::clone(&store);
                let barrier = Arc::clone(&barrier);
                tokio::spawn(async move {
                    barrier.wait().await;
                    store
                        .consume_token("recovery-1", TokenPurpose::TotpRecovery)
                        .await
                        .unwrap()
                })
            };
            let (first, second) = tokio::join!(first, second);
            let first = first.unwrap();
            let second = second.unwrap();
            let winners = usize::from(first.is_some()) + usize::from(second.is_some());
            assert_eq!(winners, 1);
        }

        #[tokio::test]
        async fn sign_in_password_and_lockout_manage_remember_tokens() {
            let Some((store, _guard)) = $make().await else {
                return;
            };
            let id = store
                .insert_user(user("ada@example.com"))
                .await
                .unwrap()
                .id
                .unwrap();
            store
                .record_sign_in(
                    id,
                    UserPatch {
                        sign_in_count: Some(1),
                        current_sign_in_at: Some(WHEN.to_string()),
                        current_sign_in_ip: Some("203.0.113.7".to_string()),
                        ..UserPatch::default()
                    },
                    Some(token(id, TokenPurpose::Remember, "remember-1")),
                )
                .await
                .unwrap();
            let signed_in = store.find_user_by_id(id).await.unwrap().unwrap();
            assert_eq!(signed_in.sign_in_count, 1);
            assert_eq!(signed_in.current_sign_in_ip, "203.0.113.7");
            assert_eq!(
                store
                    .count_tokens(id, TokenPurpose::Remember)
                    .await
                    .unwrap(),
                1
            );

            store
                .set_password(
                    id,
                    UserPatch {
                        encrypted_password: Some("new-hash".to_string()),
                        session_version: Some(2),
                        ..UserPatch::default()
                    },
                )
                .await
                .unwrap();
            let changed = store.find_user_by_id(id).await.unwrap().unwrap();
            assert_eq!(changed.encrypted_password, "new-hash");
            assert_eq!(changed.session_version, 2);
            assert_eq!(
                store
                    .count_tokens(id, TokenPurpose::Remember)
                    .await
                    .unwrap(),
                0
            );

            store
                .record_sign_in(
                    id,
                    UserPatch {
                        sign_in_count: Some(2),
                        ..UserPatch::default()
                    },
                    Some(token(id, TokenPurpose::Remember, "remember-2")),
                )
                .await
                .unwrap();
            store
                .lock_account(
                    id,
                    UserPatch {
                        failed_attempts: Some(5),
                        locked_at: Some(WHEN.to_string()),
                        ..UserPatch::default()
                    },
                )
                .await
                .unwrap();
            assert!(store.find_user_by_id(id).await.unwrap().unwrap().locked());
            assert_eq!(
                store
                    .count_tokens(id, TokenPurpose::Remember)
                    .await
                    .unwrap(),
                0
            );
        }

        #[tokio::test]
        async fn email_change_revokes_address_proofs_but_keeps_remember_tokens() {
            let Some((store, _guard)) = $make().await else {
                return;
            };
            let id = store
                .insert_user(user("ada@example.com"))
                .await
                .unwrap()
                .id
                .unwrap();
            store
                .replace_tokens(
                    id,
                    TokenPurpose::ResetPassword,
                    &[token(id, TokenPurpose::ResetPassword, "reset-digest")],
                )
                .await
                .unwrap();
            store
                .replace_tokens(
                    id,
                    TokenPurpose::Remember,
                    &[token(id, TokenPurpose::Remember, "remember-digest")],
                )
                .await
                .unwrap();
            store
                .change_email(
                    id,
                    UserPatch {
                        email: Some("grace@example.com".to_string()),
                        ..UserPatch::default()
                    },
                )
                .await
                .unwrap();
            assert_eq!(
                store.find_user_by_id(id).await.unwrap().unwrap().email,
                "grace@example.com"
            );
            assert_eq!(
                store
                    .count_tokens(id, TokenPurpose::ResetPassword)
                    .await
                    .unwrap(),
                0
            );
            assert_eq!(
                store
                    .count_tokens(id, TokenPurpose::Remember)
                    .await
                    .unwrap(),
                1
            );
        }

        #[tokio::test]
        async fn api_tokens_issue_touch_list_rotate_and_revoke() {
            let Some((store, _guard)) = $make().await else {
                return;
            };
            let id = store
                .insert_user(user("ada@example.com"))
                .await
                .unwrap()
                .id
                .unwrap();
            let issued = store
                .insert_api_token(ApiToken {
                    user_id: id,
                    name: "cli".to_string(),
                    digest: "api-1".to_string(),
                    scopes: vec!["posts:read".to_string(), "posts:write".to_string()],
                    expires_at: WHEN.to_string(),
                    created_at: WHEN.to_string(),
                    updated_at: WHEN.to_string(),
                    ..ApiToken::default()
                })
                .await
                .unwrap();
            let token_id = issued.id.unwrap();
            assert_eq!(
                store.find_api_token("api-1").await.unwrap().unwrap().scopes,
                ["posts:read", "posts:write"]
            );
            store.touch_api_token(token_id, WHEN).await.unwrap();
            assert_eq!(
                store
                    .find_api_token("api-1")
                    .await
                    .unwrap()
                    .unwrap()
                    .last_used_at
                    .as_deref(),
                Some(WHEN)
            );
            let rotated = store
                .rotate_api_token(
                    id,
                    token_id,
                    ApiToken {
                        user_id: id,
                        name: "cli".to_string(),
                        digest: "api-2".to_string(),
                        scopes: vec!["posts:read".to_string()],
                        expires_at: WHEN.to_string(),
                        created_at: WHEN.to_string(),
                        updated_at: WHEN.to_string(),
                        ..ApiToken::default()
                    },
                    "2030-01-01 00:00:00".to_string(),
                )
                .await
                .unwrap();
            assert!(rotated.id.is_some());
            let old = store.find_api_token("api-1").await.unwrap().unwrap();
            assert_eq!(old.expires_at, "2030-01-01 00:00:00");
            assert_eq!(
                store.list_api_tokens(id).await.unwrap().len(),
                2,
                "oldest first"
            );
            assert!(store
                .delete_api_token(id, rotated.id.unwrap())
                .await
                .unwrap());
            assert!(!store
                .delete_api_token(id, rotated.id.unwrap())
                .await
                .unwrap());
            assert!(store
                .set_api_token_expiry(id, token_id, "2031-01-01 00:00:00".to_string())
                .await
                .unwrap());
        }

        #[tokio::test]
        async fn totp_rows_upsert_and_claim_one_step() {
            let Some((store, _guard)) = $make().await else {
                return;
            };
            let id = store
                .insert_user(user("ada@example.com"))
                .await
                .unwrap()
                .id
                .unwrap();
            assert!(store.find_totp(id).await.unwrap().is_none());
            store.upsert_totp(totp(id, "FIRST")).await.unwrap();
            store.upsert_totp(totp(id, "SECOND")).await.unwrap();
            let row = store.find_totp(id).await.unwrap().unwrap();
            assert_eq!(row.secret, "SECOND");
            let (loaded, joined) = store.find_user_with_totp(id).await.unwrap().unwrap();
            assert_eq!(loaded.email, "ada@example.com");
            assert_eq!(joined.unwrap().secret, "SECOND");

            assert!(store.consume_totp_step(id, 100).await.unwrap());
            assert!(!store.consume_totp_step(id, 100).await.unwrap());
            assert!(!store.consume_totp_step(id, 99).await.unwrap());
            assert!(store.consume_totp_step(id, 101).await.unwrap());
            assert_eq!(
                store.find_totp(id).await.unwrap().unwrap().last_used_step,
                Some(101)
            );

            let barrier = Arc::new(tokio::sync::Barrier::new(2));
            let redis = store
                .insert_user(user("grace@example.com"))
                .await
                .unwrap()
                .id
                .unwrap();
            store.upsert_totp(totp(redis, "GRACE")).await.unwrap();
            let store = Arc::new(store);
            let first = {
                let store = Arc::clone(&store);
                let barrier = Arc::clone(&barrier);
                tokio::spawn(async move {
                    barrier.wait().await;
                    store.consume_totp_step(redis, 500).await.unwrap()
                })
            };
            let second = {
                let store = Arc::clone(&store);
                let barrier = Arc::clone(&barrier);
                tokio::spawn(async move {
                    barrier.wait().await;
                    store.consume_totp_step(redis, 500).await.unwrap()
                })
            };
            let (first, second) = tokio::join!(first, second);
            assert_eq!(
                usize::from(first.unwrap()) + usize::from(second.unwrap()),
                1
            );
        }

        #[tokio::test]
        async fn reset_password_bumps_the_version_and_revokes_credentials() {
            let Some((store, _guard)) = $make().await else {
                return;
            };
            let id = store
                .insert_user(user("ada@example.com"))
                .await
                .unwrap()
                .id
                .unwrap();
            store
                .update_user(
                    id,
                    UserPatch {
                        session_version: Some(7),
                        ..UserPatch::default()
                    },
                )
                .await
                .unwrap();
            store
                .replace_tokens(
                    id,
                    TokenPurpose::MagicLink,
                    &[token(id, TokenPurpose::MagicLink, "old-magic")],
                )
                .await
                .unwrap();
            store
                .replace_tokens(
                    id,
                    TokenPurpose::Remember,
                    &[token(id, TokenPurpose::Remember, "old-remember")],
                )
                .await
                .unwrap();
            store
                .insert_api_token(ApiToken {
                    user_id: id,
                    name: "cli".to_string(),
                    digest: "api-reset".to_string(),
                    expires_at: WHEN.to_string(),
                    created_at: WHEN.to_string(),
                    updated_at: WHEN.to_string(),
                    ..ApiToken::default()
                })
                .await
                .unwrap();

            let version = store
                .reset_password(id, "new-hash".to_string())
                .await
                .unwrap();
            assert_eq!(version, 8);
            let saved = store.find_user_by_id(id).await.unwrap().unwrap();
            assert_eq!(saved.session_version, 8);
            assert_eq!(saved.encrypted_password, "new-hash");
            assert_eq!(saved.failed_attempts, 0);
            assert!(saved.locked_at.is_empty());
            assert!(store
                .find_token("old-magic", TokenPurpose::MagicLink)
                .await
                .unwrap()
                .is_none());
            assert!(store
                .find_token("old-remember", TokenPurpose::Remember)
                .await
                .unwrap()
                .is_none());
            assert!(store.find_api_token("api-reset").await.unwrap().is_none());
        }

        #[tokio::test]
        async fn rehash_is_a_compare_and_set() {
            let Some((store, _guard)) = $make().await else {
                return;
            };
            let id = store
                .insert_user(user("ada@example.com"))
                .await
                .unwrap()
                .id
                .unwrap();
            assert!(!store
                .rehash_password(id, "stale-hash", "newer".to_string())
                .await
                .unwrap());
            assert!(store
                .rehash_password(id, "argon2-hash", "new-hash".to_string())
                .await
                .unwrap());
            assert!(!store
                .rehash_password(id, "argon2-hash", "again".to_string())
                .await
                .unwrap());
            assert_eq!(
                store
                    .find_user_by_id(id)
                    .await
                    .unwrap()
                    .unwrap()
                    .encrypted_password,
                "new-hash"
            );
        }

        #[tokio::test]
        async fn delete_user_removes_every_credential() {
            let Some((store, _guard)) = $make().await else {
                return;
            };
            let id = store
                .insert_user(user("ada@example.com"))
                .await
                .unwrap()
                .id
                .unwrap();
            store
                .replace_tokens(
                    id,
                    TokenPurpose::Remember,
                    &[token(id, TokenPurpose::Remember, "remember-delete")],
                )
                .await
                .unwrap();
            store
                .insert_api_token(ApiToken {
                    user_id: id,
                    name: "cli".to_string(),
                    digest: "api-delete".to_string(),
                    expires_at: WHEN.to_string(),
                    created_at: WHEN.to_string(),
                    updated_at: WHEN.to_string(),
                    ..ApiToken::default()
                })
                .await
                .unwrap();
            store.upsert_totp(totp(id, "DELETE")).await.unwrap();
            store.delete_user(id).await.unwrap();
            assert!(store.find_user_by_id(id).await.unwrap().is_none());
            assert_eq!(
                store
                    .count_tokens(id, TokenPurpose::Remember)
                    .await
                    .unwrap(),
                0
            );
            assert!(store.find_api_token("api-delete").await.unwrap().is_none());
            assert!(store.find_totp(id).await.unwrap().is_none());
        }
    };
}

pub(crate) use contract_suite;
