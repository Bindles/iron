//! The core store contract over iron's `Database`.
//!
//! `IronStore` is the only place where the neutral auth rules meet iron's ORM.
//! It converts the core models to the rows iron's migrations create, and it
//! keeps the compound writes in one transaction. The core-backed `Auth`
//! service owns this store; there is no second auth implementation.

use std::str::FromStr;

use async_trait::async_trait;
use iron_auth_core::{
    ApiToken as CoreApiToken, AuthStore, AuthToken as CoreToken, AuthUser as CoreUser, Patch,
    StoreError, StoreResult, TokenPurpose, Totp as CoreTotp, UserPatch,
};

use crate::auth::token::{AuthApiToken as IronApiToken, AuthToken as IronToken};
use crate::auth::totp::AuthTotp as IronTotp;
use crate::auth::user::AuthUser as IronUser;
use crate::error::Error;
use crate::orm::{Database, Model};

/// A core [`AuthStore`] backed by iron's `Database`.
///
/// The rare all-or-nothing writes (user insert, email change, password change,
/// token replace or consume, TOTP upsert) run inside one database transaction.
/// The two login-hot paths use ordered writes with compensation instead:
/// `record_sign_in` inserts the remember token, then updates the user, and
/// deletes the token if the update fails; `lock_account` revokes remember
/// tokens, then records the lock. iron's `Database::transaction` snapshots the
/// whole database, so keeping it off every sign-in matters.
#[derive(Clone)]
pub struct IronStore {
    db: Database,
}

impl IronStore {
    /// Wrap a database handle.
    pub fn new(db: Database) -> IronStore {
        IronStore { db }
    }

    /// Wrap a database handle and map its four auth tables under `prefix`.
    pub fn with_table_prefix(db: Database, prefix: &str) -> IronStore {
        IronStore {
            db: db.with_table_prefix(prefix),
        }
    }

    /// The database this store writes to.
    pub fn database(&self) -> &Database {
        &self.db
    }

    async fn transaction<T, F, Fut>(&self, work: F) -> StoreResult<T>
    where
        F: FnOnce(Database) -> Fut,
        Fut: std::future::Future<Output = StoreResult<T>>,
    {
        self.db
            .transaction(|db| async move { work(db).await.map_err(inner_error) })
            .await
            .map_err(decode_error)
    }
}

#[async_trait]
impl AuthStore for IronStore {
    async fn find_user_by_id(&self, id: i64) -> StoreResult<Option<CoreUser>> {
        let user = IronUser::find_optional(&self.db, id)
            .await
            .map_err(backend)?;
        Ok(user.map(core_user))
    }

    async fn find_user_by_email(&self, email: &str) -> StoreResult<Option<CoreUser>> {
        let user = IronUser::find_by(&self.db, "email", email.to_string())
            .await
            .map_err(backend)?;
        Ok(user.map(core_user))
    }

    async fn find_user_by_oauth_subject(&self, subject: &str) -> StoreResult<Option<CoreUser>> {
        let user = IronUser::find_by(&self.db, "oauth_subject", subject.to_string())
            .await
            .map_err(backend)?;
        Ok(user.map(core_user))
    }

    async fn insert_user(&self, user: CoreUser) -> StoreResult<CoreUser> {
        self.transaction(move |db| async move {
            if IronUser::find_by(&db, "email", user.email.clone())
                .await
                .map_err(backend)?
                .is_some()
            {
                return Err(StoreError::DuplicateEmail);
            }
            if let Some(subject) = user.oauth_subject.clone() {
                if IronUser::find_by(&db, "oauth_subject", subject)
                    .await
                    .map_err(backend)?
                    .is_some()
                {
                    return Err(StoreError::Conflict("oauth subject is already linked"));
                }
            }
            let mut row = iron_user(user);
            row.save(&db).await.map_err(unique_user_error)?;
            Ok(core_user(row))
        })
        .await
    }

    async fn update_user(&self, id: i64, patch: UserPatch) -> StoreResult<()> {
        // A single-row write needs no snapshot transaction. Failed passwords
        // below the lockout threshold land here.
        let mut user = load_user(&self.db, id).await?;
        let columns = apply_patch(&mut user, &patch, false)?;
        if columns.is_empty() {
            return Ok(());
        }
        user.update_columns(&self.db, &columns)
            .await
            .map_err(unique_user_error)
    }

    async fn change_email(&self, id: i64, patch: UserPatch) -> StoreResult<()> {
        self.transaction(move |db| async move {
            let mut user = load_user(&db, id).await?;
            let columns = apply_patch(&mut user, &patch, false)?;
            user.update_columns(&db, &columns)
                .await
                .map_err(unique_user_error)?;
            for purpose in [
                TokenPurpose::ResetPassword,
                TokenPurpose::Confirmation,
                TokenPurpose::Unlock,
                TokenPurpose::MagicLink,
            ] {
                delete_tokens_in(&db, id, purpose).await?;
            }
            Ok(())
        })
        .await
    }

    async fn delete_user(&self, id: i64) -> StoreResult<()> {
        self.transaction(move |db| async move {
            let Some(mut user) = IronUser::find_optional(&db, id).await.map_err(backend)? else {
                return Ok(());
            };
            user.destroy(&db).await.map_err(backend)?;
            IronToken::query(&db)
                .where_eq("user_id", id)
                .delete_all()
                .await
                .map_err(backend)?;
            IronApiToken::query(&db)
                .where_eq("user_id", id)
                .delete_all()
                .await
                .map_err(backend)?;
            IronTotp::query(&db)
                .where_eq("user_id", id)
                .delete_all()
                .await
                .map_err(backend)?;
            Ok(())
        })
        .await
    }

    async fn find_token(
        &self,
        digest: &str,
        purpose: TokenPurpose,
    ) -> StoreResult<Option<CoreToken>> {
        let token = IronToken::query(&self.db)
            .where_eq("digest", digest.to_string())
            .where_eq("purpose", purpose.as_str())
            .first()
            .await
            .map_err(backend)?;
        token.map(core_token).transpose()
    }

    async fn consume_token(
        &self,
        digest: &str,
        purpose: TokenPurpose,
    ) -> StoreResult<Option<CoreToken>> {
        self.transaction(move |db| async move {
            let Some(mut row) = IronToken::query(&db)
                .where_eq("digest", digest.to_string())
                .where_eq("purpose", purpose.as_str())
                .first()
                .await
                .map_err(backend)?
            else {
                return Ok(None);
            };
            let token = core_token(row.clone())?;
            row.destroy(&db).await.map_err(backend)?;
            Ok(Some(token))
        })
        .await
    }

    async fn replace_tokens(
        &self,
        user_id: i64,
        purpose: TokenPurpose,
        tokens: &[CoreToken],
    ) -> StoreResult<()> {
        let tokens = tokens.to_vec();
        self.transaction(move |db| async move {
            delete_tokens_in(&db, user_id, purpose).await?;
            for token in &tokens {
                insert_token(&db, token).await?;
            }
            Ok(())
        })
        .await
    }

    async fn delete_tokens(&self, user_id: i64, purpose: TokenPurpose) -> StoreResult<u64> {
        delete_tokens_in(&self.db, user_id, purpose).await
    }

    async fn count_tokens(&self, user_id: i64, purpose: TokenPurpose) -> StoreResult<u64> {
        IronToken::query(&self.db)
            .where_eq("user_id", user_id)
            .where_eq("purpose", purpose.as_str())
            .count()
            .await
            .map_err(backend)
    }

    async fn insert_api_token(&self, token: CoreApiToken) -> StoreResult<CoreApiToken> {
        let mut row = iron_api_token(&token);
        row.id = None;
        row.save(&self.db).await.map_err(unique_token_error)?;
        Ok(core_api_token(row))
    }

    async fn find_api_token(&self, digest: &str) -> StoreResult<Option<CoreApiToken>> {
        let row = IronApiToken::query(&self.db)
            .where_eq("digest", digest.to_string())
            .first()
            .await
            .map_err(backend)?;
        Ok(row.map(core_api_token))
    }

    async fn touch_api_token(&self, id: i64, used_at: &str) -> StoreResult<()> {
        let mut row = IronApiToken::find_optional(&self.db, id)
            .await
            .map_err(backend)?
            .ok_or(StoreError::Conflict("API token not found"))?;
        row.last_used_at = Some(used_at.to_string());
        row.save(&self.db).await.map_err(backend)
    }

    async fn delete_api_token(&self, user_id: i64, id: i64) -> StoreResult<bool> {
        let deleted = IronApiToken::query(&self.db)
            .where_eq("user_id", user_id)
            .where_eq("id", id)
            .delete_all()
            .await
            .map_err(backend)?;
        Ok(deleted > 0)
    }

    async fn list_api_tokens(&self, user_id: i64) -> StoreResult<Vec<CoreApiToken>> {
        let rows = IronApiToken::query(&self.db)
            .where_eq("user_id", user_id)
            .all()
            .await
            .map_err(backend)?;
        let mut tokens: Vec<CoreApiToken> = rows.into_iter().map(core_api_token).collect();
        tokens.sort_by_key(|token| token.id.unwrap_or(i64::MAX));
        Ok(tokens)
    }

    async fn set_api_token_expiry(
        &self,
        user_id: i64,
        id: i64,
        expires_at: String,
    ) -> StoreResult<bool> {
        let mut row = IronApiToken::query(&self.db)
            .where_eq("user_id", user_id)
            .where_eq("id", id)
            .first()
            .await
            .map_err(backend)?;
        let Some(row) = row.as_mut() else {
            return Ok(false);
        };
        row.expires_at = expires_at;
        row.save(&self.db).await.map_err(backend)?;
        Ok(true)
    }

    async fn rotate_api_token(
        &self,
        user_id: i64,
        old_id: i64,
        replacement: CoreApiToken,
        old_expires_at: String,
    ) -> StoreResult<CoreApiToken> {
        self.transaction(move |db| async move {
            let mut old = IronApiToken::query(&db)
                .where_eq("user_id", user_id)
                .where_eq("id", old_id)
                .first()
                .await
                .map_err(backend)?
                .ok_or(StoreError::Conflict("API token not found"))?;
            let mut row = iron_api_token(&replacement);
            row.id = None;
            row.save(&db).await.map_err(unique_token_error)?;
            old.expires_at = old_expires_at;
            old.save(&db).await.map_err(backend)?;
            Ok(core_api_token(row))
        })
        .await
    }

    async fn find_totp(&self, user_id: i64) -> StoreResult<Option<CoreTotp>> {
        let row = IronTotp::find_by(&self.db, "user_id", user_id)
            .await
            .map_err(backend)?;
        Ok(row.map(core_totp))
    }

    async fn upsert_totp(&self, totp: CoreTotp) -> StoreResult<()> {
        self.transaction(move |db| async move {
            match IronTotp::find_by(&db, "user_id", totp.user_id)
                .await
                .map_err(backend)?
            {
                Some(mut row) => {
                    row.secret = totp.secret.clone();
                    row.enabled_at = totp.enabled_at.clone();
                    row.update_columns(&db, &["secret", "enabled_at"])
                        .await
                        .map_err(unique_token_error)
                }
                None => {
                    let mut row = IronTotp {
                        user_id: totp.user_id,
                        secret: totp.secret.clone(),
                        enabled_at: totp.enabled_at.clone(),
                        last_used_step: totp.last_used_step,
                        ..IronTotp::default()
                    };
                    row.save(&db).await.map_err(unique_token_error)
                }
            }
        })
        .await
    }

    async fn consume_totp_step(&self, user_id: i64, step: i64) -> StoreResult<bool> {
        // The transaction makes the read and the write one unit. A store that
        // can run a conditional UPDATE should compare in the statement itself;
        // iron's ORM has no portable compared update, so the row is read and
        // written inside one database transaction instead.
        self.transaction(move |db| async move {
            let Some(mut row) = IronTotp::find_by(&db, "user_id", user_id)
                .await
                .map_err(backend)?
            else {
                return Ok(false);
            };
            if row.last_used_step.is_some_and(|last| last >= step) {
                return Ok(false);
            }
            row.last_used_step = Some(step);
            row.update_columns(&db, &["last_used_step"])
                .await
                .map_err(backend)?;
            Ok(true)
        })
        .await
    }

    async fn record_sign_in(
        &self,
        id: i64,
        patch: UserPatch,
        remember: Option<CoreToken>,
    ) -> StoreResult<()> {
        // Hot path: no whole-database snapshot. A crash after the token insert
        // leaves an orphan token whose raw value is never returned, so it
        // cannot be used. An error deletes it before the caller sees the
        // failure.
        let mut user = load_user(&self.db, id).await?;
        let columns = apply_patch(&mut user, &patch, false)?;
        if let Some(token) = &remember {
            // Only the most recent remember token stays valid. A copied older
            // cookie must not keep a second device signed in.
            delete_tokens_in(&self.db, id, TokenPurpose::Remember).await?;
            insert_token(&self.db, token).await?;
        }
        if let Err(error) = user.update_columns(&self.db, &columns).await {
            if let Some(token) = remember {
                let _ = IronToken::query(&self.db)
                    .where_eq("digest", token.digest)
                    .delete_all()
                    .await;
            }
            return Err(unique_user_error(error));
        }
        Ok(())
    }

    async fn set_password(&self, id: i64, patch: UserPatch) -> StoreResult<()> {
        self.transaction(move |db| async move {
            let mut user = load_user(&db, id).await?;
            let columns = apply_patch(&mut user, &patch, true)?;
            user.update_columns(&db, &columns)
                .await
                .map_err(unique_user_error)?;
            delete_tokens_in(&db, id, TokenPurpose::Remember).await?;
            IronApiToken::query(&db)
                .where_eq("user_id", id)
                .delete_all()
                .await
                .map_err(backend)?;
            Ok(())
        })
        .await
    }

    async fn rehash_password(
        &self,
        id: i64,
        current_hash: &str,
        new_hash: String,
    ) -> StoreResult<bool> {
        // Compare and write inside one transaction. This is a hash refresh,
        // not a credential change: no session version, token or counter moves.
        let current_hash = current_hash.to_string();
        self.transaction(move |db| async move {
            let Some(mut user) = IronUser::find_optional(&db, id).await.map_err(backend)? else {
                return Ok(false);
            };
            if user.encrypted_password != current_hash {
                return Ok(false);
            }
            user.encrypted_password = new_hash;
            user.update_columns(&db, &["encrypted_password"])
                .await
                .map_err(backend)?;
            Ok(true)
        })
        .await
    }

    async fn reset_password(&self, id: i64, encrypted_password: String) -> StoreResult<i64> {
        self.transaction(move |db| async move {
            let mut user = load_user(&db, id).await?;
            let version = user.session_version.saturating_add(1);
            let patch = UserPatch {
                encrypted_password: Some(encrypted_password),
                session_version: Some(version),
                failed_attempts: Some(0),
                locked_at: Some(String::new()),
                ..UserPatch::default()
            };
            let columns = apply_patch(&mut user, &patch, true)?;
            user.update_columns(&db, &columns)
                .await
                .map_err(unique_user_error)?;
            delete_credentials_in(&db, id).await?;
            Ok(version)
        })
        .await
    }

    async fn revoke_sessions(&self, id: i64) -> StoreResult<i64> {
        self.transaction(move |db| async move {
            let mut user = load_user(&db, id).await?;
            let version = user.session_version.saturating_add(1);
            let patch = UserPatch {
                session_version: Some(version),
                ..UserPatch::default()
            };
            let columns = apply_patch(&mut user, &patch, false)?;
            user.update_columns(&db, &columns)
                .await
                .map_err(unique_user_error)?;
            delete_credentials_in(&db, id).await?;
            Ok(version)
        })
        .await
    }

    async fn lock_account(&self, id: i64, patch: UserPatch) -> StoreResult<()> {
        // Revoke first, then lock. A failure after the revoke leaves the
        // browser signed out but the account not locked; a failure after the
        // lock could otherwise leave remember tokens valid after the lock
        // expires.
        let mut user = load_user(&self.db, id).await?;
        let columns = apply_patch(&mut user, &patch, false)?;
        delete_tokens_in(&self.db, id, TokenPurpose::Remember).await?;
        user.update_columns(&self.db, &columns)
            .await
            .map_err(unique_user_error)
    }
}

async fn load_user(db: &Database, id: i64) -> StoreResult<IronUser> {
    IronUser::find_optional(db, id)
        .await
        .map_err(backend)?
        .ok_or_else(|| StoreError::Backend(format!("auth user {id} no longer exists")))
}

async fn delete_tokens_in(db: &Database, user_id: i64, purpose: TokenPurpose) -> StoreResult<u64> {
    IronToken::query(db)
        .where_eq("user_id", user_id)
        .where_eq("purpose", purpose.as_str())
        .delete_all()
        .await
        .map_err(backend)
}

async fn delete_credentials_in(db: &Database, user_id: i64) -> StoreResult<()> {
    delete_tokens_in(db, user_id, TokenPurpose::Remember).await?;
    for purpose in [
        TokenPurpose::ResetPassword,
        TokenPurpose::Confirmation,
        TokenPurpose::Unlock,
        TokenPurpose::MagicLink,
    ] {
        delete_tokens_in(db, user_id, purpose).await?;
    }
    IronApiToken::query(db)
        .where_eq("user_id", user_id)
        .delete_all()
        .await
        .map_err(backend)?;
    Ok(())
}

async fn insert_token(db: &Database, token: &CoreToken) -> StoreResult<()> {
    let mut row = iron_token(token)?;
    row.id = None;
    row.save(db).await.map_err(unique_token_error)
}

fn apply_patch(
    user: &mut IronUser,
    patch: &UserPatch,
    allow_password: bool,
) -> StoreResult<Vec<&'static str>> {
    let mut columns = Vec::new();
    if let Some(value) = &patch.email {
        user.email = value.clone();
        columns.push("email");
    }
    if let Some(value) = &patch.encrypted_password {
        if !allow_password {
            return Err(StoreError::Conflict(
                "use set_password for password changes",
            ));
        }
        user.encrypted_password = value.clone();
        columns.push("encrypted_password");
    }
    if let Some(value) = &patch.confirmed_at {
        user.confirmed_at = value.clone();
        columns.push("confirmed_at");
    }
    if let Some(value) = patch.failed_attempts {
        user.failed_attempts = value;
        columns.push("failed_attempts");
    }
    if let Some(value) = &patch.locked_at {
        user.locked_at = value.clone();
        columns.push("locked_at");
    }
    if let Some(value) = patch.sign_in_count {
        user.sign_in_count = value;
        columns.push("sign_in_count");
    }
    if let Some(value) = &patch.current_sign_in_at {
        user.current_sign_in_at = value.clone();
        columns.push("current_sign_in_at");
    }
    if let Some(value) = &patch.last_sign_in_at {
        user.last_sign_in_at = value.clone();
        columns.push("last_sign_in_at");
    }
    if let Some(value) = &patch.current_sign_in_ip {
        user.current_sign_in_ip = value.clone();
        columns.push("current_sign_in_ip");
    }
    if let Some(value) = &patch.last_sign_in_ip {
        user.last_sign_in_ip = value.clone();
        columns.push("last_sign_in_ip");
    }
    if let Some(value) = patch.session_version {
        user.session_version = value;
        columns.push("session_version");
    }
    if let Some(value) = &patch.oauth_provider {
        user.oauth_provider = value.clone();
        columns.push("oauth_provider");
    }
    match &patch.oauth_subject {
        Patch::Keep => {}
        Patch::Set(value) => {
            user.oauth_subject = Some(value.clone());
            columns.push("oauth_subject");
        }
        Patch::Clear => {
            user.oauth_subject = None;
            columns.push("oauth_subject");
        }
    }
    Ok(columns)
}

fn core_user(user: IronUser) -> CoreUser {
    CoreUser {
        id: user.id,
        email: user.email,
        encrypted_password: user.encrypted_password,
        confirmed_at: user.confirmed_at,
        failed_attempts: user.failed_attempts,
        locked_at: user.locked_at,
        sign_in_count: user.sign_in_count,
        current_sign_in_at: user.current_sign_in_at,
        last_sign_in_at: user.last_sign_in_at,
        current_sign_in_ip: user.current_sign_in_ip,
        last_sign_in_ip: user.last_sign_in_ip,
        session_version: user.session_version,
        oauth_provider: user.oauth_provider,
        oauth_subject: user.oauth_subject,
        created_at: canonical_timestamp(user.created_at),
        updated_at: canonical_timestamp(user.updated_at),
    }
}

/// iron's model save writes RFC 3339 timestamps. The core's public shape is
/// the canonical `YYYY-MM-DD HH:MM:SS` spelling, so convert at this boundary.
fn canonical_timestamp(value: String) -> String {
    crate::time::unix_from(&value)
        .map(|seconds| crate::time::UtcTime::from_unix(seconds).to_db())
        .unwrap_or(value)
}

fn iron_user(user: CoreUser) -> IronUser {
    IronUser {
        id: user.id,
        email: user.email,
        encrypted_password: user.encrypted_password,
        confirmed_at: user.confirmed_at,
        failed_attempts: user.failed_attempts,
        locked_at: user.locked_at,
        sign_in_count: user.sign_in_count,
        current_sign_in_at: user.current_sign_in_at,
        last_sign_in_at: user.last_sign_in_at,
        current_sign_in_ip: user.current_sign_in_ip,
        last_sign_in_ip: user.last_sign_in_ip,
        session_version: user.session_version,
        oauth_provider: user.oauth_provider,
        oauth_subject: user.oauth_subject,
        created_at: user.created_at,
        updated_at: user.updated_at,
    }
}

fn core_token(token: IronToken) -> StoreResult<CoreToken> {
    let purpose = TokenPurpose::from_str(&token.purpose).map_err(|error| {
        StoreError::Backend(format!("stored token has an unknown purpose: {error}"))
    })?;
    Ok(CoreToken {
        id: token.id,
        user_id: token.user_id,
        purpose,
        digest: token.digest,
        expires_at: token.expires_at,
        created_at: token.created_at,
        updated_at: token.updated_at,
    })
}

fn iron_token(token: &CoreToken) -> StoreResult<IronToken> {
    Ok(IronToken {
        id: token.id,
        user_id: token.user_id,
        purpose: token.purpose.as_str().to_string(),
        digest: token.digest.clone(),
        expires_at: token.expires_at.clone(),
        created_at: token.created_at.clone(),
        updated_at: token.updated_at.clone(),
    })
}

fn core_api_token(row: IronApiToken) -> CoreApiToken {
    CoreApiToken {
        id: row.id,
        user_id: row.user_id,
        name: row.name,
        digest: row.digest,
        scopes: split_scopes(row.scopes.as_deref().unwrap_or("")),
        expires_at: row.expires_at,
        last_used_at: row.last_used_at,
        created_at: row.created_at,
        updated_at: row.updated_at,
    }
}

fn iron_api_token(token: &CoreApiToken) -> IronApiToken {
    IronApiToken {
        id: token.id,
        user_id: token.user_id,
        name: token.name.clone(),
        digest: token.digest.clone(),
        scopes: (!token.scopes.is_empty()).then(|| token.scopes.join(",")),
        expires_at: token.expires_at.clone(),
        last_used_at: token.last_used_at.clone(),
        created_at: token.created_at.clone(),
        updated_at: token.updated_at.clone(),
    }
}

fn core_totp(row: IronTotp) -> CoreTotp {
    CoreTotp {
        id: row.id,
        user_id: row.user_id,
        secret: row.secret,
        enabled_at: row.enabled_at,
        created_at: row.created_at,
        updated_at: row.updated_at,
        last_used_step: row.last_used_step,
    }
}

fn split_scopes(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|scope| !scope.is_empty())
        .map(str::to_string)
        .collect()
}

fn backend(error: Error) -> StoreError {
    StoreError::Backend(error.message().to_string())
}

fn unique_user_error(error: Error) -> StoreError {
    if is_unique(&error) {
        StoreError::DuplicateEmail
    } else {
        backend(error)
    }
}

fn unique_token_error(error: Error) -> StoreError {
    if is_unique(&error) {
        StoreError::Conflict("a unique auth row already exists")
    } else {
        backend(error)
    }
}

fn is_unique(error: &Error) -> bool {
    let message = error.message().to_ascii_lowercase();
    message.contains("unique") || message.contains("duplicate")
}

fn inner_error(error: StoreError) -> Error {
    match error {
        StoreError::DuplicateEmail => Error::database("auth: duplicate email"),
        StoreError::Conflict(detail) => Error::database(format!("auth: conflict: {detail}")),
        StoreError::Backend(detail) => Error::database(format!("auth: backend: {detail}")),
    }
}

fn decode_error(error: Error) -> StoreError {
    let message = error.message();
    if message == "auth: duplicate email" {
        return StoreError::DuplicateEmail;
    }
    if let Some(detail) = message.strip_prefix("auth: conflict: ") {
        if detail == "oauth subject is already linked" {
            return StoreError::Conflict("oauth subject is already linked");
        }
        return StoreError::Conflict("a unique auth row already exists");
    }
    if let Some(detail) = message.strip_prefix("auth: backend: ") {
        return StoreError::Backend(detail.to_string());
    }
    StoreError::Backend(message.to_string())
}
