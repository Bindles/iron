//! PostgreSQL store and migrations.

use async_trait::async_trait;

use crate::impl_store;

/// The PostgreSQL auth migrations, embedded at compile time.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("migrations/postgres");

mod sql {
    use iron_auth_core::{ApiToken, AuthUser};
    use sqlx::{PgPool, Postgres};

    use crate::rows::{int32, joined_scopes, TokenRow};

    pub(crate) const POSTGRES: bool = true;

    pub(crate) const SELECT_USER_BY_ID: &str = "SELECT id, email, encrypted_password, confirmed_at, failed_attempts, locked_at, sign_in_count, current_sign_in_at, last_sign_in_at, current_sign_in_ip, last_sign_in_ip, session_version, oauth_provider, oauth_subject, created_at, updated_at FROM users WHERE id = $1 LIMIT 1";
    pub(crate) const SELECT_USER_BY_EMAIL: &str = "SELECT id, email, encrypted_password, confirmed_at, failed_attempts, locked_at, sign_in_count, current_sign_in_at, last_sign_in_at, current_sign_in_ip, last_sign_in_ip, session_version, oauth_provider, oauth_subject, created_at, updated_at FROM users WHERE email = $1 LIMIT 1";
    pub(crate) const SELECT_USER_BY_OAUTH_SUBJECT: &str = "SELECT id, email, encrypted_password, confirmed_at, failed_attempts, locked_at, sign_in_count, current_sign_in_at, last_sign_in_at, current_sign_in_ip, last_sign_in_ip, session_version, oauth_provider, oauth_subject, created_at, updated_at FROM users WHERE oauth_subject = $1 LIMIT 1";
    const INSERT_USER: &str = "INSERT INTO users (email, encrypted_password, confirmed_at, failed_attempts, locked_at, sign_in_count, current_sign_in_at, last_sign_in_at, current_sign_in_ip, last_sign_in_ip, session_version, oauth_provider, oauth_subject, created_at, updated_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15) RETURNING id";

    pub(crate) const FIND_TOKEN: &str = "SELECT id, user_id, purpose, digest, expires_at, created_at, updated_at FROM auth_tokens WHERE digest = $1 AND purpose = $2 LIMIT 1";
    const CONSUME_TOKEN: &str = "DELETE FROM auth_tokens WHERE digest = $1 AND purpose = $2 RETURNING id, user_id, purpose, digest, expires_at, created_at, updated_at";
    pub(crate) const INSERT_TOKEN: &str = "INSERT INTO auth_tokens (user_id, purpose, digest, expires_at, created_at, updated_at) VALUES ($1, $2, $3, $4, $5, $6)";
    pub(crate) const DELETE_TOKENS: &str =
        "DELETE FROM auth_tokens WHERE user_id = $1 AND purpose = $2";
    pub(crate) const COUNT_TOKENS: &str =
        "SELECT COUNT(*) FROM auth_tokens WHERE user_id = $1 AND purpose = $2";

    const INSERT_API_TOKEN: &str = "INSERT INTO auth_api_tokens (user_id, name, digest, expires_at, last_used_at, created_at, updated_at, scopes) VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING id";
    pub(crate) const SELECT_API_TOKEN_BY_DIGEST: &str = "SELECT id, user_id, name, digest, expires_at, last_used_at, created_at, updated_at, scopes FROM auth_api_tokens WHERE digest = $1 LIMIT 1";
    pub(crate) const SELECT_API_TOKEN_BY_ID: &str = "SELECT id, user_id, name, digest, expires_at, last_used_at, created_at, updated_at, scopes FROM auth_api_tokens WHERE user_id = $1 AND id = $2 LIMIT 1";
    pub(crate) const TOUCH_API_TOKEN: &str =
        "UPDATE auth_api_tokens SET last_used_at = $1, updated_at = $2 WHERE id = $3";
    pub(crate) const DELETE_API_TOKEN: &str =
        "DELETE FROM auth_api_tokens WHERE user_id = $1 AND id = $2";
    pub(crate) const LIST_API_TOKENS: &str = "SELECT id, user_id, name, digest, expires_at, last_used_at, created_at, updated_at, scopes FROM auth_api_tokens WHERE user_id = $1 ORDER BY id";
    pub(crate) const SET_API_TOKEN_EXPIRY: &str =
        "UPDATE auth_api_tokens SET expires_at = $1, updated_at = $2 WHERE user_id = $3 AND id = $4";

    pub(crate) const SELECT_USER_WITH_TOTP: &str = "SELECT u.id, u.email, u.encrypted_password, u.confirmed_at, u.failed_attempts, u.locked_at, u.sign_in_count, u.current_sign_in_at, u.last_sign_in_at, u.current_sign_in_ip, u.last_sign_in_ip, u.session_version, u.oauth_provider, u.oauth_subject, u.created_at, u.updated_at, t.id AS totp_id, t.secret AS totp_secret, t.enabled_at AS totp_enabled_at, t.created_at AS totp_created_at, t.updated_at AS totp_updated_at, t.last_used_step AS totp_last_used_step FROM users u LEFT JOIN auth_totp t ON t.user_id = u.id WHERE u.id = $1 LIMIT 1";
    pub(crate) const SELECT_TOTP: &str = "SELECT id, user_id, secret, enabled_at, created_at, updated_at, last_used_step FROM auth_totp WHERE user_id = $1 LIMIT 1";
    pub(crate) const UPSERT_TOTP: &str = "INSERT INTO auth_totp (user_id, secret, enabled_at, created_at, updated_at, last_used_step) VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (user_id) DO UPDATE SET secret = EXCLUDED.secret, enabled_at = EXCLUDED.enabled_at, updated_at = EXCLUDED.updated_at, last_used_step = EXCLUDED.last_used_step";
    pub(crate) const CLAIM_TOTP_STEP: &str = "UPDATE auth_totp SET last_used_step = $1, updated_at = $2 WHERE user_id = $3 AND (last_used_step IS NULL OR last_used_step < $4)";
    pub(crate) const REHASH_PASSWORD: &str = "UPDATE users SET encrypted_password = $1, updated_at = $2 WHERE id = $3 AND encrypted_password = $4";

    pub(crate) const DELETE_USER: &str = "DELETE FROM users WHERE id = $1";
    pub(crate) const DELETE_USER_TOKENS: &str = "DELETE FROM auth_tokens WHERE user_id = $1";
    pub(crate) const DELETE_USER_API_TOKENS: &str =
        "DELETE FROM auth_api_tokens WHERE user_id = $1";
    pub(crate) const DELETE_USER_TOTP: &str = "DELETE FROM auth_totp WHERE user_id = $1";

    pub(crate) async fn insert_user<'e, E>(executor: E, user: &AuthUser) -> Result<i64, sqlx::Error>
    where
        E: sqlx::Executor<'e, Database = Postgres>,
    {
        sqlx::query_scalar::<Postgres, i64>(INSERT_USER)
            .bind(user.email.as_str())
            .bind(user.encrypted_password.as_str())
            .bind(user.confirmed_at.as_str())
            .bind(int32(user.failed_attempts))
            .bind(user.locked_at.as_str())
            .bind(int32(user.sign_in_count))
            .bind(user.current_sign_in_at.as_str())
            .bind(user.last_sign_in_at.as_str())
            .bind(user.current_sign_in_ip.as_str())
            .bind(user.last_sign_in_ip.as_str())
            .bind(int32(user.session_version))
            .bind(user.oauth_provider.as_str())
            .bind(user.oauth_subject.as_deref())
            .bind(user.created_at.as_str())
            .bind(user.updated_at.as_str())
            .fetch_one(executor)
            .await
    }

    pub(crate) async fn insert_api_token<'e, E>(
        executor: E,
        token: &ApiToken,
    ) -> Result<i64, sqlx::Error>
    where
        E: sqlx::Executor<'e, Database = Postgres>,
    {
        sqlx::query_scalar::<Postgres, i64>(INSERT_API_TOKEN)
            .bind(token.user_id)
            .bind(token.name.as_str())
            .bind(token.digest.as_str())
            .bind(token.expires_at.as_str())
            .bind(token.last_used_at.as_deref())
            .bind(token.created_at.as_str())
            .bind(token.updated_at.as_str())
            .bind(joined_scopes(token))
            .fetch_one(executor)
            .await
    }

    pub(crate) async fn consume_token(
        pool: &PgPool,
        digest: &str,
        purpose: &str,
    ) -> Result<Option<TokenRow>, sqlx::Error> {
        sqlx::query_as::<Postgres, TokenRow>(CONSUME_TOKEN)
            .bind(digest.to_string())
            .bind(purpose.to_string())
            .fetch_optional(pool)
            .await
    }
}

impl_store!(PostgresStore, sqlx::Postgres, sql);
