//! The neutral authentication service.
//!
//! This is the first Phase 1 vertical: registration, sign-in, sign-out, session
//! state, CSRF and remember-me. It uses only `AuthStore` and `Session`; no
//! framework type appears here.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use argon2::password_hash::SaltString;
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use http::{HeaderName, HeaderValue, Method, StatusCode};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::config::{AuthConfig, CookieConfig};
use crate::error::AuthError;
use crate::http::{Cookie, Reply, RequestData, SameSite};
use crate::model::{AuthToken, AuthUser, PublicUser, TokenPurpose, UserPatch};
use crate::page;
use crate::session::Session;
use crate::store::{AuthStore, StoreError};

/// The result type shared by the service.
pub type AuthResult<T> = Result<T, AuthError>;

const SESSION_USER_ID: &str = "auth.user_id";
const SESSION_VERSION: &str = "auth.session_version";
const SESSION_SIGNED_IN_AT: &str = "auth.signed_in_at";

/// A successful sign-in.
#[derive(Clone)]
pub struct SignIn {
    /// The account that signed in.
    pub user: PublicUser,
    /// The raw remember-cookie value, returned once.
    pub remember_token: Option<String>,
    /// Whether a second factor is still required.
    pub totp_required: bool,
}

impl std::fmt::Debug for SignIn {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SignIn")
            .field("user", &self.user)
            .field(
                "remember_token",
                &self.remember_token.as_ref().map(|_| "[redacted]"),
            )
            .field("totp_required", &self.totp_required)
            .finish()
    }
}

/// The application's authentication service.
#[derive(Clone)]
pub struct Auth {
    inner: Arc<Inner>,
}

struct Inner {
    store: Arc<dyn AuthStore>,
    config: AuthConfig,
    cookies: CookieConfig,
    throttle: Mutex<BTreeMap<String, Attempt>>,
}

#[derive(Debug, Clone, Copy)]
struct Attempt {
    started: i64,
    count: u32,
}

impl std::fmt::Debug for Auth {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Auth")
            .field("config", &self.inner.config)
            .finish_non_exhaustive()
    }
}

impl Auth {
    /// Build the service.
    pub fn new(
        store: Arc<dyn AuthStore>,
        config: AuthConfig,
        cookies: CookieConfig,
    ) -> AuthResult<Auth> {
        Ok(Auth {
            inner: Arc::new(Inner {
                store,
                config: config.normalized()?,
                cookies,
                throttle: Mutex::new(BTreeMap::new()),
            }),
        })
    }

    /// The effective policy.
    pub fn config(&self) -> &AuthConfig {
        &self.inner.config
    }

    /// The host cookie settings.
    pub fn cookies(&self) -> &CookieConfig {
        &self.inner.cookies
    }

    /// The cookie name a remembered browser sends.
    pub fn remember_cookie_name(&self) -> String {
        format!("{}_remember", self.inner.cookies.session_name)
    }

    /// Register an account.
    ///
    /// The preview rejects `confirmable = true` because it has no confirmation
    /// delivery. The path below is retained for the delivery slice.
    pub async fn register(
        &self,
        email: &str,
        password: &str,
        confirmation: &str,
    ) -> AuthResult<PublicUser> {
        let email = AuthUser::normalize_email(email);
        if !AuthUser::valid_email(&email) {
            return Err(AuthError::field(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Check the form.",
                "email",
                "is invalid",
            ));
        }
        self.validate_password(password, confirmation)?;
        if self
            .find_by_email(&email)
            .await
            .map_err(AuthError::from_store)?
            .is_some()
        {
            return Err(AuthError::field(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Check the form.",
                "email",
                "has already been taken",
            ));
        }
        let now = crate::time::now();
        let user = AuthUser {
            email,
            encrypted_password: hash_password(password)?,
            confirmed_at: if self.inner.config.confirmable {
                String::new()
            } else {
                now.clone()
            },
            created_at: now.clone(),
            updated_at: now,
            ..AuthUser::default()
        };
        let user = self
            .inner
            .store
            .insert_user(user)
            .await
            .map_err(AuthError::from_store)?;
        self.public_user(&user)
    }

    /// Verify a password, start a session and optionally issue a remember
    /// token.
    pub async fn sign_in(
        &self,
        email: &str,
        password: &str,
        remember: bool,
        ip: Option<&str>,
        session: &mut dyn Session,
    ) -> AuthResult<SignIn> {
        let email = AuthUser::normalize_email(email);
        if !self.throttle(&format!("login:{email}")) {
            return Err(AuthError::throttled());
        }
        let Some(mut user) = self
            .find_by_email(&email)
            .await
            .map_err(AuthError::from_store)?
        else {
            let _ = verify_password(password, dummy_hash());
            return Err(AuthError::invalid_credentials());
        };

        if user.locked() {
            if !lock_expired(&user, self.inner.config.unlock_in) {
                return Err(AuthError::locked());
            }
            user.locked_at.clear();
            user.failed_attempts = 0;
        }

        if !verify_password(password, &user.encrypted_password) {
            self.record_failure(&user).await?;
            return Err(AuthError::invalid_credentials());
        }

        if self.inner.config.confirmable && !user.confirmed() && !self.unconfirmed_access(&user) {
            return Err(AuthError::unconfirmed());
        }

        self.clear_throttle(&format!("login:{email}"));
        self.finish_sign_in(user, remember, ip, session).await
    }

    /// The current user for a session, enforcing version, lockout, confirmation
    /// and absolute timeout.
    pub async fn current_user(&self, session: &dyn Session) -> AuthResult<Option<PublicUser>> {
        let Some(id) = session
            .get(SESSION_USER_ID)
            .await
            .map_err(AuthError::from_session)?
            .and_then(|value| value.parse::<i64>().ok())
        else {
            return Ok(None);
        };
        let Some(user) = self
            .inner
            .store
            .find_user_by_id(id)
            .await
            .map_err(AuthError::from_store)?
        else {
            return Ok(None);
        };
        let expected_version = user.session_version.to_string();
        if session
            .get(SESSION_VERSION)
            .await
            .map_err(AuthError::from_session)?
            .as_deref()
            != Some(expected_version.as_str())
        {
            return Ok(None);
        }
        if user.locked() && !lock_expired(&user, self.inner.config.unlock_in) {
            return Ok(None);
        }
        if self.inner.config.confirmable && !user.confirmed() && !self.unconfirmed_access(&user) {
            return Ok(None);
        }
        if self.timed_out(session).await? {
            return Ok(None);
        }
        self.public_user(&user).map(Some)
    }

    /// Resume a remembered browser from its raw cookie value.
    pub async fn resume(
        &self,
        raw: &str,
        session: &mut dyn Session,
    ) -> AuthResult<Option<PublicUser>> {
        if raw.is_empty() {
            return Ok(None);
        }
        let Some(token) = self
            .inner
            .store
            .find_token(&digest(raw), TokenPurpose::Remember)
            .await
            .map_err(AuthError::from_store)?
        else {
            return Ok(None);
        };
        if token.expired() {
            return Ok(None);
        }
        let Some(user) = self
            .inner
            .store
            .find_user_by_id(token.user_id)
            .await
            .map_err(AuthError::from_store)?
        else {
            return Ok(None);
        };
        if user.locked() && !lock_expired(&user, self.inner.config.unlock_in) {
            return Ok(None);
        }
        let Some((version, _)) = raw.split_once('.') else {
            return Ok(None);
        };
        if version.parse::<i64>().ok() != Some(user.session_version) {
            return Ok(None);
        }
        if self.inner.config.confirmable && !user.confirmed() && !self.unconfirmed_access(&user) {
            return Ok(None);
        }
        self.start_session(&user, session).await?;
        self.public_user(&user).map(Some)
    }

    /// End a session and revoke its account's remember tokens.
    pub async fn sign_out(
        &self,
        user: Option<&PublicUser>,
        session: &mut dyn Session,
    ) -> AuthResult<()> {
        let user_id = match user {
            Some(user) => Some(user.id),
            None => session
                .get(SESSION_USER_ID)
                .await
                .map_err(AuthError::from_session)?
                .and_then(|value| value.parse::<i64>().ok()),
        };
        if let Some(user_id) = user_id {
            self.inner
                .store
                .delete_tokens(user_id, TokenPurpose::Remember)
                .await
                .map_err(AuthError::from_store)?;
        }
        session.destroy().await.map_err(AuthError::from_session)?;
        Ok(())
    }

    /// Dispatch one neutral auth request.
    pub async fn handle(&self, request: RequestData, session: &mut dyn Session) -> Reply {
        let action = match action(&request.method, &request.path) {
            Ok(action) => action,
            Err(status) => return self.status_reply(status, &request, session),
        };

        if action.mutation() && !self.csrf_valid(&request, session) {
            return self.error_reply(AuthError::forbidden(), &request, session);
        }

        let mut user = match self.current_user(session).await {
            Ok(user) => user,
            Err(error) => return self.finish(self.error_body(error, &request, session)),
        };
        if user.is_none() {
            if let Some(raw) = request.remember_token.as_deref() {
                match self.resume(raw, session).await {
                    Ok(found) => user = found,
                    Err(error) => return self.finish(self.error_body(error, &request, session)),
                }
            }
        }

        match action {
            Action::Home => {
                let location = if user.is_some() {
                    self.inner.config.after_sign_in_path.clone()
                } else {
                    self.inner.config.path("/login")
                };
                self.finish(Reply::redirect(location))
            }
            Action::LoginPage => {
                if user.is_some() {
                    return self.finish(Reply::redirect(
                        self.inner.config.after_sign_in_path.clone(),
                    ));
                }
                self.finish(Reply::html(
                    StatusCode::OK,
                    page::login(self.config(), session.csrf_token(), "", None),
                ))
            }
            Action::Login => {
                if user.is_some() {
                    return self.finish(Reply::redirect(
                        self.inner.config.after_sign_in_path.clone(),
                    ));
                }
                let email = request.params.get("email").unwrap_or("").to_string();
                let password = request.params.get("password").unwrap_or("");
                let remember = request.params.bool_field("remember_me");
                match self
                    .sign_in(
                        &email,
                        password,
                        remember,
                        request.client_ip.as_deref(),
                        session,
                    )
                    .await
                {
                    Ok(sign_in) => {
                        let reply = if request.wants_json {
                            Reply::json(
                                StatusCode::OK,
                                serde_json::json!({
                                    "user": sign_in.user,
                                    "totp_required": sign_in.totp_required,
                                    "remember": sign_in.remember_token.is_some(),
                                }),
                            )
                        } else {
                            Reply::redirect(self.inner.config.after_sign_in_path.clone())
                        };
                        let reply = self.with_remember(reply, sign_in.remember_token.as_deref());
                        self.finish(reply)
                    }
                    Err(error) => self.error_reply(error, &request, session),
                }
            }
            Action::RegisterPage => {
                if user.is_some() {
                    return self.finish(Reply::redirect(
                        self.inner.config.after_sign_in_path.clone(),
                    ));
                }
                self.finish(Reply::html(
                    StatusCode::OK,
                    page::register(self.config(), session.csrf_token(), "", None),
                ))
            }
            Action::Register => {
                let email = request.params.get("email").unwrap_or("").to_string();
                let password = request.params.get("password").unwrap_or("");
                let confirmation = request.params.get("password_confirmation").unwrap_or("");
                match self.register(&email, password, confirmation).await {
                    Ok(account) => {
                        if request.wants_json {
                            self.finish(Reply::json(
                                StatusCode::CREATED,
                                serde_json::json!({ "user": account }),
                            ))
                        } else {
                            self.finish(Reply::redirect(self.inner.config.path("/login")))
                        }
                    }
                    Err(error) => {
                        if request.wants_json {
                            self.finish(self.error_body(error, &request, session))
                        } else {
                            let body = page::register(
                                self.config(),
                                session.csrf_token(),
                                &email,
                                Some(error.message()),
                            );
                            self.finish(Reply::html(error.status(), body))
                        }
                    }
                }
            }
            Action::Logout => {
                let result = self.sign_out(user.as_ref(), session).await;
                match result {
                    Ok(()) => {
                        let reply = if request.wants_json {
                            Reply::json(StatusCode::OK, serde_json::json!({ "signed_out": true }))
                        } else {
                            Reply::redirect(self.inner.config.after_sign_out_path.clone())
                        };
                        self.finish(self.with_remember(reply, None))
                    }
                    Err(error) => self.error_reply(error, &request, session),
                }
            }
            Action::Session => self.finish(Reply::json(
                StatusCode::OK,
                serde_json::json!({
                    "user": user,
                    "csrf_token": session.csrf_token(),
                }),
            )),
            Action::Account => {
                let Some(user) = user else {
                    return self.finish(Reply::redirect(self.inner.config.path("/login")));
                };
                self.finish(Reply::html(
                    StatusCode::OK,
                    page::account(self.config(), &user, session.csrf_token()),
                ))
            }
        }
    }

    async fn finish_sign_in(
        &self,
        mut user: AuthUser,
        remember: bool,
        ip: Option<&str>,
        session: &mut dyn Session,
    ) -> AuthResult<SignIn> {
        let id = user
            .id
            .ok_or_else(|| AuthError::internal("user has no id"))?;
        let now = crate::time::now();
        let raw_remember = remember.then(|| remember_token(user.session_version));
        let remember_row = raw_remember.as_ref().map(|raw| {
            AuthToken::new(
                id,
                TokenPurpose::Remember,
                digest(raw),
                crate::time::format(
                    crate::time::now_unix() + self.inner.config.remember_for.as_secs() as i64,
                ),
            )
        });
        let patch = UserPatch {
            failed_attempts: Some(0),
            locked_at: Some(String::new()),
            sign_in_count: Some(user.sign_in_count + 1),
            last_sign_in_at: Some(user.current_sign_in_at.clone()),
            last_sign_in_ip: Some(user.current_sign_in_ip.clone()),
            current_sign_in_at: Some(now.clone()),
            current_sign_in_ip: Some(ip.unwrap_or("").to_string()),
            ..UserPatch::default()
        };
        self.inner
            .store
            .record_sign_in(id, patch.clone(), remember_row)
            .await
            .map_err(AuthError::from_store)?;

        user.failed_attempts = 0;
        user.locked_at.clear();
        user.sign_in_count += 1;
        user.last_sign_in_at = user.current_sign_in_at.clone();
        user.last_sign_in_ip = user.current_sign_in_ip.clone();
        user.current_sign_in_at = now;
        user.current_sign_in_ip = ip.unwrap_or("").to_string();

        self.start_session(&user, session).await?;
        Ok(SignIn {
            user: self.public_user(&user)?,
            remember_token: raw_remember,
            totp_required: false,
        })
    }

    async fn start_session(&self, user: &AuthUser, session: &mut dyn Session) -> AuthResult<()> {
        session
            .regenerate()
            .await
            .map_err(AuthError::from_session)?;
        session
            .set(SESSION_USER_ID, user.id.unwrap_or_default().to_string())
            .await
            .map_err(AuthError::from_session)?;
        session
            .set(SESSION_VERSION, user.session_version.to_string())
            .await
            .map_err(AuthError::from_session)?;
        session
            .set(SESSION_SIGNED_IN_AT, crate::time::now())
            .await
            .map_err(AuthError::from_session)?;
        Ok(())
    }

    async fn record_failure(&self, user: &AuthUser) -> AuthResult<()> {
        let attempts = user.failed_attempts + 1;
        let patch = UserPatch {
            failed_attempts: Some(attempts),
            ..UserPatch::default()
        };
        if attempts >= self.inner.config.maximum_attempts as i64 {
            let lock = UserPatch {
                failed_attempts: Some(attempts),
                locked_at: Some(crate::time::now()),
                ..UserPatch::default()
            };
            self.inner
                .store
                .lock_account(user.id.unwrap_or_default(), lock)
                .await
                .map_err(AuthError::from_store)?;
        } else {
            self.inner
                .store
                .update_user(user.id.unwrap_or_default(), patch)
                .await
                .map_err(AuthError::from_store)?;
        }
        Ok(())
    }

    async fn timed_out(&self, session: &dyn Session) -> AuthResult<bool> {
        let timeout = self.inner.config.timeout.as_secs() as i64;
        if timeout <= 0 {
            return Ok(false);
        }
        let signed = session
            .get(SESSION_SIGNED_IN_AT)
            .await
            .map_err(AuthError::from_session)?
            .and_then(|value| crate::time::parse(&value));
        Ok(signed.is_none_or(|signed| crate::time::now_unix() - signed >= timeout))
    }

    fn unconfirmed_access(&self, user: &AuthUser) -> bool {
        let allowance = self.inner.config.allow_unconfirmed_access_for.as_secs() as i64;
        if allowance <= 0 {
            return false;
        }
        let Some(created) = crate::time::parse(&user.created_at) else {
            return false;
        };
        crate::time::now_unix() - created < allowance
    }

    fn csrf_valid(&self, request: &RequestData, session: &dyn Session) -> bool {
        if !self.inner.config.protect_from_forgery {
            return true;
        }
        request
            .csrf_submitted
            .as_deref()
            .is_some_and(|submitted| constant_time_eq(submitted, session.csrf_token()))
    }

    fn error_reply(&self, error: AuthError, request: &RequestData, session: &dyn Session) -> Reply {
        if request.wants_json {
            return self.finish(self.error_body(error, request, session));
        }
        let csrf = session.csrf_token();
        let body = if request.path == "/login" {
            page::login(
                self.config(),
                csrf,
                request.params.get("email").unwrap_or(""),
                Some(error.message()),
            )
        } else if request.path == "/register" {
            page::register(
                self.config(),
                csrf,
                request.params.get("email").unwrap_or(""),
                Some(error.message()),
            )
        } else {
            page::message(
                self.config(),
                "Could not complete that request",
                error.message(),
                Some((&self.inner.config.path("/login"), "Back to sign in")),
            )
        };
        self.finish(Reply::html(error.status(), body))
    }

    fn error_body(&self, error: AuthError, request: &RequestData, session: &dyn Session) -> Reply {
        if request.wants_json {
            let fields = error
                .fields()
                .iter()
                .map(|(key, value)| (key.clone(), serde_json::Value::String(value.clone())))
                .collect::<serde_json::Map<String, serde_json::Value>>();
            Reply::json(
                error.status(),
                serde_json::json!({
                    "error": {
                        "message": error.message(),
                        "fields": fields,
                    },
                    "csrf_token": session.csrf_token(),
                }),
            )
        } else {
            Reply::html(error.status(), error.message().to_string())
        }
    }

    fn status_reply(
        &self,
        status: StatusCode,
        request: &RequestData,
        _session: &dyn Session,
    ) -> Reply {
        let message = status.canonical_reason().unwrap_or("Error");
        if request.wants_json {
            self.finish(Reply::json(
                status,
                serde_json::json!({ "error": { "message": message } }),
            ))
        } else {
            self.finish(Reply::html(status, message.to_string()))
        }
    }

    fn with_remember(&self, reply: Reply, token: Option<&str>) -> Reply {
        match token {
            Some(token) => reply.cookie(Cookie {
                name: self.remember_cookie_name(),
                value: token.to_string(),
                max_age: Some(self.inner.config.remember_for.as_secs() as i64),
                path: "/".to_string(),
                http_only: true,
                secure: self.inner.config.secure_cookies,
                same_site: SameSite::Lax,
            }),
            None => reply.cookie(Cookie {
                name: self.remember_cookie_name(),
                value: String::new(),
                max_age: Some(0),
                path: "/".to_string(),
                http_only: true,
                secure: self.inner.config.secure_cookies,
                same_site: SameSite::Lax,
            }),
        }
    }

    fn finish(&self, mut reply: Reply) -> Reply {
        for (name, value) in [
            ("cache-control", "no-store"),
            ("x-content-type-options", "nosniff"),
            ("x-frame-options", "DENY"),
            ("referrer-policy", "same-origin"),
        ] {
            if let (Ok(name), Ok(value)) = (
                HeaderName::from_bytes(name.as_bytes()),
                HeaderValue::from_str(value),
            ) {
                reply.headers.push((name, value));
            }
        }
        reply
    }

    fn public_user(&self, user: &AuthUser) -> AuthResult<PublicUser> {
        Ok(user.public())
    }

    async fn find_by_email(&self, email: &str) -> Result<Option<AuthUser>, StoreError> {
        self.inner.store.find_user_by_email(email).await
    }

    fn validate_password(&self, password: &str, confirmation: &str) -> AuthResult<()> {
        let length = password.chars().count();
        if length < self.inner.config.minimum_password_length {
            return Err(AuthError::field(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Check the form.",
                "password",
                format!(
                    "must be at least {} characters",
                    self.inner.config.minimum_password_length
                ),
            ));
        }
        if length > self.inner.config.maximum_password_length {
            return Err(AuthError::field(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Check the form.",
                "password",
                format!(
                    "must be at most {} characters",
                    self.inner.config.maximum_password_length
                ),
            ));
        }
        if password != confirmation {
            return Err(AuthError::field(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Check the form.",
                "password_confirmation",
                "doesn't match Password",
            ));
        }
        Ok(())
    }

    fn throttle(&self, key: &str) -> bool {
        let now = crate::time::now_unix();
        let window = self.inner.config.throttle_window.as_secs() as i64;
        let mut map = self
            .inner
            .throttle
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // Keep a hostile stream of random emails from growing this map without
        // bound. Under a flood, new keys fail closed instead of consuming memory.
        if map.len() >= 10_000 {
            map.retain(|_, attempt| now - attempt.started < window);
            if map.len() >= 10_000 {
                return false;
            }
        }
        match map.get_mut(key) {
            Some(attempt) if now - attempt.started < window => {
                if attempt.count >= self.inner.config.throttle_attempts {
                    false
                } else {
                    attempt.count += 1;
                    true
                }
            }
            Some(attempt) => {
                *attempt = Attempt {
                    started: now,
                    count: 1,
                };
                true
            }
            None => {
                map.insert(
                    key.to_string(),
                    Attempt {
                        started: now,
                        count: 1,
                    },
                );
                true
            }
        }
    }

    fn clear_throttle(&self, key: &str) {
        self.inner
            .throttle
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(key);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Home,
    LoginPage,
    Login,
    RegisterPage,
    Register,
    Logout,
    Session,
    Account,
}

impl Action {
    fn mutation(self) -> bool {
        matches!(self, Action::Login | Action::Register | Action::Logout)
    }
}

fn action(method: &Method, path: &str) -> Result<Action, StatusCode> {
    let known = matches!(
        path,
        "/" | "/login" | "/register" | "/logout" | "/session" | "/account"
    );
    if method == Method::GET || method == Method::HEAD {
        return match path {
            "/" => Ok(Action::Home),
            "/login" => Ok(Action::LoginPage),
            "/register" => Ok(Action::RegisterPage),
            "/session" => Ok(Action::Session),
            "/account" => Ok(Action::Account),
            _ if known => Err(StatusCode::METHOD_NOT_ALLOWED),
            _ => Err(StatusCode::NOT_FOUND),
        };
    }
    if method == Method::POST {
        return match path {
            "/login" => Ok(Action::Login),
            "/register" => Ok(Action::Register),
            "/logout" => Ok(Action::Logout),
            _ if known => Err(StatusCode::METHOD_NOT_ALLOWED),
            _ => Err(StatusCode::NOT_FOUND),
        };
    }
    if known {
        Err(StatusCode::METHOD_NOT_ALLOWED)
    } else {
        Err(StatusCode::NOT_FOUND)
    }
}

fn hash_password(password: &str) -> AuthResult<String> {
    let entropy = Uuid::new_v4();
    let salt = SaltString::encode_b64(entropy.as_bytes()).map_err(AuthError::internal)?;
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(AuthError::internal)
}

fn verify_password(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).ok().is_some_and(|parsed| {
        Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok()
    })
}

fn dummy_hash() -> &'static str {
    static DUMMY: OnceLock<String> = OnceLock::new();
    DUMMY.get_or_init(|| {
        hash_password("not a real password").unwrap_or_else(|_| {
            "$argon2id$v=19$m=19456,t=2,p=1$YWJjZGVmZ2hpamtsbW5vcA$YWJjZGVmZ2hpamtsbW5vcA"
                .to_string()
        })
    })
}

fn remember_token(session_version: i64) -> String {
    format!(
        "{session_version}.{}{}",
        Uuid::new_v4().simple(),
        Uuid::new_v4().simple()
    )
}

fn digest(token: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(token.as_bytes());
    let bytes = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

fn lock_expired(user: &AuthUser, unlock_in: Duration) -> bool {
    let Some(locked) = crate::time::parse(&user.locked_at) else {
        return true;
    };
    crate::time::now_unix() - locked >= unlock_in.as_secs() as i64
}

fn constant_time_eq(left: &str, right: &str) -> bool {
    let left = left.as_bytes();
    let right = right.as_bytes();
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (a, b) in left.iter().zip(right) {
        difference |= a ^ b;
    }
    difference == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::{Body, Params};
    use crate::memory::MemoryStore;
    use crate::session::MemorySession;

    const PASSWORD: &str = "correct horse battery staple";

    fn service() -> Auth {
        Auth::new(
            Arc::new(MemoryStore::new()),
            AuthConfig::default(),
            CookieConfig::default(),
        )
        .unwrap()
    }

    fn setup() -> (Auth, MemorySession) {
        (service(), MemorySession::new())
    }

    fn params(pairs: &[(&str, &str)]) -> Params {
        let mut params = Params::new();
        for (key, value) in pairs {
            params.insert(*key, *value);
        }
        params
    }

    fn request(method: Method, path: &str) -> RequestData {
        RequestData::new(method, path)
    }

    #[tokio::test]
    async fn registration_normalizes_and_hashes() {
        let (auth, _) = setup();
        let user = auth
            .register(" Ada@Example.COM ", PASSWORD, PASSWORD)
            .await
            .unwrap();
        assert_eq!(user.email, "ada@example.com");
        assert_eq!(user.id, 1);
        assert!(user.confirmed);
        let stored = auth
            .inner
            .store
            .find_user_by_email("ada@example.com")
            .await
            .unwrap()
            .unwrap();
        assert!(!stored.encrypted_password.contains(PASSWORD));
        assert!(stored.encrypted_password.starts_with("$argon2id$"));

        let duplicate = auth
            .register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap_err();
        assert_eq!(
            duplicate.field_error("email"),
            Some("has already been taken")
        );
        assert!(auth
            .register("grace@example.com", "short", "short")
            .await
            .is_err());
    }

    #[tokio::test]
    async fn sign_in_starts_a_session_and_tracks_the_user() {
        let (auth, mut session) = setup();
        auth.register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap();
        let sign_in = auth
            .sign_in(
                "ADA@example.com",
                PASSWORD,
                false,
                Some("203.0.113.7"),
                &mut session,
            )
            .await
            .unwrap();
        assert_eq!(sign_in.user.sign_in_count, 1);
        assert_eq!(sign_in.user.current_sign_in_ip, "203.0.113.7");
        assert!(sign_in.remember_token.is_none());
        assert!(auth.current_user(&session).await.unwrap().is_some());
        assert!(auth
            .sign_in("ada@example.com", "wrong", false, None, &mut session)
            .await
            .is_err());
        assert!(auth
            .sign_in("missing@example.com", "wrong", false, None, &mut session)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn session_version_changes_invalidate_the_session() {
        let (auth, mut session) = setup();
        auth.register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap();
        auth.sign_in("ada@example.com", PASSWORD, false, None, &mut session)
            .await
            .unwrap();
        auth.inner
            .store
            .update_user(
                1,
                UserPatch {
                    session_version: Some(2),
                    ..UserPatch::default()
                },
            )
            .await
            .unwrap();
        assert!(auth.current_user(&session).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn remember_cookie_resumes_a_new_session_once() {
        let (auth, mut session) = setup();
        auth.register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap();
        let sign_in = auth
            .sign_in("ada@example.com", PASSWORD, true, None, &mut session)
            .await
            .unwrap();
        let raw = sign_in.remember_token.unwrap();
        let mut other = MemorySession::new();
        assert!(auth.resume(&raw, &mut other).await.unwrap().is_some());
        assert!(auth.current_user(&other).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn remember_token_is_bound_to_the_session_version() {
        let (auth, mut session) = setup();
        auth.register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap();
        let raw = auth
            .sign_in("ada@example.com", PASSWORD, true, None, &mut session)
            .await
            .unwrap()
            .remember_token
            .unwrap();
        auth.inner
            .store
            .update_user(
                1,
                UserPatch {
                    session_version: Some(2),
                    ..UserPatch::default()
                },
            )
            .await
            .unwrap();
        let mut other = MemorySession::new();
        assert!(auth.resume(&raw, &mut other).await.unwrap().is_none());
    }

    #[test]
    fn confirmation_is_rejected_until_delivery_lands() {
        let config = AuthConfig {
            confirmable: true,
            ..AuthConfig::default()
        };
        let error = Auth::new(
            Arc::new(MemoryStore::new()),
            config,
            CookieConfig::default(),
        )
        .unwrap_err();
        assert!(error
            .internal_detail()
            .is_some_and(|detail| detail.contains("confirmable")));
    }

    #[tokio::test]
    async fn lockout_rejects_the_correct_password_until_the_window_ends() {
        let config = AuthConfig {
            maximum_attempts: 2,
            ..AuthConfig::default()
        };
        let auth = Auth::new(
            Arc::new(MemoryStore::new()),
            config,
            CookieConfig::default(),
        )
        .unwrap();
        let mut session = MemorySession::new();
        auth.register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap();
        for _ in 0..2 {
            assert!(auth
                .sign_in("ada@example.com", "wrong", false, None, &mut session)
                .await
                .is_err());
        }
        assert!(auth
            .sign_in("ada@example.com", PASSWORD, false, None, &mut session)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn handle_rejects_missing_csrf_and_accepts_the_session_token() {
        let (auth, mut session) = setup();
        auth.register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap();
        let mut post = request(Method::POST, "/login");
        post.params = params(&[("email", "ada@example.com"), ("password", PASSWORD)]);
        let rejected = auth.handle(post, &mut session).await;
        assert_eq!(rejected.status, StatusCode::FORBIDDEN);

        let mut post = request(Method::POST, "/login");
        post.params = params(&[("email", "ada@example.com"), ("password", PASSWORD)]);
        post.csrf_submitted = Some(session.csrf_token().to_string());
        let accepted = auth.handle(post, &mut session).await;
        assert_eq!(accepted.status, StatusCode::SEE_OTHER);
        assert!(auth.current_user(&session).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn session_json_and_logout_use_the_same_state() {
        let (auth, mut session) = setup();
        auth.register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap();
        let mut login = request(Method::POST, "/login");
        login.params = params(&[("email", "ada@example.com"), ("password", PASSWORD)]);
        login.csrf_submitted = Some(session.csrf_token().to_string());
        assert_eq!(
            auth.handle(login, &mut session).await.status,
            StatusCode::SEE_OTHER
        );

        let mut session_request = request(Method::GET, "/session");
        session_request.wants_json = true;
        let reply = auth.handle(session_request, &mut session).await;
        let Body::Json(body) = reply.body else {
            panic!("session is JSON");
        };
        assert_eq!(body["user"]["email"], "ada@example.com");

        let mut logout = request(Method::POST, "/logout");
        logout.csrf_submitted = Some(session.csrf_token().to_string());
        assert_eq!(
            auth.handle(logout, &mut session).await.status,
            StatusCode::SEE_OTHER
        );
        assert!(auth.current_user(&session).await.unwrap().is_none());
    }

    #[test]
    fn unknown_routes_are_404_and_wrong_methods_are_405() {
        assert_eq!(action(&Method::GET, "/nope"), Err(StatusCode::NOT_FOUND));
        assert_eq!(
            action(&Method::GET, "/logout"),
            Err(StatusCode::METHOD_NOT_ALLOWED)
        );
        assert_eq!(
            action(&Method::POST, "/session"),
            Err(StatusCode::METHOD_NOT_ALLOWED)
        );
    }
}
