//! Row shapes and value conversion shared by the three SQL backends.

use std::str::FromStr;

use iron_auth_core::{
    ApiToken, AuthToken, AuthUser, Patch, StoreError, StoreResult, TokenPurpose, Totp, UserPatch,
};

pub(crate) fn int32(value: i64) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}

/// One value to bind to a dynamic update statement.
pub(crate) enum Bind {
    Text(String),
    OptText(Option<String>),
    Int32(i32),
}

#[derive(sqlx::FromRow)]
pub(crate) struct UserRow {
    id: i64,
    email: Option<String>,
    encrypted_password: Option<String>,
    confirmed_at: Option<String>,
    failed_attempts: Option<i32>,
    locked_at: Option<String>,
    sign_in_count: Option<i32>,
    current_sign_in_at: Option<String>,
    last_sign_in_at: Option<String>,
    current_sign_in_ip: Option<String>,
    last_sign_in_ip: Option<String>,
    session_version: Option<i32>,
    oauth_provider: Option<String>,
    oauth_subject: Option<String>,
    created_at: String,
    updated_at: String,
}

pub(crate) fn user_from_row(row: UserRow) -> AuthUser {
    AuthUser {
        id: Some(row.id),
        email: row.email.unwrap_or_default(),
        encrypted_password: row.encrypted_password.unwrap_or_default(),
        confirmed_at: row.confirmed_at.unwrap_or_default(),
        failed_attempts: i64::from(row.failed_attempts.unwrap_or(0)),
        locked_at: row.locked_at.unwrap_or_default(),
        sign_in_count: i64::from(row.sign_in_count.unwrap_or(0)),
        current_sign_in_at: row.current_sign_in_at.unwrap_or_default(),
        last_sign_in_at: row.last_sign_in_at.unwrap_or_default(),
        current_sign_in_ip: row.current_sign_in_ip.unwrap_or_default(),
        last_sign_in_ip: row.last_sign_in_ip.unwrap_or_default(),
        session_version: i64::from(row.session_version.unwrap_or(0)),
        oauth_provider: row.oauth_provider.unwrap_or_default(),
        oauth_subject: row.oauth_subject,
        created_at: row.created_at,
        updated_at: row.updated_at,
    }
}

#[derive(sqlx::FromRow)]
pub(crate) struct TokenRow {
    id: i64,
    user_id: Option<i64>,
    purpose: Option<String>,
    digest: Option<String>,
    expires_at: Option<String>,
    created_at: String,
    updated_at: String,
}

pub(crate) fn token_from_row(row: TokenRow) -> StoreResult<AuthToken> {
    let purpose =
        TokenPurpose::from_str(row.purpose.as_deref().unwrap_or("")).map_err(|error| {
            StoreError::Backend(format!("stored token has an unknown purpose: {error}"))
        })?;
    Ok(AuthToken {
        id: Some(row.id),
        user_id: row.user_id.unwrap_or(0),
        purpose,
        digest: row.digest.unwrap_or_default(),
        expires_at: row.expires_at.unwrap_or_default(),
        created_at: row.created_at,
        updated_at: row.updated_at,
    })
}

#[derive(sqlx::FromRow)]
pub(crate) struct ApiTokenRow {
    id: i64,
    user_id: Option<i64>,
    name: Option<String>,
    digest: Option<String>,
    expires_at: Option<String>,
    last_used_at: Option<String>,
    created_at: String,
    updated_at: String,
    scopes: Option<String>,
}

pub(crate) fn api_token_from_row(row: ApiTokenRow) -> ApiToken {
    ApiToken {
        id: Some(row.id),
        user_id: row.user_id.unwrap_or(0),
        name: row.name.unwrap_or_default(),
        digest: row.digest.unwrap_or_default(),
        scopes: split_scopes(row.scopes.as_deref().unwrap_or("")),
        expires_at: row.expires_at.unwrap_or_default(),
        last_used_at: row.last_used_at,
        created_at: row.created_at,
        updated_at: row.updated_at,
    }
}

pub(crate) fn joined_scopes(token: &ApiToken) -> Option<String> {
    (!token.scopes.is_empty()).then(|| token.scopes.join(","))
}

fn split_scopes(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|scope| !scope.is_empty())
        .map(str::to_string)
        .collect()
}

#[derive(sqlx::FromRow)]
pub(crate) struct TotpRow {
    id: i64,
    user_id: Option<i64>,
    secret: Option<String>,
    enabled_at: Option<String>,
    created_at: String,
    updated_at: String,
    last_used_step: Option<i64>,
}

pub(crate) fn totp_from_row(row: TotpRow) -> Totp {
    Totp {
        id: Some(row.id),
        user_id: row.user_id.unwrap_or(0),
        secret: row.secret.unwrap_or_default(),
        enabled_at: row.enabled_at.unwrap_or_default(),
        created_at: row.created_at,
        updated_at: row.updated_at,
        last_used_step: row.last_used_step,
    }
}

#[derive(sqlx::FromRow)]
pub(crate) struct UserTotpRow {
    id: i64,
    email: Option<String>,
    encrypted_password: Option<String>,
    confirmed_at: Option<String>,
    failed_attempts: Option<i32>,
    locked_at: Option<String>,
    sign_in_count: Option<i32>,
    current_sign_in_at: Option<String>,
    last_sign_in_at: Option<String>,
    current_sign_in_ip: Option<String>,
    last_sign_in_ip: Option<String>,
    session_version: Option<i32>,
    oauth_provider: Option<String>,
    oauth_subject: Option<String>,
    created_at: String,
    updated_at: String,
    totp_id: Option<i64>,
    totp_secret: Option<String>,
    totp_enabled_at: Option<String>,
    totp_created_at: Option<String>,
    totp_updated_at: Option<String>,
    totp_last_used_step: Option<i64>,
}

pub(crate) fn user_and_totp_from_row(row: UserTotpRow) -> (AuthUser, Option<Totp>) {
    let user = AuthUser {
        id: Some(row.id),
        email: row.email.unwrap_or_default(),
        encrypted_password: row.encrypted_password.unwrap_or_default(),
        confirmed_at: row.confirmed_at.unwrap_or_default(),
        failed_attempts: i64::from(row.failed_attempts.unwrap_or(0)),
        locked_at: row.locked_at.unwrap_or_default(),
        sign_in_count: i64::from(row.sign_in_count.unwrap_or(0)),
        current_sign_in_at: row.current_sign_in_at.unwrap_or_default(),
        last_sign_in_at: row.last_sign_in_at.unwrap_or_default(),
        current_sign_in_ip: row.current_sign_in_ip.unwrap_or_default(),
        last_sign_in_ip: row.last_sign_in_ip.unwrap_or_default(),
        session_version: i64::from(row.session_version.unwrap_or(0)),
        oauth_provider: row.oauth_provider.unwrap_or_default(),
        oauth_subject: row.oauth_subject,
        created_at: row.created_at,
        updated_at: row.updated_at,
    };
    let totp = row.totp_id.map(|id| Totp {
        id: Some(id),
        user_id: row.id,
        secret: row.totp_secret.unwrap_or_default(),
        enabled_at: row.totp_enabled_at.unwrap_or_default(),
        created_at: row.totp_created_at.unwrap_or_default(),
        updated_at: row.totp_updated_at.unwrap_or_default(),
        last_used_step: row.totp_last_used_step,
    });
    (user, totp)
}

/// Build the `UPDATE users SET ... WHERE id = ...` statement for a patch.
///
/// Only the columns present in the patch change, and every value is bound.
/// Column names and placeholder shapes come from static code, never user data.
pub(crate) fn user_update_sql(
    postgres: bool,
    patch: &UserPatch,
    allow_password: bool,
    now: &str,
) -> StoreResult<(String, Vec<Bind>)> {
    let mut sets: Vec<String> = Vec::new();
    let mut binds: Vec<Bind> = Vec::new();

    let mut push = |column: &str, bind: Bind| {
        let index = binds.len() + 1;
        let placeholder = if postgres {
            format!("${index}")
        } else {
            "?".to_string()
        };
        binds.push(bind);
        sets.push(format!("{column} = {placeholder}"));
    };

    if let Some(value) = &patch.email {
        push("email", Bind::Text(value.clone()));
    }
    if let Some(value) = &patch.encrypted_password {
        if !allow_password {
            return Err(StoreError::Conflict(
                "use set_password for password changes",
            ));
        }
        push("encrypted_password", Bind::Text(value.clone()));
    }
    if let Some(value) = &patch.confirmed_at {
        push("confirmed_at", Bind::Text(value.clone()));
    }
    if let Some(value) = patch.failed_attempts {
        push("failed_attempts", Bind::Int32(int32(value)));
    }
    if let Some(value) = &patch.locked_at {
        push("locked_at", Bind::Text(value.clone()));
    }
    if let Some(value) = patch.sign_in_count {
        push("sign_in_count", Bind::Int32(int32(value)));
    }
    if let Some(value) = &patch.current_sign_in_at {
        push("current_sign_in_at", Bind::Text(value.clone()));
    }
    if let Some(value) = &patch.last_sign_in_at {
        push("last_sign_in_at", Bind::Text(value.clone()));
    }
    if let Some(value) = &patch.current_sign_in_ip {
        push("current_sign_in_ip", Bind::Text(value.clone()));
    }
    if let Some(value) = &patch.last_sign_in_ip {
        push("last_sign_in_ip", Bind::Text(value.clone()));
    }
    if let Some(value) = patch.session_version {
        push("session_version", Bind::Int32(int32(value)));
    }
    if let Some(value) = &patch.oauth_provider {
        push("oauth_provider", Bind::Text(value.clone()));
    }
    match &patch.oauth_subject {
        Patch::Keep => {}
        Patch::Set(value) => push("oauth_subject", Bind::OptText(Some(value.clone()))),
        Patch::Clear => push("oauth_subject", Bind::OptText(None)),
    }
    push("updated_at", Bind::Text(now.to_string()));

    let id_placeholder = if postgres {
        format!("${}", binds.len() + 1)
    } else {
        "?".to_string()
    };
    let sql = format!(
        "UPDATE users SET {} WHERE id = {id_placeholder}",
        sets.join(", ")
    );
    Ok((sql, binds))
}

pub(crate) fn backend(error: sqlx::Error) -> StoreError {
    StoreError::Backend(error.to_string())
}

fn unique_text(error: &sqlx::Error) -> Option<String> {
    let sqlx::Error::Database(database) = error else {
        return None;
    };
    let constraint = database
        .constraint()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let message = database.message().to_ascii_lowercase();
    if database.is_unique_violation() || message.contains("unique") || message.contains("duplicate")
    {
        Some(format!("{constraint} {message}"))
    } else {
        None
    }
}

pub(crate) fn map_user_insert_error(error: sqlx::Error) -> StoreError {
    if let Some(text) = unique_text(&error) {
        if text.contains("oauth_subject") {
            return StoreError::Conflict("oauth subject is already linked");
        }
        return StoreError::DuplicateEmail;
    }
    backend(error)
}

pub(crate) fn map_user_update_error(error: sqlx::Error) -> StoreError {
    if let Some(text) = unique_text(&error) {
        if text.contains("email") {
            return StoreError::DuplicateEmail;
        }
        if text.contains("oauth_subject") {
            return StoreError::Conflict("oauth subject is already linked");
        }
        return StoreError::Conflict("a unique auth row already exists");
    }
    backend(error)
}

pub(crate) fn map_token_error(error: sqlx::Error) -> StoreError {
    if unique_text(&error).is_some() {
        return StoreError::Conflict("a unique auth row already exists");
    }
    backend(error)
}

pub(crate) fn map_api_token_error(error: sqlx::Error) -> StoreError {
    if unique_text(&error).is_some() {
        return StoreError::Conflict("API token digest already exists");
    }
    backend(error)
}
