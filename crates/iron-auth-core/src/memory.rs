//! An in-memory [`AuthStore`] for tests and demos.
//!
//! Every operation takes one mutex. The compound methods apply their writes
//! under that one lock, so they are atomic in this store. This is not a
//! production store: it does not survive a restart and does not share state
//! between processes.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, MutexGuard};

use async_trait::async_trait;

use crate::model::{ApiToken, AuthToken, AuthUser, Patch, TokenPurpose, Totp, UserPatch};
use crate::store::{AuthStore, StoreError, StoreResult};
use crate::time;

/// A process-local auth store.
#[derive(Debug, Default)]
pub struct MemoryStore {
    inner: Mutex<Inner>,
}

#[derive(Debug, Default)]
struct Inner {
    users: BTreeMap<i64, AuthUser>,
    tokens: BTreeMap<String, AuthToken>,
    api_tokens: BTreeMap<i64, ApiToken>,
    totp: BTreeMap<i64, Totp>,
    next_user_id: i64,
    next_token_id: i64,
    next_api_token_id: i64,
    next_totp_id: i64,
}

impl MemoryStore {
    /// Create an empty store.
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> StoreResult<MutexGuard<'_, Inner>> {
        self.inner
            .lock()
            .map_err(|_| StoreError::Backend("memory store lock poisoned".to_string()))
    }
}

#[async_trait]
impl AuthStore for MemoryStore {
    async fn find_user_by_id(&self, id: i64) -> StoreResult<Option<AuthUser>> {
        let inner = self.lock()?;
        Ok(inner.users.get(&id).cloned())
    }

    async fn find_user_by_email(&self, email: &str) -> StoreResult<Option<AuthUser>> {
        let inner = self.lock()?;
        Ok(inner
            .users
            .values()
            .find(|user| user.email == email)
            .cloned())
    }

    async fn find_user_by_oauth_subject(&self, subject: &str) -> StoreResult<Option<AuthUser>> {
        let inner = self.lock()?;
        Ok(inner
            .users
            .values()
            .find(|user| user.oauth_subject.as_deref() == Some(subject))
            .cloned())
    }

    async fn insert_user(&self, user: AuthUser) -> StoreResult<AuthUser> {
        let mut inner = self.lock()?;
        validate_identity(&inner, &user, None)?;
        let id = next_id(&mut inner.next_user_id);
        let mut user = touch_user(user);
        user.id = Some(id);
        inner.users.insert(id, user.clone());
        Ok(user)
    }

    async fn update_user(&self, id: i64, patch: UserPatch) -> StoreResult<()> {
        let mut inner = self.lock()?;
        let user = inner
            .users
            .get(&id)
            .cloned()
            .ok_or(StoreError::Conflict("user not found"))?;
        let user = touch_user(apply_patch(user, patch));
        validate_identity(&inner, &user, Some(id))?;
        inner.users.insert(id, user);
        Ok(())
    }

    async fn change_email(&self, id: i64, patch: UserPatch) -> StoreResult<()> {
        let mut inner = self.lock()?;
        let user = inner
            .users
            .get(&id)
            .cloned()
            .ok_or(StoreError::Conflict("user not found"))?;
        let user = touch_user(apply_patch(user, patch));
        validate_identity(&inner, &user, Some(id))?;
        inner.users.insert(id, user);
        for purpose in [
            TokenPurpose::ResetPassword,
            TokenPurpose::Confirmation,
            TokenPurpose::Unlock,
            TokenPurpose::MagicLink,
        ] {
            remove_tokens(&mut inner, id, purpose);
        }
        Ok(())
    }

    async fn delete_user(&self, id: i64) -> StoreResult<()> {
        let mut inner = self.lock()?;
        inner.users.remove(&id);
        inner.tokens.retain(|_, token| token.user_id != id);
        inner.api_tokens.retain(|_, token| token.user_id != id);
        inner.totp.remove(&id);
        Ok(())
    }

    async fn find_token(
        &self,
        digest: &str,
        purpose: TokenPurpose,
    ) -> StoreResult<Option<AuthToken>> {
        let inner = self.lock()?;
        Ok(inner
            .tokens
            .get(digest)
            .filter(|token| token.purpose == purpose)
            .cloned())
    }

    async fn consume_token(
        &self,
        digest: &str,
        purpose: TokenPurpose,
    ) -> StoreResult<Option<AuthToken>> {
        let mut inner = self.lock()?;
        if inner
            .tokens
            .get(digest)
            .is_none_or(|token| token.purpose != purpose)
        {
            return Ok(None);
        }
        Ok(inner.tokens.remove(digest))
    }

    async fn replace_tokens(
        &self,
        user_id: i64,
        purpose: TokenPurpose,
        tokens: &[AuthToken],
    ) -> StoreResult<()> {
        let mut inner = self.lock()?;
        let old: BTreeSet<String> = inner
            .tokens
            .iter()
            .filter(|(_, token)| token.user_id == user_id && token.purpose == purpose)
            .map(|(digest, _)| digest.clone())
            .collect();

        let mut seen = BTreeSet::new();
        for token in tokens {
            if token.digest.is_empty() {
                return Err(StoreError::Conflict("token digest is empty"));
            }
            if !seen.insert(token.digest.clone()) {
                return Err(StoreError::Conflict("duplicate token digest"));
            }
            if inner.tokens.contains_key(&token.digest) && !old.contains(&token.digest) {
                return Err(StoreError::Conflict("token digest already exists"));
            }
        }

        for digest in &old {
            inner.tokens.remove(digest);
        }
        for token in tokens {
            let mut token = token.clone();
            token.user_id = user_id;
            token.purpose = purpose;
            token.id = Some(next_id(&mut inner.next_token_id));
            inner.tokens.insert(token.digest.clone(), token);
        }
        Ok(())
    }

    async fn delete_tokens(&self, user_id: i64, purpose: TokenPurpose) -> StoreResult<u64> {
        let mut inner = self.lock()?;
        let digests: Vec<String> = inner
            .tokens
            .iter()
            .filter(|(_, token)| token.user_id == user_id && token.purpose == purpose)
            .map(|(digest, _)| digest.clone())
            .collect();
        let count = digests.len() as u64;
        for digest in digests {
            inner.tokens.remove(&digest);
        }
        Ok(count)
    }

    async fn count_tokens(&self, user_id: i64, purpose: TokenPurpose) -> StoreResult<u64> {
        let inner = self.lock()?;
        Ok(inner
            .tokens
            .values()
            .filter(|token| token.user_id == user_id && token.purpose == purpose)
            .count() as u64)
    }

    async fn insert_api_token(&self, token: ApiToken) -> StoreResult<ApiToken> {
        let mut inner = self.lock()?;
        if token.digest.is_empty() {
            return Err(StoreError::Conflict("API token digest is empty"));
        }
        if inner
            .api_tokens
            .values()
            .any(|existing| existing.digest == token.digest)
        {
            return Err(StoreError::Conflict("API token digest already exists"));
        }
        let id = next_id(&mut inner.next_api_token_id);
        let mut token = token;
        token.id = Some(id);
        if token.created_at.is_empty() {
            token.created_at = time::now();
        }
        token.updated_at = time::now();
        inner.api_tokens.insert(id, token.clone());
        Ok(token)
    }

    async fn find_api_token(&self, digest: &str) -> StoreResult<Option<ApiToken>> {
        let inner = self.lock()?;
        Ok(inner
            .api_tokens
            .values()
            .find(|token| token.digest == digest)
            .cloned())
    }

    async fn touch_api_token(&self, id: i64, used_at: &str) -> StoreResult<()> {
        let mut inner = self.lock()?;
        let token = inner
            .api_tokens
            .get_mut(&id)
            .ok_or(StoreError::Conflict("API token not found"))?;
        token.last_used_at = Some(used_at.to_string());
        token.updated_at = time::now();
        Ok(())
    }

    async fn delete_api_token(&self, user_id: i64, id: i64) -> StoreResult<bool> {
        let mut inner = self.lock()?;
        Ok(inner
            .api_tokens
            .get(&id)
            .is_some_and(|token| token.user_id == user_id)
            && inner.api_tokens.remove(&id).is_some())
    }

    async fn list_api_tokens(&self, user_id: i64) -> StoreResult<Vec<ApiToken>> {
        let inner = self.lock()?;
        Ok(inner
            .api_tokens
            .values()
            .filter(|token| token.user_id == user_id)
            .cloned()
            .collect())
    }

    async fn set_api_token_expiry(
        &self,
        user_id: i64,
        id: i64,
        expires_at: String,
    ) -> StoreResult<bool> {
        let mut inner = self.lock()?;
        let Some(token) = inner.api_tokens.get_mut(&id) else {
            return Ok(false);
        };
        if token.user_id != user_id {
            return Ok(false);
        }
        token.expires_at = expires_at;
        token.updated_at = time::now();
        Ok(true)
    }

    async fn rotate_api_token(
        &self,
        user_id: i64,
        old_id: i64,
        replacement: ApiToken,
        old_expires_at: String,
    ) -> StoreResult<ApiToken> {
        let mut inner = self.lock()?;
        let Some(old) = inner.api_tokens.get(&old_id) else {
            return Err(StoreError::Conflict("API token not found"));
        };
        if old.user_id != user_id {
            return Err(StoreError::Conflict("API token not found"));
        }
        if replacement.digest.is_empty() {
            return Err(StoreError::Conflict("API token digest is empty"));
        }
        if inner
            .api_tokens
            .values()
            .any(|existing| existing.digest == replacement.digest)
        {
            return Err(StoreError::Conflict("API token digest already exists"));
        }

        let id = next_id(&mut inner.next_api_token_id);
        let mut replacement = replacement;
        replacement.id = Some(id);
        if replacement.created_at.is_empty() {
            replacement.created_at = time::now();
        }
        replacement.updated_at = time::now();
        inner.api_tokens.insert(id, replacement.clone());
        if let Some(old) = inner.api_tokens.get_mut(&old_id) {
            old.expires_at = old_expires_at;
            old.updated_at = time::now();
        }
        Ok(replacement)
    }

    async fn find_user_with_totp(&self, id: i64) -> StoreResult<Option<(AuthUser, Option<Totp>)>> {
        let inner = self.lock()?;
        let Some(user) = inner.users.get(&id).cloned() else {
            return Ok(None);
        };
        Ok(Some((user, inner.totp.get(&id).cloned())))
    }

    async fn find_totp(&self, user_id: i64) -> StoreResult<Option<Totp>> {
        let inner = self.lock()?;
        Ok(inner.totp.get(&user_id).cloned())
    }

    async fn upsert_totp(&self, totp: Totp) -> StoreResult<()> {
        let mut inner = self.lock()?;
        let user_id = totp.user_id;
        let mut totp = totp;
        if let Some(existing) = inner.totp.get(&user_id) {
            totp.id = existing.id;
        } else if totp.id.is_none() {
            totp.id = Some(next_id(&mut inner.next_totp_id));
        }
        inner.totp.insert(user_id, totp);
        Ok(())
    }

    async fn consume_totp_step(&self, user_id: i64, step: i64) -> StoreResult<bool> {
        let mut inner = self.lock()?;
        let Some(row) = inner.totp.get_mut(&user_id) else {
            return Ok(false);
        };
        if row.last_used_step.is_some_and(|last| last >= step) {
            return Ok(false);
        }
        row.last_used_step = Some(step);
        row.updated_at = time::now();
        Ok(true)
    }

    async fn record_sign_in(
        &self,
        id: i64,
        patch: UserPatch,
        remember: Option<AuthToken>,
    ) -> StoreResult<()> {
        let mut inner = self.lock()?;
        let user = inner
            .users
            .get(&id)
            .cloned()
            .ok_or(StoreError::Conflict("user not found"))?;
        let user = touch_user(apply_patch(user, patch));
        validate_identity(&inner, &user, Some(id))?;

        if let Some(token) = &remember {
            if token.digest.is_empty() {
                return Err(StoreError::Conflict("remember token digest is empty"));
            }
            if inner.tokens.contains_key(&token.digest) {
                return Err(StoreError::Conflict("remember token already exists"));
            }
        }

        inner.users.insert(id, user);
        if let Some(mut token) = remember {
            // Only the most recent remember token stays valid. A copied older
            // cookie must not keep a second device signed in.
            remove_tokens(&mut inner, id, TokenPurpose::Remember);
            token.user_id = id;
            token.purpose = TokenPurpose::Remember;
            token.id = Some(next_id(&mut inner.next_token_id));
            inner.tokens.insert(token.digest.clone(), token);
        }
        Ok(())
    }

    async fn set_password(&self, id: i64, patch: UserPatch) -> StoreResult<()> {
        let mut inner = self.lock()?;
        let user = inner
            .users
            .get(&id)
            .cloned()
            .ok_or(StoreError::Conflict("user not found"))?;
        let user = touch_user(apply_patch(user, patch));
        validate_identity(&inner, &user, Some(id))?;
        inner.users.insert(id, user);
        remove_tokens(&mut inner, id, TokenPurpose::Remember);
        inner.api_tokens.retain(|_, token| token.user_id != id);
        Ok(())
    }

    async fn rehash_password(
        &self,
        id: i64,
        current_hash: &str,
        new_hash: String,
    ) -> StoreResult<bool> {
        let mut inner = self.lock()?;
        let Some(user) = inner.users.get_mut(&id) else {
            return Ok(false);
        };
        if user.encrypted_password != current_hash {
            return Ok(false);
        }
        user.encrypted_password = new_hash;
        user.updated_at = time::now();
        Ok(true)
    }

    async fn reset_password(&self, id: i64, encrypted_password: String) -> StoreResult<i64> {
        let mut inner = self.lock()?;
        let user = inner
            .users
            .get(&id)
            .cloned()
            .ok_or(StoreError::Conflict("user not found"))?;
        let version = user.session_version.saturating_add(1);
        let user = touch_user(apply_patch(
            user,
            UserPatch {
                encrypted_password: Some(encrypted_password),
                session_version: Some(version),
                failed_attempts: Some(0),
                locked_at: Some(String::new()),
                ..UserPatch::default()
            },
        ));
        validate_identity(&inner, &user, Some(id))?;
        inner.users.insert(id, user);
        remove_credentials(&mut inner, id);
        Ok(version)
    }

    async fn revoke_sessions(&self, id: i64) -> StoreResult<i64> {
        let mut inner = self.lock()?;
        let user = inner
            .users
            .get(&id)
            .cloned()
            .ok_or(StoreError::Conflict("user not found"))?;
        let version = user.session_version.saturating_add(1);
        let user = touch_user(apply_patch(
            user,
            UserPatch {
                session_version: Some(version),
                ..UserPatch::default()
            },
        ));
        validate_identity(&inner, &user, Some(id))?;
        inner.users.insert(id, user);
        remove_credentials(&mut inner, id);
        Ok(version)
    }

    async fn lock_account(&self, id: i64, patch: UserPatch) -> StoreResult<()> {
        let mut inner = self.lock()?;
        let user = inner
            .users
            .get(&id)
            .cloned()
            .ok_or(StoreError::Conflict("user not found"))?;
        let user = touch_user(apply_patch(user, patch));
        validate_identity(&inner, &user, Some(id))?;
        inner.users.insert(id, user);
        remove_tokens(&mut inner, id, TokenPurpose::Remember);
        Ok(())
    }
}

fn next_id(counter: &mut i64) -> i64 {
    *counter += 1;
    *counter
}

fn touch_user(mut user: AuthUser) -> AuthUser {
    let now = time::now();
    if user.created_at.is_empty() {
        user.created_at = now.clone();
    }
    user.updated_at = now;
    user
}

fn apply_patch(mut user: AuthUser, patch: UserPatch) -> AuthUser {
    if let Some(value) = patch.email {
        user.email = value;
    }
    if let Some(value) = patch.encrypted_password {
        user.encrypted_password = value;
    }
    if let Some(value) = patch.confirmed_at {
        user.confirmed_at = value;
    }
    if let Some(value) = patch.failed_attempts {
        user.failed_attempts = value;
    }
    if let Some(value) = patch.locked_at {
        user.locked_at = value;
    }
    if let Some(value) = patch.sign_in_count {
        user.sign_in_count = value;
    }
    if let Some(value) = patch.current_sign_in_at {
        user.current_sign_in_at = value;
    }
    if let Some(value) = patch.last_sign_in_at {
        user.last_sign_in_at = value;
    }
    if let Some(value) = patch.current_sign_in_ip {
        user.current_sign_in_ip = value;
    }
    if let Some(value) = patch.last_sign_in_ip {
        user.last_sign_in_ip = value;
    }
    if let Some(value) = patch.session_version {
        user.session_version = value;
    }
    if let Some(value) = patch.oauth_provider {
        user.oauth_provider = value;
    }
    match patch.oauth_subject {
        Patch::Keep => {}
        Patch::Set(value) => user.oauth_subject = Some(value),
        Patch::Clear => user.oauth_subject = None,
    }
    user
}

fn validate_identity(inner: &Inner, user: &AuthUser, exclude: Option<i64>) -> StoreResult<()> {
    for (id, existing) in &inner.users {
        if Some(*id) == exclude {
            continue;
        }
        if existing.email == user.email {
            return Err(StoreError::DuplicateEmail);
        }
        if user.oauth_subject.is_some() && existing.oauth_subject == user.oauth_subject {
            return Err(StoreError::Conflict("oauth subject is already linked"));
        }
    }
    Ok(())
}

fn remove_tokens(inner: &mut Inner, user_id: i64, purpose: TokenPurpose) {
    inner
        .tokens
        .retain(|_, token| !(token.user_id == user_id && token.purpose == purpose));
}

fn remove_credentials(inner: &mut Inner, user_id: i64) {
    remove_tokens(inner, user_id, TokenPurpose::Remember);
    for purpose in [
        TokenPurpose::ResetPassword,
        TokenPurpose::Confirmation,
        TokenPurpose::Unlock,
        TokenPurpose::MagicLink,
    ] {
        remove_tokens(inner, user_id, purpose);
    }
    inner.api_tokens.retain(|_, token| token.user_id != user_id);
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn user(email: &str) -> AuthUser {
        AuthUser {
            email: email.to_string(),
            encrypted_password: "old-hash".to_string(),
            ..AuthUser::default()
        }
    }

    fn token(user_id: i64, purpose: TokenPurpose, digest: &str) -> AuthToken {
        AuthToken {
            user_id,
            purpose,
            digest: digest.to_string(),
            expires_at: "2030-01-01T00:00:00Z".to_string(),
            ..AuthToken::default()
        }
    }

    #[tokio::test]
    async fn reset_password_uses_the_current_session_version() {
        let store = MemoryStore::new();
        let saved = store.insert_user(user("a@example.com")).await.unwrap();
        let id = saved.id.unwrap();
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

        let version = store
            .reset_password(id, "new-hash".to_string())
            .await
            .unwrap();

        assert_eq!(version, 8);
        let saved = store.find_user_by_id(id).await.unwrap().unwrap();
        assert_eq!(saved.session_version, 8);
        assert_eq!(saved.encrypted_password, "new-hash");
        assert!(
            store
                .find_token("old-magic", TokenPurpose::MagicLink)
                .await
                .unwrap()
                .is_none(),
            "a reset must invalidate older one-time links"
        );
    }

    #[tokio::test]
    async fn insert_and_find_a_user() {
        let store = MemoryStore::new();
        let saved = store.insert_user(user("a@example.com")).await.unwrap();
        let id = saved.id.unwrap();
        assert_eq!(
            store.find_user_by_id(id).await.unwrap().unwrap().email,
            "a@example.com"
        );
        assert_eq!(
            store
                .find_user_by_email("a@example.com")
                .await
                .unwrap()
                .unwrap()
                .id,
            Some(id)
        );
    }

    #[tokio::test]
    async fn email_and_oauth_subject_are_unique() {
        let store = MemoryStore::new();
        store.insert_user(user("a@example.com")).await.unwrap();
        assert_eq!(
            store.insert_user(user("a@example.com")).await,
            Err(StoreError::DuplicateEmail)
        );

        let mut linked = user("b@example.com");
        linked.oauth_subject = Some("google-123".to_string());
        store.insert_user(linked).await.unwrap();
        let mut second = user("c@example.com");
        second.oauth_subject = Some("google-123".to_string());
        assert_eq!(
            store.insert_user(second).await,
            Err(StoreError::Conflict("oauth subject is already linked"))
        );
    }

    #[tokio::test]
    async fn update_changes_only_the_patch() {
        let store = MemoryStore::new();
        let id = store
            .insert_user(user("a@example.com"))
            .await
            .unwrap()
            .id
            .unwrap();
        store
            .update_user(
                id,
                UserPatch {
                    email: Some("b@example.com".to_string()),
                    ..UserPatch::default()
                },
            )
            .await
            .unwrap();
        let found = store.find_user_by_id(id).await.unwrap().unwrap();
        assert_eq!(found.email, "b@example.com");
        assert_eq!(found.encrypted_password, "old-hash");
    }

    #[tokio::test]
    async fn change_email_revokes_address_tokens_not_remember() {
        let store = MemoryStore::new();
        let id = store
            .insert_user(user("old@example.com"))
            .await
            .unwrap()
            .id
            .unwrap();
        for purpose in [
            TokenPurpose::ResetPassword,
            TokenPurpose::Confirmation,
            TokenPurpose::Unlock,
            TokenPurpose::MagicLink,
            TokenPurpose::Remember,
        ] {
            store
                .replace_tokens(
                    id,
                    purpose,
                    &[token(id, purpose, &format!("digest-{purpose:?}"))],
                )
                .await
                .unwrap();
        }

        store
            .change_email(
                id,
                UserPatch {
                    email: Some("new@example.com".to_string()),
                    ..UserPatch::default()
                },
            )
            .await
            .unwrap();

        let found = store.find_user_by_id(id).await.unwrap().unwrap();
        assert_eq!(found.email, "new@example.com");
        for purpose in [
            TokenPurpose::ResetPassword,
            TokenPurpose::Confirmation,
            TokenPurpose::Unlock,
            TokenPurpose::MagicLink,
        ] {
            assert_eq!(
                store.count_tokens(id, purpose).await.unwrap(),
                0,
                "{purpose:?} must be revoked"
            );
        }
        assert_eq!(
            store
                .count_tokens(id, TokenPurpose::Remember)
                .await
                .unwrap(),
            1,
            "remember tokens are not address proofs"
        );
    }

    #[tokio::test]
    async fn replace_and_consume_a_token_once() {
        let store = MemoryStore::new();
        let id = store
            .insert_user(user("a@example.com"))
            .await
            .unwrap()
            .id
            .unwrap();
        store
            .replace_tokens(
                id,
                TokenPurpose::ResetPassword,
                &[token(id, TokenPurpose::ResetPassword, "digest-1")],
            )
            .await
            .unwrap();
        assert!(store
            .find_token("digest-1", TokenPurpose::ResetPassword)
            .await
            .unwrap()
            .is_some());
        assert!(store
            .consume_token("digest-1", TokenPurpose::ResetPassword)
            .await
            .unwrap()
            .is_some());
        assert!(store
            .consume_token("digest-1", TokenPurpose::ResetPassword)
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn concurrent_consume_has_one_winner() {
        let store = Arc::new(MemoryStore::new());
        let id = store
            .insert_user(user("a@example.com"))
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

        let first = store.consume_token("recovery-1", TokenPurpose::TotpRecovery);
        let second = store.consume_token("recovery-1", TokenPurpose::TotpRecovery);
        let (first, second) = tokio::join!(first, second);
        let winners =
            usize::from(first.unwrap().is_some()) + usize::from(second.unwrap().is_some());
        assert_eq!(winners, 1);
    }

    #[tokio::test]
    async fn record_sign_in_writes_tracking_and_remember_together() {
        let store = MemoryStore::new();
        let id = store
            .insert_user(user("a@example.com"))
            .await
            .unwrap()
            .id
            .unwrap();
        store
            .record_sign_in(
                id,
                UserPatch {
                    sign_in_count: Some(1),
                    current_sign_in_at: Some("now".to_string()),
                    ..UserPatch::default()
                },
                Some(token(id, TokenPurpose::Remember, "remember-1")),
            )
            .await
            .unwrap();

        let found = store.find_user_by_id(id).await.unwrap().unwrap();
        assert_eq!(found.sign_in_count, 1);
        assert_eq!(found.current_sign_in_at, "now");
        assert!(store
            .find_token("remember-1", TokenPurpose::Remember)
            .await
            .unwrap()
            .is_some());
    }

    #[tokio::test]
    async fn password_and_lock_revoke_remember_tokens() {
        let store = MemoryStore::new();
        let id = store
            .insert_user(user("a@example.com"))
            .await
            .unwrap()
            .id
            .unwrap();
        store
            .replace_tokens(
                id,
                TokenPurpose::Remember,
                &[token(id, TokenPurpose::Remember, "remember-1")],
            )
            .await
            .unwrap();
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
        assert!(store
            .find_token("remember-1", TokenPurpose::Remember)
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            store
                .find_user_by_id(id)
                .await
                .unwrap()
                .unwrap()
                .encrypted_password,
            "new-hash"
        );

        store
            .replace_tokens(
                id,
                TokenPurpose::Remember,
                &[token(id, TokenPurpose::Remember, "remember-2")],
            )
            .await
            .unwrap();
        store
            .lock_account(
                id,
                UserPatch {
                    locked_at: Some("now".to_string()),
                    ..UserPatch::default()
                },
            )
            .await
            .unwrap();
        assert!(store
            .find_token("remember-2", TokenPurpose::Remember)
            .await
            .unwrap()
            .is_none());
        assert!(store.find_user_by_id(id).await.unwrap().unwrap().locked());
    }

    #[tokio::test]
    async fn totp_is_one_row_per_user() {
        let store = MemoryStore::new();
        let id = store
            .insert_user(user("a@example.com"))
            .await
            .unwrap()
            .id
            .unwrap();
        store
            .upsert_totp(Totp {
                user_id: id,
                secret: "first".to_string(),
                ..Totp::default()
            })
            .await
            .unwrap();
        store
            .upsert_totp(Totp {
                user_id: id,
                secret: "second".to_string(),
                ..Totp::default()
            })
            .await
            .unwrap();
        assert_eq!(store.find_totp(id).await.unwrap().unwrap().secret, "second");
    }

    #[tokio::test]
    async fn user_and_totp_load_together() {
        let store = MemoryStore::new();
        let id = store
            .insert_user(user("a@example.com"))
            .await
            .unwrap()
            .id
            .unwrap();
        let (loaded, totp) = store.find_user_with_totp(id).await.unwrap().unwrap();
        assert_eq!(loaded.email, "a@example.com");
        assert!(totp.is_none());

        store
            .upsert_totp(Totp {
                user_id: id,
                secret: "secret".to_string(),
                enabled_at: "2026-12-13 00:00:00".to_string(),
                ..Totp::default()
            })
            .await
            .unwrap();
        let (loaded, totp) = store.find_user_with_totp(id).await.unwrap().unwrap();
        assert_eq!(loaded.id, Some(id));
        assert!(totp.unwrap().enabled());
    }

    #[tokio::test]
    async fn token_counts_and_delete_are_by_user_and_purpose() {
        let store = MemoryStore::new();
        let first = store
            .insert_user(user("a@example.com"))
            .await
            .unwrap()
            .id
            .unwrap();
        let second = store
            .insert_user(user("b@example.com"))
            .await
            .unwrap()
            .id
            .unwrap();
        store
            .replace_tokens(
                first,
                TokenPurpose::TotpRecovery,
                &[
                    token(first, TokenPurpose::TotpRecovery, "r-1"),
                    token(first, TokenPurpose::TotpRecovery, "r-2"),
                ],
            )
            .await
            .unwrap();
        store
            .replace_tokens(
                second,
                TokenPurpose::TotpRecovery,
                &[token(second, TokenPurpose::TotpRecovery, "r-3")],
            )
            .await
            .unwrap();
        assert_eq!(
            store
                .count_tokens(first, TokenPurpose::TotpRecovery)
                .await
                .unwrap(),
            2
        );
        assert_eq!(
            store
                .delete_tokens(first, TokenPurpose::TotpRecovery)
                .await
                .unwrap(),
            2
        );
        assert_eq!(
            store
                .count_tokens(first, TokenPurpose::TotpRecovery)
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            store
                .count_tokens(second, TokenPurpose::TotpRecovery)
                .await
                .unwrap(),
            1
        );
    }
}
