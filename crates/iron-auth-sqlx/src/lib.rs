//! SQLx stores for the framework-neutral iron auth core.
//!
//! Each backend has its own `AuthStore` implementation and its own SQL because
//! placeholders, upserts and `RETURNING` differ. The stores bind every value
//! and never build a query from user data. They never run a migration when a
//! store is constructed: the application runs the backend's [`sqlx::migrate`]
//! [`MIGRATOR`](sqlite::MIGRATOR) (or copies the SQL into its own migrator).
//!
//! The features select the compiled backends: `sqlite` (default), `postgres`
//! and `mysql`.
//!
//! ```rust,ignore
//! use iron_auth_sqlx::sqlite::{SqliteStore, MIGRATOR};
//!
//! MIGRATOR.run(&pool).await?;
//! let store = SqliteStore::new(pool);
//! ```

#[cfg(any(feature = "sqlite", feature = "postgres", feature = "mysql"))]
mod rows;
#[cfg(any(feature = "sqlite", feature = "postgres", feature = "mysql"))]
mod time;

#[cfg(feature = "mysql")]
mod mysql_backend;
#[cfg(feature = "postgres")]
mod postgres_backend;
#[cfg(feature = "sqlite")]
mod sqlite_backend;

#[cfg(feature = "sqlite")]
pub mod sqlite {
    //! SQLite store and migrations.
    pub use crate::sqlite_backend::{SqliteStore, MIGRATOR};
}

#[cfg(feature = "postgres")]
pub mod postgres {
    //! PostgreSQL store and migrations.
    pub use crate::postgres_backend::{PostgresStore, MIGRATOR};
}

#[cfg(feature = "mysql")]
pub mod mysql {
    //! MySQL store and migrations.
    pub use crate::mysql_backend::{MySqlStore, MIGRATOR};
}

#[cfg(feature = "mysql")]
pub use mysql::MySqlStore;
#[cfg(feature = "postgres")]
pub use postgres::PostgresStore;
#[cfg(feature = "sqlite")]
pub use sqlite::SqliteStore;

macro_rules! impl_store {
    ($store:ident, $db:ty, $sql:ident) => {
        #[derive(Clone)]
        pub struct $store {
            pool: sqlx::Pool<$db>,
        }

        impl $store {
            /// Wrap a SQLx pool. Construction never runs a migration.
            pub fn new(pool: sqlx::Pool<$db>) -> Self {
                Self { pool }
            }

            /// The pool this store reads and writes.
            pub fn pool(&self) -> &sqlx::Pool<$db> {
                &self.pool
            }

            async fn run_user_update_pool(
                &self,
                id: i64,
                sql_text: String,
                binds: Vec<crate::rows::Bind>,
            ) -> Result<u64, sqlx::Error> {
                let mut query = sqlx::query::<$db>(sqlx::AssertSqlSafe(sql_text));
                for value in binds {
                    query = match value {
                        crate::rows::Bind::Text(v) => query.bind(v),
                        crate::rows::Bind::OptText(v) => query.bind(v),
                        crate::rows::Bind::Int32(v) => query.bind(v),
                    };
                }
                Ok(query.bind(id).execute(&self.pool).await?.rows_affected())
            }

            async fn run_user_update_tx(
                &self,
                tx: &mut sqlx::Transaction<'_, $db>,
                id: i64,
                sql_text: String,
                binds: Vec<crate::rows::Bind>,
            ) -> Result<u64, sqlx::Error> {
                let mut query = sqlx::query::<$db>(sqlx::AssertSqlSafe(sql_text));
                for value in binds {
                    query = match value {
                        crate::rows::Bind::Text(v) => query.bind(v),
                        crate::rows::Bind::OptText(v) => query.bind(v),
                        crate::rows::Bind::Int32(v) => query.bind(v),
                    };
                }
                Ok(query.bind(id).execute(&mut **tx).await?.rows_affected())
            }

            async fn delete_credentials_tx(
                &self,
                tx: &mut sqlx::Transaction<'_, $db>,
                id: i64,
            ) -> Result<(), sqlx::Error> {
                for purpose in [
                    iron_auth_core::TokenPurpose::Remember,
                    iron_auth_core::TokenPurpose::ResetPassword,
                    iron_auth_core::TokenPurpose::Confirmation,
                    iron_auth_core::TokenPurpose::Unlock,
                    iron_auth_core::TokenPurpose::MagicLink,
                ] {
                    sqlx::query::<$db>($sql::DELETE_TOKENS)
                        .bind(id)
                        .bind(purpose.as_str())
                        .execute(&mut **tx)
                        .await?;
                }
                sqlx::query::<$db>($sql::DELETE_USER_API_TOKENS)
                    .bind(id)
                    .execute(&mut **tx)
                    .await?;
                Ok(())
            }
        }

        #[async_trait]
        impl iron_auth_core::AuthStore for $store {
            async fn find_user_by_id(
                &self,
                id: i64,
            ) -> iron_auth_core::StoreResult<Option<iron_auth_core::AuthUser>> {
                let row = sqlx::query_as::<$db, crate::rows::UserRow>($sql::SELECT_USER_BY_ID)
                    .bind(id)
                    .fetch_optional(&self.pool)
                    .await
                    .map_err(crate::rows::backend)?;
                Ok(row.map(crate::rows::user_from_row))
            }

            async fn find_user_by_email(
                &self,
                email: &str,
            ) -> iron_auth_core::StoreResult<Option<iron_auth_core::AuthUser>> {
                let row = sqlx::query_as::<$db, crate::rows::UserRow>($sql::SELECT_USER_BY_EMAIL)
                    .bind(email.to_string())
                    .fetch_optional(&self.pool)
                    .await
                    .map_err(crate::rows::backend)?;
                Ok(row.map(crate::rows::user_from_row))
            }

            async fn find_user_by_oauth_subject(
                &self,
                subject: &str,
            ) -> iron_auth_core::StoreResult<Option<iron_auth_core::AuthUser>> {
                let row =
                    sqlx::query_as::<$db, crate::rows::UserRow>($sql::SELECT_USER_BY_OAUTH_SUBJECT)
                        .bind(subject.to_string())
                        .fetch_optional(&self.pool)
                        .await
                        .map_err(crate::rows::backend)?;
                Ok(row.map(crate::rows::user_from_row))
            }

            async fn insert_user(
                &self,
                user: iron_auth_core::AuthUser,
            ) -> iron_auth_core::StoreResult<iron_auth_core::AuthUser> {
                let mut user = user;
                let now = crate::time::now();
                if user.created_at.is_empty() {
                    user.created_at = now.clone();
                }
                user.updated_at = now;
                let id = $sql::insert_user(&self.pool, &user)
                    .await
                    .map_err(crate::rows::map_user_insert_error)?;
                user.id = Some(id);
                Ok(user)
            }

            async fn update_user(
                &self,
                id: i64,
                patch: iron_auth_core::UserPatch,
            ) -> iron_auth_core::StoreResult<()> {
                let now = crate::time::now();
                let (sql_text, binds) =
                    crate::rows::user_update_sql($sql::POSTGRES, &patch, false, &now)?;
                let affected = self
                    .run_user_update_pool(id, sql_text, binds)
                    .await
                    .map_err(crate::rows::map_user_update_error)?;
                if affected == 0 {
                    return Err(iron_auth_core::StoreError::Conflict("user not found"));
                }
                Ok(())
            }

            async fn change_email(
                &self,
                id: i64,
                patch: iron_auth_core::UserPatch,
            ) -> iron_auth_core::StoreResult<()> {
                let now = crate::time::now();
                let (sql_text, binds) =
                    crate::rows::user_update_sql($sql::POSTGRES, &patch, false, &now)?;
                let mut tx = self.pool.begin().await.map_err(crate::rows::backend)?;
                let affected = self
                    .run_user_update_tx(&mut tx, id, sql_text, binds)
                    .await
                    .map_err(crate::rows::map_user_update_error)?;
                if affected == 0 {
                    return Err(iron_auth_core::StoreError::Conflict("user not found"));
                }
                for purpose in [
                    iron_auth_core::TokenPurpose::ResetPassword,
                    iron_auth_core::TokenPurpose::Confirmation,
                    iron_auth_core::TokenPurpose::Unlock,
                    iron_auth_core::TokenPurpose::MagicLink,
                ] {
                    sqlx::query::<$db>($sql::DELETE_TOKENS)
                        .bind(id)
                        .bind(purpose.as_str())
                        .execute(&mut *tx)
                        .await
                        .map_err(crate::rows::backend)?;
                }
                tx.commit().await.map_err(crate::rows::backend)?;
                Ok(())
            }

            async fn delete_user(&self, id: i64) -> iron_auth_core::StoreResult<()> {
                let mut tx = self.pool.begin().await.map_err(crate::rows::backend)?;
                for statement in [
                    $sql::DELETE_USER_TOKENS,
                    $sql::DELETE_USER_API_TOKENS,
                    $sql::DELETE_USER_TOTP,
                    $sql::DELETE_USER,
                ] {
                    sqlx::query::<$db>(statement)
                        .bind(id)
                        .execute(&mut *tx)
                        .await
                        .map_err(crate::rows::backend)?;
                }
                tx.commit().await.map_err(crate::rows::backend)?;
                Ok(())
            }

            async fn find_token(
                &self,
                digest: &str,
                purpose: iron_auth_core::TokenPurpose,
            ) -> iron_auth_core::StoreResult<Option<iron_auth_core::AuthToken>> {
                let row = sqlx::query_as::<$db, crate::rows::TokenRow>($sql::FIND_TOKEN)
                    .bind(digest.to_string())
                    .bind(purpose.as_str())
                    .fetch_optional(&self.pool)
                    .await
                    .map_err(crate::rows::backend)?;
                row.map(crate::rows::token_from_row).transpose()
            }

            async fn consume_token(
                &self,
                digest: &str,
                purpose: iron_auth_core::TokenPurpose,
            ) -> iron_auth_core::StoreResult<Option<iron_auth_core::AuthToken>> {
                let row = $sql::consume_token(&self.pool, digest, purpose.as_str())
                    .await
                    .map_err(crate::rows::backend)?;
                row.map(crate::rows::token_from_row).transpose()
            }

            async fn replace_tokens(
                &self,
                user_id: i64,
                purpose: iron_auth_core::TokenPurpose,
                tokens: &[iron_auth_core::AuthToken],
            ) -> iron_auth_core::StoreResult<()> {
                let mut tx = self.pool.begin().await.map_err(crate::rows::backend)?;
                sqlx::query::<$db>($sql::DELETE_TOKENS)
                    .bind(user_id)
                    .bind(purpose.as_str())
                    .execute(&mut *tx)
                    .await
                    .map_err(crate::rows::backend)?;
                for token in tokens {
                    if token.digest.is_empty() {
                        return Err(iron_auth_core::StoreError::Conflict(
                            "token digest is empty",
                        ));
                    }
                    sqlx::query::<$db>($sql::INSERT_TOKEN)
                        .bind(user_id)
                        .bind(purpose.as_str())
                        .bind(token.digest.as_str())
                        .bind(token.expires_at.as_str())
                        .bind(token.created_at.as_str())
                        .bind(token.updated_at.as_str())
                        .execute(&mut *tx)
                        .await
                        .map_err(crate::rows::map_token_error)?;
                }
                tx.commit().await.map_err(crate::rows::backend)?;
                Ok(())
            }

            async fn delete_tokens(
                &self,
                user_id: i64,
                purpose: iron_auth_core::TokenPurpose,
            ) -> iron_auth_core::StoreResult<u64> {
                let result = sqlx::query::<$db>($sql::DELETE_TOKENS)
                    .bind(user_id)
                    .bind(purpose.as_str())
                    .execute(&self.pool)
                    .await
                    .map_err(crate::rows::backend)?;
                Ok(result.rows_affected())
            }

            async fn count_tokens(
                &self,
                user_id: i64,
                purpose: iron_auth_core::TokenPurpose,
            ) -> iron_auth_core::StoreResult<u64> {
                let count = sqlx::query_scalar::<$db, i64>($sql::COUNT_TOKENS)
                    .bind(user_id)
                    .bind(purpose.as_str())
                    .fetch_one(&self.pool)
                    .await
                    .map_err(crate::rows::backend)?;
                Ok(count.max(0) as u64)
            }

            async fn insert_api_token(
                &self,
                token: iron_auth_core::ApiToken,
            ) -> iron_auth_core::StoreResult<iron_auth_core::ApiToken> {
                if token.digest.is_empty() {
                    return Err(iron_auth_core::StoreError::Conflict(
                        "API token digest is empty",
                    ));
                }
                let mut token = token;
                let now = crate::time::now();
                if token.created_at.is_empty() {
                    token.created_at = now.clone();
                }
                token.updated_at = now;
                let id = $sql::insert_api_token(&self.pool, &token)
                    .await
                    .map_err(crate::rows::map_api_token_error)?;
                token.id = Some(id);
                Ok(token)
            }

            async fn find_api_token(
                &self,
                digest: &str,
            ) -> iron_auth_core::StoreResult<Option<iron_auth_core::ApiToken>> {
                let row = sqlx::query_as::<$db, crate::rows::ApiTokenRow>(
                    $sql::SELECT_API_TOKEN_BY_DIGEST,
                )
                .bind(digest.to_string())
                .fetch_optional(&self.pool)
                .await
                .map_err(crate::rows::backend)?;
                Ok(row.map(crate::rows::api_token_from_row))
            }

            async fn touch_api_token(
                &self,
                id: i64,
                used_at: &str,
            ) -> iron_auth_core::StoreResult<()> {
                let affected = sqlx::query::<$db>($sql::TOUCH_API_TOKEN)
                    .bind(used_at.to_string())
                    .bind(crate::time::now())
                    .bind(id)
                    .execute(&self.pool)
                    .await
                    .map_err(crate::rows::backend)?
                    .rows_affected();
                if affected == 0 {
                    return Err(iron_auth_core::StoreError::Conflict("API token not found"));
                }
                Ok(())
            }

            async fn delete_api_token(
                &self,
                user_id: i64,
                id: i64,
            ) -> iron_auth_core::StoreResult<bool> {
                let affected = sqlx::query::<$db>($sql::DELETE_API_TOKEN)
                    .bind(user_id)
                    .bind(id)
                    .execute(&self.pool)
                    .await
                    .map_err(crate::rows::backend)?
                    .rows_affected();
                Ok(affected > 0)
            }

            async fn list_api_tokens(
                &self,
                user_id: i64,
            ) -> iron_auth_core::StoreResult<Vec<iron_auth_core::ApiToken>> {
                let rows = sqlx::query_as::<$db, crate::rows::ApiTokenRow>($sql::LIST_API_TOKENS)
                    .bind(user_id)
                    .fetch_all(&self.pool)
                    .await
                    .map_err(crate::rows::backend)?;
                Ok(rows
                    .into_iter()
                    .map(crate::rows::api_token_from_row)
                    .collect())
            }

            async fn set_api_token_expiry(
                &self,
                user_id: i64,
                id: i64,
                expires_at: String,
            ) -> iron_auth_core::StoreResult<bool> {
                let affected = sqlx::query::<$db>($sql::SET_API_TOKEN_EXPIRY)
                    .bind(expires_at)
                    .bind(crate::time::now())
                    .bind(user_id)
                    .bind(id)
                    .execute(&self.pool)
                    .await
                    .map_err(crate::rows::backend)?
                    .rows_affected();
                Ok(affected > 0)
            }

            async fn rotate_api_token(
                &self,
                user_id: i64,
                old_id: i64,
                replacement: iron_auth_core::ApiToken,
                old_expires_at: String,
            ) -> iron_auth_core::StoreResult<iron_auth_core::ApiToken> {
                if replacement.digest.is_empty() {
                    return Err(iron_auth_core::StoreError::Conflict(
                        "API token digest is empty",
                    ));
                }
                let now = crate::time::now();
                let mut replacement = replacement;
                let mut tx = self.pool.begin().await.map_err(crate::rows::backend)?;
                let old =
                    sqlx::query_as::<$db, crate::rows::ApiTokenRow>($sql::SELECT_API_TOKEN_BY_ID)
                        .bind(user_id)
                        .bind(old_id)
                        .fetch_optional(&mut *tx)
                        .await
                        .map_err(crate::rows::backend)?;
                if old.is_none() {
                    return Err(iron_auth_core::StoreError::Conflict("API token not found"));
                }
                if replacement.created_at.is_empty() {
                    replacement.created_at = now.clone();
                }
                replacement.updated_at = now.clone();
                let id = $sql::insert_api_token(&mut *tx, &replacement)
                    .await
                    .map_err(crate::rows::map_api_token_error)?;
                replacement.id = Some(id);
                let affected = sqlx::query::<$db>($sql::SET_API_TOKEN_EXPIRY)
                    .bind(old_expires_at)
                    .bind(now)
                    .bind(user_id)
                    .bind(old_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(crate::rows::backend)?
                    .rows_affected();
                if affected == 0 {
                    return Err(iron_auth_core::StoreError::Conflict("API token not found"));
                }
                tx.commit().await.map_err(crate::rows::backend)?;
                Ok(replacement)
            }

            async fn find_user_with_totp(
                &self,
                id: i64,
            ) -> iron_auth_core::StoreResult<
                Option<(iron_auth_core::AuthUser, Option<iron_auth_core::Totp>)>,
            > {
                let row =
                    sqlx::query_as::<$db, crate::rows::UserTotpRow>($sql::SELECT_USER_WITH_TOTP)
                        .bind(id)
                        .fetch_optional(&self.pool)
                        .await
                        .map_err(crate::rows::backend)?;
                Ok(row.map(crate::rows::user_and_totp_from_row))
            }

            async fn find_totp(
                &self,
                user_id: i64,
            ) -> iron_auth_core::StoreResult<Option<iron_auth_core::Totp>> {
                let row = sqlx::query_as::<$db, crate::rows::TotpRow>($sql::SELECT_TOTP)
                    .bind(user_id)
                    .fetch_optional(&self.pool)
                    .await
                    .map_err(crate::rows::backend)?;
                Ok(row.map(crate::rows::totp_from_row))
            }

            async fn upsert_totp(
                &self,
                totp: iron_auth_core::Totp,
            ) -> iron_auth_core::StoreResult<()> {
                sqlx::query::<$db>($sql::UPSERT_TOTP)
                    .bind(totp.user_id)
                    .bind(totp.secret.as_str())
                    .bind(totp.enabled_at.as_str())
                    .bind(totp.created_at.as_str())
                    .bind(totp.updated_at.as_str())
                    .bind(totp.last_used_step)
                    .execute(&self.pool)
                    .await
                    .map_err(crate::rows::map_token_error)?;
                Ok(())
            }

            async fn consume_totp_step(
                &self,
                user_id: i64,
                step: i64,
            ) -> iron_auth_core::StoreResult<bool> {
                let affected = sqlx::query::<$db>($sql::CLAIM_TOTP_STEP)
                    .bind(step)
                    .bind(crate::time::now())
                    .bind(user_id)
                    .bind(step)
                    .execute(&self.pool)
                    .await
                    .map_err(crate::rows::backend)?
                    .rows_affected();
                Ok(affected > 0)
            }

            async fn record_sign_in(
                &self,
                id: i64,
                patch: iron_auth_core::UserPatch,
                remember: Option<iron_auth_core::AuthToken>,
            ) -> iron_auth_core::StoreResult<()> {
                let now = crate::time::now();
                let (sql_text, binds) =
                    crate::rows::user_update_sql($sql::POSTGRES, &patch, false, &now)?;
                let mut tx = self.pool.begin().await.map_err(crate::rows::backend)?;
                let affected = self
                    .run_user_update_tx(&mut tx, id, sql_text, binds)
                    .await
                    .map_err(crate::rows::map_user_update_error)?;
                if affected == 0 {
                    return Err(iron_auth_core::StoreError::Conflict("user not found"));
                }
                if let Some(token) = remember {
                    if token.digest.is_empty() {
                        return Err(iron_auth_core::StoreError::Conflict(
                            "remember token digest is empty",
                        ));
                    }
                    sqlx::query::<$db>($sql::DELETE_TOKENS)
                        .bind(id)
                        .bind(iron_auth_core::TokenPurpose::Remember.as_str())
                        .execute(&mut *tx)
                        .await
                        .map_err(crate::rows::backend)?;
                    sqlx::query::<$db>($sql::INSERT_TOKEN)
                        .bind(id)
                        .bind(iron_auth_core::TokenPurpose::Remember.as_str())
                        .bind(token.digest.as_str())
                        .bind(token.expires_at.as_str())
                        .bind(token.created_at.as_str())
                        .bind(token.updated_at.as_str())
                        .execute(&mut *tx)
                        .await
                        .map_err(crate::rows::map_token_error)?;
                }
                tx.commit().await.map_err(crate::rows::backend)?;
                Ok(())
            }

            async fn set_password(
                &self,
                id: i64,
                patch: iron_auth_core::UserPatch,
            ) -> iron_auth_core::StoreResult<()> {
                let now = crate::time::now();
                let (sql_text, binds) =
                    crate::rows::user_update_sql($sql::POSTGRES, &patch, true, &now)?;
                let mut tx = self.pool.begin().await.map_err(crate::rows::backend)?;
                let affected = self
                    .run_user_update_tx(&mut tx, id, sql_text, binds)
                    .await
                    .map_err(crate::rows::map_user_update_error)?;
                if affected == 0 {
                    return Err(iron_auth_core::StoreError::Conflict("user not found"));
                }
                sqlx::query::<$db>($sql::DELETE_TOKENS)
                    .bind(id)
                    .bind(iron_auth_core::TokenPurpose::Remember.as_str())
                    .execute(&mut *tx)
                    .await
                    .map_err(crate::rows::backend)?;
                sqlx::query::<$db>($sql::DELETE_USER_API_TOKENS)
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(crate::rows::backend)?;
                tx.commit().await.map_err(crate::rows::backend)?;
                Ok(())
            }

            async fn rehash_password(
                &self,
                id: i64,
                current_hash: &str,
                new_hash: String,
            ) -> iron_auth_core::StoreResult<bool> {
                let affected = sqlx::query::<$db>($sql::REHASH_PASSWORD)
                    .bind(new_hash)
                    .bind(crate::time::now())
                    .bind(id)
                    .bind(current_hash.to_string())
                    .execute(&self.pool)
                    .await
                    .map_err(crate::rows::backend)?
                    .rows_affected();
                Ok(affected > 0)
            }

            async fn reset_password(
                &self,
                id: i64,
                encrypted_password: String,
            ) -> iron_auth_core::StoreResult<i64> {
                let now = crate::time::now();
                let mut tx = self.pool.begin().await.map_err(crate::rows::backend)?;
                let row = sqlx::query_as::<$db, crate::rows::UserRow>($sql::SELECT_USER_BY_ID)
                    .bind(id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(crate::rows::backend)?;
                let Some(row) = row else {
                    return Err(iron_auth_core::StoreError::Backend(format!(
                        "auth user {id} no longer exists"
                    )));
                };
                let current = crate::rows::user_from_row(row);
                let version = current.session_version.saturating_add(1);
                let patch = iron_auth_core::UserPatch {
                    encrypted_password: Some(encrypted_password),
                    session_version: Some(version),
                    failed_attempts: Some(0),
                    locked_at: Some(String::new()),
                    ..iron_auth_core::UserPatch::default()
                };
                let (sql_text, binds) =
                    crate::rows::user_update_sql($sql::POSTGRES, &patch, true, &now)?;
                self.run_user_update_tx(&mut tx, id, sql_text, binds)
                    .await
                    .map_err(crate::rows::map_user_update_error)?;
                self.delete_credentials_tx(&mut tx, id)
                    .await
                    .map_err(crate::rows::backend)?;
                tx.commit().await.map_err(crate::rows::backend)?;
                Ok(version)
            }

            async fn revoke_sessions(&self, id: i64) -> iron_auth_core::StoreResult<i64> {
                let now = crate::time::now();
                let mut tx = self.pool.begin().await.map_err(crate::rows::backend)?;
                let row = sqlx::query_as::<$db, crate::rows::UserRow>($sql::SELECT_USER_BY_ID)
                    .bind(id)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(crate::rows::backend)?;
                let Some(row) = row else {
                    return Err(iron_auth_core::StoreError::Backend(format!(
                        "auth user {id} no longer exists"
                    )));
                };
                let current = crate::rows::user_from_row(row);
                let version = current.session_version.saturating_add(1);
                let patch = iron_auth_core::UserPatch {
                    session_version: Some(version),
                    ..iron_auth_core::UserPatch::default()
                };
                let (sql_text, binds) =
                    crate::rows::user_update_sql($sql::POSTGRES, &patch, false, &now)?;
                self.run_user_update_tx(&mut tx, id, sql_text, binds)
                    .await
                    .map_err(crate::rows::map_user_update_error)?;
                self.delete_credentials_tx(&mut tx, id)
                    .await
                    .map_err(crate::rows::backend)?;
                tx.commit().await.map_err(crate::rows::backend)?;
                Ok(version)
            }

            async fn lock_account(
                &self,
                id: i64,
                patch: iron_auth_core::UserPatch,
            ) -> iron_auth_core::StoreResult<()> {
                let now = crate::time::now();
                let (sql_text, binds) =
                    crate::rows::user_update_sql($sql::POSTGRES, &patch, false, &now)?;
                let mut tx = self.pool.begin().await.map_err(crate::rows::backend)?;
                let affected = self
                    .run_user_update_tx(&mut tx, id, sql_text, binds)
                    .await
                    .map_err(crate::rows::map_user_update_error)?;
                if affected == 0 {
                    return Err(iron_auth_core::StoreError::Conflict("user not found"));
                }
                sqlx::query::<$db>($sql::DELETE_TOKENS)
                    .bind(id)
                    .bind(iron_auth_core::TokenPurpose::Remember.as_str())
                    .execute(&mut *tx)
                    .await
                    .map_err(crate::rows::backend)?;
                tx.commit().await.map_err(crate::rows::backend)?;
                Ok(())
            }
        }
    };
}

pub(crate) use impl_store;
