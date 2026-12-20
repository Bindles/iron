//! TOTP enrollment, sign-in challenges and recovery codes.

use crate::audit::{AuditResult, AuthAuditEvent};
use crate::error::AuthError;
use crate::model::{AuthToken, TokenPurpose, Totp};
use crate::service::{lock_expired, Auth, AuthResult, SignIn};
use crate::session::Session;
use crate::totp::{
    generate_recovery, generate_secret, hash_recovery, totp_uri, totp_verified_step, totp_verify,
};
use http::StatusCode;

const SESSION_TOTP_USER_ID: &str = "auth.totp_user_id";
const SESSION_TOTP_VERSION: &str = "auth.totp_version";
const SESSION_TOTP_STARTED: &str = "auth.totp_started";
const SESSION_TOTP_REMEMBER: &str = "auth.totp_remember";
const SESSION_TOTP_METHOD: &str = "auth.totp_method";
const SESSION_TOTP_IP: &str = "auth.totp_ip";
const SESSION_TOTP_ATTEMPTS: &str = "auth.totp_attempts";
const MAX_TOTP_ATTEMPTS: u32 = 5;

/// The outcome of one authenticator-or-recovery check.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TotpCheck {
    /// A fresh authenticator code; its clock step is now spent.
    StepAccepted,
    /// A recovery code; it was removed from the account.
    RecoveryAccepted,
    /// A valid authenticator code whose step was already spent.
    Replayed,
    /// Neither a valid code nor a usable recovery code.
    Rejected,
}

impl Auth {
    pub(crate) async fn totp_enabled(&self, user_id: i64) -> AuthResult<bool> {
        Ok(self
            .inner
            .store
            .find_totp(user_id)
            .await
            .map_err(AuthError::from_store)?
            .is_some_and(|row| row.enabled()))
    }

    async fn find_totp(&self, user_id: i64) -> AuthResult<Option<Totp>> {
        self.inner
            .store
            .find_totp(user_id)
            .await
            .map_err(AuthError::from_store)
    }

    /// Create a pending secret and return its `otpauth://` URI. The factor is
    /// not active until [`Auth::confirm_totp`] verifies a code.
    pub async fn begin_totp(&self, user_id: i64) -> AuthResult<(String, String)> {
        if !self.inner.config.modules.two_factor_authenticatable {
            return Err(AuthError::new(StatusCode::NOT_FOUND, "Not found."));
        }
        let Some(user) = self
            .find_by_id(user_id)
            .await
            .map_err(AuthError::from_store)?
        else {
            return Err(AuthError::new(
                StatusCode::UNAUTHORIZED,
                "That account is no longer available.",
            ));
        };
        if self.totp_enabled(user_id).await? {
            return Err(AuthError::new(
                StatusCode::CONFLICT,
                "Two-factor authentication is already on.",
            ));
        }
        let secret = generate_secret();
        let uri = totp_uri(&self.inner.config.totp, &user.email, &secret);
        let row = Totp {
            id: None,
            user_id,
            secret: secret.clone(),
            enabled_at: String::new(),
            created_at: crate::time::format(self.now_unix()),
            updated_at: crate::time::format(self.now_unix()),
            last_used_step: None,
        };
        self.inner
            .store
            .upsert_totp(row)
            .await
            .map_err(AuthError::from_store)?;
        Ok((secret, uri))
    }

    /// Turn the second factor on and return the only plaintext copy of the
    /// recovery codes.
    pub async fn confirm_totp(&self, user_id: i64, code: &str) -> AuthResult<Vec<String>> {
        if !self.inner.config.modules.two_factor_authenticatable {
            return Err(AuthError::new(StatusCode::NOT_FOUND, "Not found."));
        }
        let Some(row) = self.find_totp(user_id).await? else {
            return Err(AuthError::field(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Start two-factor setup first.",
                "code",
                "is not valid",
            ));
        };
        if row.enabled() {
            return Err(AuthError::new(
                StatusCode::CONFLICT,
                "Two-factor authentication is already on.",
            ));
        }
        if !totp_verify(
            &row.secret,
            code,
            self.now_unix(),
            &self.inner.config.totp,
        ) {
            return Err(AuthError::field(
                StatusCode::UNPROCESSABLE_ENTITY,
                "That code is not valid.",
                "code",
                "is not valid",
            ));
        }
        let (codes, hashes) = generate_recovery(self.inner.config.totp.recovery_codes);
        self.store_recovery_tokens(user_id, &hashes).await?;
        self.inner
            .store
            .upsert_totp(Totp {
                id: row.id,
                user_id,
                secret: row.secret,
                enabled_at: crate::time::format(self.now_unix()),
                created_at: row.created_at,
                updated_at: crate::time::format(self.now_unix()),
                last_used_step: row.last_used_step,
            })
            .await
            .map_err(AuthError::from_store)?;
        self.delete_tokens(user_id, TokenPurpose::Remember).await?;
        self.audit(
            AuthAuditEvent::new("auth.totp_enable", AuditResult::Success).with_user(user_id),
        )
        .await;
        Ok(codes)
    }

    /// Turn the second factor off with a current authenticator or recovery
    /// code.
    pub async fn disable_totp(&self, user_id: i64, code: &str) -> AuthResult<()> {
        if !self.inner.config.modules.two_factor_authenticatable {
            return Err(AuthError::new(StatusCode::NOT_FOUND, "Not found."));
        }
        let Some(row) = self.find_totp(user_id).await? else {
            return Err(AuthError::new(
                StatusCode::CONFLICT,
                "Two-factor authentication is not on.",
            ));
        };
        if !row.enabled() {
            return Err(AuthError::new(
                StatusCode::CONFLICT,
                "Two-factor authentication is not on.",
            ));
        }
        if !matches!(
            self.check_totp_or_recovery(user_id, &row.secret, code)
                .await?,
            TotpCheck::StepAccepted | TotpCheck::RecoveryAccepted
        ) {
            return Err(AuthError::field(
                StatusCode::UNPROCESSABLE_ENTITY,
                "That code is not valid.",
                "code",
                "is not valid",
            ));
        }
        self.inner
            .store
            .upsert_totp(Totp {
                id: row.id,
                user_id,
                secret: String::new(),
                enabled_at: String::new(),
                created_at: row.created_at,
                updated_at: crate::time::format(self.now_unix()),
                // The row is inert until a new secret is confirmed, and a new
                // secret must not inherit an old code's step.
                last_used_step: None,
            })
            .await
            .map_err(AuthError::from_store)?;
        self.delete_tokens(user_id, TokenPurpose::TotpRecovery)
            .await?;
        self.audit(
            AuthAuditEvent::new("auth.totp_disable", AuditResult::Success).with_user(user_id),
        )
        .await;
        Ok(())
    }

    /// Replace every unused recovery code after checking a current code.
    pub async fn regenerate_totp_recovery_codes(
        &self,
        user_id: i64,
        code: &str,
    ) -> AuthResult<Vec<String>> {
        if !self.inner.config.modules.two_factor_authenticatable {
            return Err(AuthError::new(StatusCode::NOT_FOUND, "Not found."));
        }
        let Some(row) = self.find_totp(user_id).await? else {
            return Err(AuthError::new(
                StatusCode::CONFLICT,
                "Two-factor authentication is not on.",
            ));
        };
        if !row.enabled()
            || !matches!(
                self.check_totp_or_recovery(user_id, &row.secret, code)
                    .await?,
                TotpCheck::StepAccepted | TotpCheck::RecoveryAccepted
            )
        {
            return Err(AuthError::field(
                StatusCode::UNPROCESSABLE_ENTITY,
                "That code is not valid.",
                "code",
                "is not valid",
            ));
        }
        let (codes, hashes) = generate_recovery(self.inner.config.totp.recovery_codes);
        self.store_recovery_tokens(user_id, &hashes).await?;
        Ok(codes)
    }

    /// Complete a pending password, magic-link or Google sign-in with a
    /// six-digit authenticator code or an unused recovery code.
    pub async fn sign_in_totp(
        &self,
        code: &str,
        ip: Option<&str>,
        session: &mut dyn Session,
    ) -> AuthResult<SignIn> {
        if !self.inner.config.modules.two_factor_authenticatable {
            return Err(AuthError::new(StatusCode::NOT_FOUND, "Not found."));
        }
        let Some(id) = session
            .get(&self.totp_key(SESSION_TOTP_USER_ID))
            .await
            .map_err(AuthError::from_session)?
            .and_then(|value| value.parse::<i64>().ok())
        else {
            return Err(totp_expired());
        };
        let started = session
            .get(&self.totp_key(SESSION_TOTP_STARTED))
            .await
            .map_err(AuthError::from_session)?
            .and_then(|value| value.parse::<i64>().ok());
        let version = session
            .get(&self.totp_key(SESSION_TOTP_VERSION))
            .await
            .map_err(AuthError::from_session)?
            .unwrap_or_default();
        if started.is_none_or(|started| {
            self.now_unix() - started
                > self.inner.config.totp.challenge_ttl.as_secs() as i64
        }) {
            self.clear_totp_challenge(session).await?;
            return Err(totp_expired());
        }
        if let Some(bound) = session
            .get(&self.totp_key(SESSION_TOTP_IP))
            .await
            .map_err(AuthError::from_session)?
            .filter(|ip| !ip.is_empty())
        {
            if Some(bound.as_str()) != ip {
                self.clear_totp_challenge(session).await?;
                return Err(totp_expired());
            }
        }
        let Some(user) = self.find_by_id(id).await.map_err(AuthError::from_store)? else {
            self.clear_totp_challenge(session).await?;
            return Err(totp_expired());
        };
        let Some(totp) = self.find_totp(id).await? else {
            self.clear_totp_challenge(session).await?;
            return Err(totp_expired());
        };
        if !totp.enabled() || version != user.session_version.to_string() {
            self.clear_totp_challenge(session).await?;
            return Err(totp_expired());
        }
        if self.inner.config.modules.lockable
            && user.locked()
            && !lock_expired(&user, self.inner.config.unlock_in, self.now_unix())
        {
            self.clear_totp_challenge(session).await?;
            return Err(AuthError::locked());
        }
        let method = session
            .get(&self.totp_key(SESSION_TOTP_METHOD))
            .await
            .map_err(AuthError::from_session)?
            .as_deref()
            .and_then(crate::decision::AuthenticationMethod::parse)
            .unwrap_or(crate::decision::AuthenticationMethod::Password);
        let remember = session
            .get(&self.totp_key(SESSION_TOTP_REMEMBER))
            .await
            .map_err(AuthError::from_session)?
            .as_deref()
            == Some("true");
        match self.check_totp_or_recovery(id, &totp.secret, code).await? {
            TotpCheck::StepAccepted => {
                let sign_in = self
                    .complete_sign_in_as(
                        user,
                        &[method, crate::decision::AuthenticationMethod::Totp],
                        remember,
                        ip,
                        session,
                    )
                    .await?;
                self.clear_totp_challenge(session).await?;
                return Ok(sign_in);
            }
            TotpCheck::RecoveryAccepted => {
                // A recovery code is a break-glass credential. Using one
                // revokes every existing browser session, remember cookie and
                // API token, so a stolen credential cannot survive the
                // recovery. The new session is created after the version bump.
                let mut user = user;
                user.session_version = self
                    .inner
                    .store
                    .revoke_sessions(id)
                    .await
                    .map_err(AuthError::from_store)?;
                self.audit(
                    AuthAuditEvent::new("auth.session_revoke", AuditResult::Success)
                        .with_user(id)
                        .with_metadata("reason", "recovery_code"),
                )
                .await;
                self.notify_security(&user, crate::mail_templates::SecurityNotice::RecoveryCode)
                    .await;
                let sign_in = self
                    .complete_sign_in_as(
                        user,
                        &[method, crate::decision::AuthenticationMethod::RecoveryCode],
                        remember,
                        ip,
                        session,
                    )
                    .await?;
                self.clear_totp_challenge(session).await?;
                return Ok(sign_in);
            }
            // The code verified but its step is already spent. A replayed code
            // is answered like a wrong one and costs an attempt, so it neither
            // signs in nor reveals that the code was once valid.
            TotpCheck::Replayed => {
                self.audit(
                    AuthAuditEvent::new("auth.totp_replay", AuditResult::Failure).with_user(id),
                )
                .await;
            }
            TotpCheck::Rejected => {}
        }
        let attempts = session
            .get(&self.totp_key(SESSION_TOTP_ATTEMPTS))
            .await
            .map_err(AuthError::from_session)?
            .and_then(|value| value.parse::<u32>().ok())
            .unwrap_or(0)
            + 1;
        if attempts >= MAX_TOTP_ATTEMPTS {
            self.clear_totp_challenge(session).await?;
            return Err(AuthError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "Too many codes. Sign in again.",
            ));
        }
        session
            .set(&self.totp_key(SESSION_TOTP_ATTEMPTS), attempts.to_string())
            .await
            .map_err(AuthError::from_session)?;
        Err(AuthError::field(
            StatusCode::UNPROCESSABLE_ENTITY,
            "That code is not valid.",
            "code",
            "is not valid",
        ))
    }

    pub(crate) async fn start_totp_challenge(
        &self,
        user: &crate::model::AuthUser,
        method: crate::decision::AuthenticationMethod,
        remember: bool,
        ip: Option<&str>,
        session: &mut dyn Session,
    ) -> AuthResult<()> {
        self.clear_totp_challenge(session).await?;
        // Rotate the session id but restore every signed-in scope's envelope.
        let scope = self.config().scope.clone();
        let mut envelope = crate::session_envelope::read(session)
            .await
            .map_err(AuthError::from_session)?;
        session
            .regenerate()
            .await
            .map_err(AuthError::from_session)?;
        // Rotation gives the host session a fresh CSRF token. Keep any
        // already-signed-in acting scope in sync with it; other scopes keep
        // their own tokens and entries.
        let fresh_csrf = session.csrf_token().to_string();
        if !fresh_csrf.is_empty() {
            if let Some(entry) = envelope.get_mut(&scope) {
                entry.csrf = fresh_csrf;
            }
        }
        crate::session_envelope::write(session, &envelope)
            .await
            .map_err(|error| AuthError::internal(format!("auth session envelope: {error}")))?;
        let id = user.id.unwrap_or_default();
        session
            .set(&self.totp_key(SESSION_TOTP_USER_ID), id.to_string())
            .await
            .map_err(AuthError::from_session)?;
        session
            .set(
                &self.totp_key(SESSION_TOTP_VERSION),
                user.session_version.to_string(),
            )
            .await
            .map_err(AuthError::from_session)?;
        session
            .set(
                &self.totp_key(SESSION_TOTP_STARTED),
                self.now_unix().to_string(),
            )
            .await
            .map_err(AuthError::from_session)?;
        session
            .set(&self.totp_key(SESSION_TOTP_REMEMBER), remember.to_string())
            .await
            .map_err(AuthError::from_session)?;
        session
            .set(
                &self.totp_key(SESSION_TOTP_METHOD),
                method.as_str().to_string(),
            )
            .await
            .map_err(AuthError::from_session)?;
        session
            .set(
                &self.totp_key(SESSION_TOTP_IP),
                ip.unwrap_or_default().to_string(),
            )
            .await
            .map_err(AuthError::from_session)?;
        session
            .set(&self.totp_key(SESSION_TOTP_ATTEMPTS), "0".to_string())
            .await
            .map_err(AuthError::from_session)?;
        Ok(())
    }

    pub(crate) async fn clear_totp_challenge(&self, session: &mut dyn Session) -> AuthResult<()> {
        for key in [
            SESSION_TOTP_USER_ID,
            SESSION_TOTP_VERSION,
            SESSION_TOTP_STARTED,
            SESSION_TOTP_REMEMBER,
            SESSION_TOTP_METHOD,
            SESSION_TOTP_IP,
            SESSION_TOTP_ATTEMPTS,
        ] {
            session
                .remove(&self.totp_key(key))
                .await
                .map_err(AuthError::from_session)?;
        }
        Ok(())
    }

    pub(crate) async fn has_totp_challenge(&self, session: &dyn Session) -> AuthResult<bool> {
        Ok(session
            .get(&self.totp_key(SESSION_TOTP_USER_ID))
            .await
            .map_err(AuthError::from_session)?
            .is_some())
    }

    async fn store_recovery_tokens(&self, user_id: i64, hashes: &[String]) -> AuthResult<()> {
        let expires_at = crate::time::format(self.now_unix() + 100 * 365 * 24 * 60 * 60);
        let tokens = hashes
            .iter()
            .map(|hash| {
                AuthToken::new(
                    user_id,
                    TokenPurpose::TotpRecovery,
                    hash.clone(),
                    expires_at.clone(),
                )
            })
            .collect::<Vec<_>>();
        self.inner
            .store
            .replace_tokens(user_id, TokenPurpose::TotpRecovery, &tokens)
            .await
            .map_err(AuthError::from_store)
    }

    /// Accept one authenticator code or recovery code, once.
    ///
    /// A valid authenticator code is recorded on its clock step before this
    /// returns, so the same code cannot be presented again. The result keeps
    /// the replay case separate for the audit event.
    async fn check_totp_or_recovery(
        &self,
        user_id: i64,
        secret: &str,
        code: &str,
    ) -> AuthResult<TotpCheck> {
        if let Some(step) = totp_verified_step(
            secret,
            code,
            self.now_unix(),
            &self.inner.config.totp,
        ) {
            return Ok(if self.consume_totp_step(user_id, step).await? {
                TotpCheck::StepAccepted
            } else {
                TotpCheck::Replayed
            });
        }
        Ok(if self.consume_recovery(user_id, code).await? {
            TotpCheck::RecoveryAccepted
        } else {
            TotpCheck::Rejected
        })
    }

    /// Record an authenticator step before accepting its code.
    ///
    /// Returns `false` when the step was already used, which is how a replayed
    /// code is refused across processes and restarts.
    async fn consume_totp_step(&self, user_id: i64, step: i64) -> AuthResult<bool> {
        self.inner
            .store
            .consume_totp_step(user_id, step)
            .await
            .map_err(AuthError::from_store)
    }

    async fn consume_recovery(&self, user_id: i64, code: &str) -> AuthResult<bool> {
        let removed = self
            .inner
            .store
            .consume_token(&hash_recovery(code), TokenPurpose::TotpRecovery)
            .await
            .map_err(AuthError::from_store)?;
        Ok(removed.is_some_and(|token| token.user_id == user_id))
    }
}

fn totp_expired() -> AuthError {
    AuthError::new(
        StatusCode::UNAUTHORIZED,
        "That sign-in attempt expired. Sign in again.",
    )
}
