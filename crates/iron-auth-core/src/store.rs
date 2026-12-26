//! The store contract.
//!
//! A store is the only place that reads or writes auth rows. The core never
//! opens a connection. Every method is async because a SQL store is async.

use std::fmt;

use async_trait::async_trait;

use crate::model::{ApiToken, AuthToken, AuthUser, TokenPurpose, Totp, UserPatch};

/// The result of a store operation.
pub type StoreResult<T> = Result<T, StoreError>;

/// A store failure that the core can explain to a client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    /// The email is already used by another account.
    DuplicateEmail,
    /// A row or unique value conflicts with the current state.
    Conflict(&'static str),
    /// The backend failed. The detail is for logs, never for a client.
    Backend(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::DuplicateEmail => formatter.write_str("email is already in use"),
            StoreError::Conflict(detail) => write!(formatter, "store conflict: {detail}"),
            StoreError::Backend(detail) => write!(formatter, "store backend: {detail}"),
        }
    }
}

impl std::error::Error for StoreError {}

/// Reads and writes auth rows.
///
/// The compound methods are not convenience wrappers. They make the atomic
/// rules explicit:
///
/// * [`AuthStore::consume_token`] deletes the row and returns it in one
///   operation. Two requests cannot both spend a reset link or a recovery code.
/// * [`AuthStore::replace_tokens`] deletes the old set and inserts the new set
///   in one transaction.
/// * [`AuthStore::change_email`] moves the account to a new address and revokes
///   every token that proved ownership of the old one in one transaction.
/// * [`AuthStore::record_sign_in`] updates the tracking columns and inserts the
///   remember token together.
/// * [`AuthStore::set_password`] updates the hash and version, and deletes
///   remember tokens, in one transaction.
/// * [`AuthStore::reset_password`] and [`AuthStore::revoke_sessions`] compute
///   the next session version from the current row and revoke browser/API
///   credentials and one-time links with it.
/// * [`AuthStore::lock_account`] records the lock and deletes remember tokens
///   together.
///
/// A store that cannot meet these rules is not an auth store. It is a CRUD
/// layer with a security bug.
#[async_trait]
pub trait AuthStore: Send + Sync {
    /// Find an account by primary key.
    async fn find_user_by_id(&self, id: i64) -> StoreResult<Option<AuthUser>>;

    /// Find an account by normalized email.
    async fn find_user_by_email(&self, email: &str) -> StoreResult<Option<AuthUser>>;

    /// Find an account by provider subject.
    async fn find_user_by_oauth_subject(&self, subject: &str) -> StoreResult<Option<AuthUser>>;

    /// Insert an account and return it with its assigned id.
    ///
    /// A duplicate email is [`StoreError::DuplicateEmail`]. A duplicate OAuth
    /// subject is [`StoreError::Conflict`].
    async fn insert_user(&self, user: AuthUser) -> StoreResult<AuthUser>;

    /// Update only the columns in the patch.
    ///
    /// This must not update a password. Use [`AuthStore::set_password`] so the
    /// remember tokens are revoked in the same transaction.
    async fn update_user(&self, id: i64, patch: UserPatch) -> StoreResult<()>;

    /// Replace a password hash without touching sessions, tokens or tracking.
    ///
    /// `current_hash` makes this a compare-and-set: the row changes only when
    /// it still holds the hash the caller verified. A concurrent password
    /// change therefore wins, and a rehash cannot bring an old password back.
    ///
    /// Returns `true` when the hash was written and `false` when the row moved
    /// on. A rehash is housekeeping, not a security decision, so the caller
    /// treats an error as "leave it for next time" and never fails a sign-in.
    ///
    /// The default refuses, so an external store keeps compiling. A store that
    /// does not implement it rehashes nothing; sign-in is unchanged.
    async fn rehash_password(
        &self,
        _id: i64,
        _current_hash: &str,
        _new_hash: String,
    ) -> StoreResult<bool> {
        Err(StoreError::Backend(
            "this store does not support password rehash".to_string(),
        ))
    }

    /// Move the account to a new email and revoke every token that proved
    /// ownership of the old address, in one transaction.
    ///
    /// The revoked purposes are reset, confirmation, unlock and magic link.
    /// Remember tokens are not address proofs and stay. The patch must carry
    /// the new email; an empty email is the service's validation error, not a
    /// store error.
    async fn change_email(&self, id: i64, patch: UserPatch) -> StoreResult<()>;

    /// Delete an account and every credential that belongs to it.
    ///
    /// The user row, one-time and remember tokens, API tokens and TOTP state
    /// are removed in one operation. The default refuses, so an external store
    /// keeps compiling and reports that it does not support deletion.
    async fn delete_user(&self, _id: i64) -> StoreResult<()> {
        Err(StoreError::Backend(
            "this store does not support account deletion".to_string(),
        ))
    }

    /// Find a token by digest and purpose.
    async fn find_token(
        &self,
        digest: &str,
        purpose: TokenPurpose,
    ) -> StoreResult<Option<AuthToken>>;

    /// Delete a token and return it, in one atomic operation.
    ///
    /// The digest is unique, so the purpose is a check, not a second key.
    async fn consume_token(
        &self,
        digest: &str,
        purpose: TokenPurpose,
    ) -> StoreResult<Option<AuthToken>>;

    /// Replace every token for one user and purpose.
    ///
    /// The delete and every insert are one transaction. An empty `tokens` slice
    /// removes the old set.
    async fn replace_tokens(
        &self,
        user_id: i64,
        purpose: TokenPurpose,
        tokens: &[AuthToken],
    ) -> StoreResult<()>;

    /// Delete every token for one user and purpose; return the count.
    async fn delete_tokens(&self, user_id: i64, purpose: TokenPurpose) -> StoreResult<u64>;

    /// Count the tokens for one user and purpose.
    async fn count_tokens(&self, user_id: i64, purpose: TokenPurpose) -> StoreResult<u64>;

    /// Store a new API token and return it with its assigned id.
    async fn insert_api_token(&self, token: ApiToken) -> StoreResult<ApiToken>;

    /// Find an API token by digest.
    async fn find_api_token(&self, digest: &str) -> StoreResult<Option<ApiToken>>;

    /// Record that an API token authenticated a request.
    async fn touch_api_token(&self, id: i64, used_at: &str) -> StoreResult<()>;

    /// Revoke one API token owned by an account; return whether it existed.
    async fn delete_api_token(&self, user_id: i64, id: i64) -> StoreResult<bool>;

    /// List every API token owned by an account, oldest first.
    ///
    /// This is required, not optional: a silent empty list would make a store
    /// look correct while hiding the account's live tokens. A store that does
    /// not keep API tokens returns an empty list explicitly.
    async fn list_api_tokens(&self, user_id: i64) -> StoreResult<Vec<ApiToken>>;

    /// Change one token's expiry without replacing its digest.
    ///
    /// Rotation uses this to keep the old token valid for an overlap. The
    /// returned value says whether the token existed and belonged to `user_id`.
    /// The default refuses, so an external store keeps compiling and reports
    /// that it does not support rotation.
    async fn set_api_token_expiry(
        &self,
        _user_id: i64,
        _id: i64,
        _expires_at: String,
    ) -> StoreResult<bool> {
        Err(StoreError::Backend(
            "this store does not support API token rotation".to_string(),
        ))
    }

    /// Insert a replacement token and move the old token's expiry in one
    /// operation.
    ///
    /// The default sequences the two writes but cannot make them atomic. A
    /// store that can transact should override it; both stores in this
    /// workspace do.
    async fn rotate_api_token(
        &self,
        user_id: i64,
        old_id: i64,
        replacement: ApiToken,
        old_expires_at: String,
    ) -> StoreResult<ApiToken> {
        let replacement = self.insert_api_token(replacement).await?;
        if !self
            .set_api_token_expiry(user_id, old_id, old_expires_at)
            .await?
        {
            return Err(StoreError::Conflict("API token not found"));
        }
        Ok(replacement)
    }

    /// Find an account and its TOTP row together.
    ///
    /// `current_user` uses this on every authenticated request. The default
    /// keeps the two calls, so an existing store still compiles; a SQL store
    /// should override it with one join. `MemoryStore` takes one lock.
    async fn find_user_with_totp(&self, id: i64) -> StoreResult<Option<(AuthUser, Option<Totp>)>> {
        let Some(user) = self.find_user_by_id(id).await? else {
            return Ok(None);
        };
        let totp = self.find_totp(id).await?;
        Ok(Some((user, totp)))
    }

    /// Find the TOTP row for an account.
    async fn find_totp(&self, user_id: i64) -> StoreResult<Option<Totp>>;

    /// Insert or replace the TOTP row for an account.
    async fn upsert_totp(&self, totp: Totp) -> StoreResult<()>;

    /// Record `step` as the last authenticator step used by an account.
    ///
    /// Returns `true` only when `step` is newer than the stored step, so one
    /// six-digit code cannot be accepted twice inside its clock window. A
    /// valid code is recorded before the sign-in finishes, which is why this
    /// is a compare-and-set and not a plain save.
    ///
    /// The default reads the row and writes it back, which is not atomic. A
    /// store that can transact should override it; both stores in this
    /// workspace do.
    async fn consume_totp_step(&self, user_id: i64, step: i64) -> StoreResult<bool> {
        let Some(mut row) = self.find_totp(user_id).await? else {
            return Ok(false);
        };
        if row.last_used_step.is_some_and(|last| last >= step) {
            return Ok(false);
        }
        row.last_used_step = Some(step);
        self.upsert_totp(row).await?;
        Ok(true)
    }

    /// Update the sign-in tracking columns and insert the remember token.
    ///
    /// Both writes commit together. A failed insert must not leave a
    /// signed-in session behind.
    async fn record_sign_in(
        &self,
        id: i64,
        patch: UserPatch,
        remember: Option<AuthToken>,
    ) -> StoreResult<()>;

    /// Update the password hash and session version, and delete remember and
    /// API tokens, in one transaction.
    async fn set_password(&self, id: i64, patch: UserPatch) -> StoreResult<()>;

    /// Replace a password, increment the session version from the current
    /// row, and revoke remember/API tokens and other one-time links in one
    /// operation.
    ///
    /// The returned value is the new session version. This is the recovery
    /// path: a version derived before a concurrent password change must not
    /// win. The default sequences a read, [`AuthStore::set_password`] and the
    /// link deletes; a store that can transact must override it so the read
    /// and write share one transaction.
    async fn reset_password(&self, id: i64, encrypted_password: String) -> StoreResult<i64> {
        let user = self
            .find_user_by_id(id)
            .await?
            .ok_or_else(|| StoreError::Backend(format!("auth user {id} no longer exists")))?;
        let version = user.session_version.saturating_add(1);
        self.set_password(
            id,
            UserPatch {
                encrypted_password: Some(encrypted_password),
                session_version: Some(version),
                failed_attempts: Some(0),
                locked_at: Some(String::new()),
                ..UserPatch::default()
            },
        )
        .await?;
        for purpose in [
            TokenPurpose::ResetPassword,
            TokenPurpose::Confirmation,
            TokenPurpose::Unlock,
            TokenPurpose::MagicLink,
        ] {
            self.delete_tokens(id, purpose).await?;
        }
        Ok(version)
    }

    /// Revoke browser/API credentials and one-time links without changing the
    /// password.
    ///
    /// The returned value is the new session version. The default sequences a
    /// read, [`AuthStore::set_password`] and the link deletes; transactional
    /// stores override it.
    async fn revoke_sessions(&self, id: i64) -> StoreResult<i64> {
        let user = self
            .find_user_by_id(id)
            .await?
            .ok_or_else(|| StoreError::Backend(format!("auth user {id} no longer exists")))?;
        let version = user.session_version.saturating_add(1);
        self.set_password(
            id,
            UserPatch {
                session_version: Some(version),
                ..UserPatch::default()
            },
        )
        .await?;
        for purpose in [
            TokenPurpose::ResetPassword,
            TokenPurpose::Confirmation,
            TokenPurpose::Unlock,
            TokenPurpose::MagicLink,
        ] {
            self.delete_tokens(id, purpose).await?;
        }
        Ok(version)
    }

    /// Record a lockout and delete remember tokens in one transaction.
    async fn lock_account(&self, id: i64, patch: UserPatch) -> StoreResult<()>;
}
