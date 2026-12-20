//! Password reset, confirmation, unlock and magic-link flows.

use std::time::Duration;

use crate::audit::{AuditResult, AuthAuditEvent};
use crate::error::AuthError;
use crate::mail_templates::{LinkPurpose, SecurityNotice};
use crate::mailer::Email;
use crate::model::{AuthToken, TokenPurpose, UserPatch};
use crate::service::{lock_expired, Auth, AuthResult, SignIn};
use crate::session::Session;
use http::StatusCode;

impl Auth {
    /// Request a password-reset message.
    ///
    /// The result is always `Ok(())`, including for an unknown email: the
    /// response must not be an account-existence oracle.
    pub async fn request_password_reset(&self, email: &str) -> AuthResult<()> {
        if !self.inner.config.modules.recoverable {
            return Err(AuthError::new(StatusCode::NOT_FOUND, "Not found."));
        }
        let email = crate::model::AuthUser::normalize_email(email);
        if !self.throttle(&format!("reset:{email}")) {
            return Ok(());
        }
        let Some(user) = self
            .find_by_email(&email)
            .await
            .map_err(AuthError::from_store)?
        else {
            return Ok(());
        };
        self.send_link(
            &user,
            LinkPurpose::ResetPassword,
            self.inner.config.reset_within,
            "/password/reset",
        )
        .await
    }

    /// Start a password reset for an administrator.
    ///
    /// The caller must have authorized the administrator. This method takes
    /// no password and returns no token: the account owner chooses the new
    /// password from the single-use link. Current browser sessions,
    /// remember/API credentials, the old password and other one-time links are
    /// revoked immediately, and a security notice is sent. The normal reset
    /// path still applies, so TOTP accounts must complete the second-factor
    /// challenge before they get a session. An unknown address returns
    /// `Ok(())`; do not use this result as an account-existence check.
    pub async fn admin_request_password_reset(&self, email: &str) -> AuthResult<()> {
        if !self.inner.config.modules.recoverable {
            return Err(AuthError::new(StatusCode::NOT_FOUND, "Not found."));
        }
        let email = crate::model::AuthUser::normalize_email(email);
        let Some(mut user) = self
            .find_by_email(&email)
            .await
            .map_err(AuthError::from_store)?
        else {
            return Ok(());
        };
        // The administrator chooses no password. A random, unparseable hash
        // replaces the old one, so the old password stops working until the
        // owner completes the link. The value is never returned or logged.
        let unusable = format!("!admin-reset-{}", uuid::Uuid::new_v4().simple());
        user.session_version = self
            .inner
            .store
            .reset_password(user.id.unwrap_or_default(), unusable.clone())
            .await
            .map_err(AuthError::from_store)?;
        user.encrypted_password = unusable;
        let link = self
            .send_link(
                &user,
                LinkPurpose::AdminResetPassword,
                self.inner.config.reset_within,
                "/password/reset",
            )
            .await;
        self.notify_security(&user, SecurityNotice::AdminResetPassword)
            .await;
        link
    }

    /// Exchange a reset token for a new password.
    pub async fn reset_password(
        &self,
        token: &str,
        password: &str,
        confirmation: &str,
        session: &mut dyn Session,
    ) -> AuthResult<crate::model::PublicUser> {
        if !self.inner.config.modules.recoverable {
            return Err(AuthError::new(StatusCode::NOT_FOUND, "Not found."));
        }
        self.validate_password(password, confirmation)?;
        let mut user = self
            .consume_user(token, TokenPurpose::ResetPassword)
            .await?;
        user.encrypted_password = self.hash_password(password).await?;
        user.session_version = self
            .inner
            .store
            .reset_password(user.id.unwrap_or_default(), user.encrypted_password.clone())
            .await
            .map_err(AuthError::from_store)?;
        user.failed_attempts = 0;
        user.locked_at.clear();
        self.clear_scope_session(session).await?;
        self.audit(
            AuthAuditEvent::new("auth.password_reset", AuditResult::Success)
                .with_user_id(user.id)
                .with_metadata("method", "reset_token"),
        )
        .await;
        self.notify_security(&user, SecurityNotice::PasswordReset)
            .await;
        if self.inner.config.sign_in_after_reset {
            if self.totp_enabled(user.id.unwrap_or_default()).await? {
                self.start_totp_challenge(
                    &user,
                    crate::decision::AuthenticationMethod::Password,
                    false,
                    None,
                    session,
                )
                .await?;
            } else {
                self.start_session(
                    &user,
                    session,
                    &[crate::decision::AuthenticationMethod::Password],
                )
                .await?;
            }
        }
        self.public_user(&user).await
    }

    /// Confirm an account from its raw confirmation token.
    pub async fn confirm(&self, token: &str) -> AuthResult<crate::model::PublicUser> {
        if !self.inner.config.modules.confirmable {
            return Err(AuthError::new(StatusCode::NOT_FOUND, "Not found."));
        }
        let mut user = self.consume_user(token, TokenPurpose::Confirmation).await?;
        user.confirmed_at = crate::time::format(self.now_unix());
        self.inner
            .store
            .update_user(
                user.id.unwrap_or_default(),
                UserPatch {
                    confirmed_at: Some(user.confirmed_at.clone()),
                    ..UserPatch::default()
                },
            )
            .await
            .map_err(AuthError::from_store)?;
        self.audit(AuthAuditEvent::new("auth.confirm", AuditResult::Success).with_user_id(user.id))
            .await;
        self.public_user(&user).await
    }

    /// Send another confirmation link, without revealing whether the account
    /// exists or is already confirmed.
    pub async fn resend_confirmation(&self, email: &str) -> AuthResult<()> {
        if !self.inner.config.modules.confirmable {
            return Err(AuthError::new(StatusCode::NOT_FOUND, "Not found."));
        }
        let email = crate::model::AuthUser::normalize_email(email);
        if !self.throttle(&format!("confirmation:{email}")) {
            return Ok(());
        }
        let Some(user) = self
            .find_by_email(&email)
            .await
            .map_err(AuthError::from_store)?
        else {
            return Ok(());
        };
        if user.confirmed() {
            return Ok(());
        }
        self.issue_confirmation(&user).await
    }

    /// Send an unlock link, without revealing whether the account is locked.
    pub async fn request_unlock(&self, email: &str) -> AuthResult<()> {
        if !self.inner.config.modules.lockable {
            return Err(AuthError::new(StatusCode::NOT_FOUND, "Not found."));
        }
        let email = crate::model::AuthUser::normalize_email(email);
        if !self.throttle(&format!("unlock:{email}")) {
            return Ok(());
        }
        let Some(user) = self
            .find_by_email(&email)
            .await
            .map_err(AuthError::from_store)?
        else {
            return Ok(());
        };
        if !user.locked() {
            return Ok(());
        }
        self.send_link(
            &user,
            LinkPurpose::Unlock,
            self.inner.config.unlock_in,
            "/unlock",
        )
        .await
    }

    /// Unlock an account with a raw unlock token.
    pub async fn unlock(&self, token: &str) -> AuthResult<crate::model::PublicUser> {
        if !self.inner.config.modules.lockable {
            return Err(AuthError::new(StatusCode::NOT_FOUND, "Not found."));
        }
        let mut user = self.consume_user(token, TokenPurpose::Unlock).await?;
        user.failed_attempts = 0;
        user.locked_at.clear();
        self.inner
            .store
            .update_user(
                user.id.unwrap_or_default(),
                UserPatch {
                    failed_attempts: Some(0),
                    locked_at: Some(String::new()),
                    ..UserPatch::default()
                },
            )
            .await
            .map_err(AuthError::from_store)?;
        // Unlocking restores sign-in: clear the per-account login throttle so
        // the next correct password is not blocked by the failed attempts that
        // caused the lockout.
        self.clear_throttle(&format!("login:{}", user.email));
        self.audit(AuthAuditEvent::new("auth.unlock", AuditResult::Success).with_user_id(user.id))
            .await;
        self.public_user(&user).await
    }

    /// Send a passwordless sign-in link, without revealing whether the account
    /// exists.
    pub async fn request_magic_link(&self, email: &str) -> AuthResult<()> {
        if !self.inner.config.modules.magic_link {
            return Err(AuthError::new(StatusCode::NOT_FOUND, "Not found."));
        }
        let email = crate::model::AuthUser::normalize_email(email);
        if !self.throttle(&format!("magic:{email}")) {
            return Ok(());
        }
        let Some(user) = self
            .find_by_email(&email)
            .await
            .map_err(AuthError::from_store)?
        else {
            return Ok(());
        };
        if self.inner.config.confirmable && !user.confirmed() {
            return Ok(());
        }
        self.send_link(
            &user,
            LinkPurpose::MagicLink,
            self.inner.config.magic_within,
            "/magic",
        )
        .await
    }

    /// Consume a magic link and start a session.
    pub async fn magic_sign_in(
        &self,
        token: &str,
        remember: bool,
        ip: Option<&str>,
        session: &mut dyn Session,
    ) -> AuthResult<SignIn> {
        if !self.inner.config.modules.magic_link {
            return Err(AuthError::new(StatusCode::NOT_FOUND, "Not found."));
        }
        let user = self.consume_user(token, TokenPurpose::MagicLink).await?;
        if self.inner.config.modules.lockable
            && user.locked()
            && !lock_expired(&user, self.inner.config.unlock_in, self.now_unix())
        {
            return Err(AuthError::locked());
        }
        if self.inner.config.confirmable && !user.confirmed() && !self.unconfirmed_access(&user) {
            return Err(AuthError::unconfirmed());
        }
        self.finish_sign_in_as(
            user,
            crate::decision::AuthenticationMethod::MagicLink,
            remember,
            ip,
            session,
        )
        .await
    }

    pub(crate) async fn ensure_current_credentials(
        &self,
        user: &crate::model::AuthUser,
    ) -> AuthResult<()> {
        let Some(id) = user.id else {
            return Ok(());
        };
        let Some(fresh) = self.find_by_id(id).await.map_err(AuthError::from_store)? else {
            return Err(AuthError::new(
                StatusCode::UNAUTHORIZED,
                "That account is no longer available.",
            ));
        };
        if fresh.encrypted_password != user.encrypted_password
            || fresh.session_version != user.session_version
        {
            return Err(AuthError::new(
                StatusCode::CONFLICT,
                "The account changed while you were signing in. Try again.",
            ));
        }
        Ok(())
    }

    pub(crate) async fn issue_confirmation(&self, user: &crate::model::AuthUser) -> AuthResult<()> {
        self.send_link(
            user,
            LinkPurpose::Confirmation,
            self.inner.config.confirmation_within,
            "/confirmation",
        )
        .await
    }

    async fn send_link(
        &self,
        user: &crate::model::AuthUser,
        link: LinkPurpose,
        ttl: Duration,
        path: &str,
    ) -> AuthResult<()> {
        let token = self
            .issue(user.id.unwrap_or_default(), link.token_purpose(), ttl)
            .await?;
        let url = self.inner.config.url(&format!("{path}?token={token}"));
        let translations = self.mail_translations();
        let email = crate::mail_templates::link_email(
            &self.inner.config,
            &user.email,
            link,
            &url,
            translations.as_deref(),
        );
        self.deliver(email).await;
        Ok(())
    }

    /// Tell the account owner that a security-sensitive change happened.
    ///
    /// Delivery is best effort, like the token mail: a mail outage must not
    /// roll back a password change or a recovery-code use that already
    /// committed. The purpose is `security`, so a test can find it.
    pub(crate) async fn notify_security(
        &self,
        user: &crate::model::AuthUser,
        notice: SecurityNotice,
    ) {
        let translations = self.mail_translations();
        let email = crate::mail_templates::notice_email(
            &self.inner.config,
            &user.email,
            notice,
            translations.as_deref(),
        );
        self.deliver(email).await;
    }

    async fn deliver(&self, email: Email) {
        let _ = self.inner.mailer.deliver(email).await;
    }

    pub(crate) async fn issue(
        &self,
        user_id: i64,
        purpose: TokenPurpose,
        ttl: Duration,
    ) -> AuthResult<String> {
        let raw = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let expires_at = crate::time::format(self.now_unix() + ttl.as_secs() as i64);
        let token = AuthToken::new(user_id, purpose, digest(&raw), expires_at);
        self.inner
            .store
            .replace_tokens(user_id, purpose, &[token])
            .await
            .map_err(AuthError::from_store)?;
        Ok(raw)
    }

    async fn consume(&self, raw: &str, purpose: TokenPurpose) -> AuthResult<Option<i64>> {
        let Some(token) = self
            .inner
            .store
            .consume_token(&digest(raw), purpose)
            .await
            .map_err(AuthError::from_store)?
        else {
            return Ok(None);
        };
        Ok((!token.expired_at(self.now_unix())).then_some(token.user_id))
    }

    async fn consume_user(
        &self,
        raw: &str,
        purpose: TokenPurpose,
    ) -> AuthResult<crate::model::AuthUser> {
        let Some(id) = self.consume(raw, purpose).await? else {
            return Err(AuthError::invalid_token());
        };
        self.find_by_id(id)
            .await
            .map_err(AuthError::from_store)?
            .ok_or_else(AuthError::invalid_token)
    }

    /// Revoke a remember token supplied by the browser.
    pub async fn revoke_remember_token(&self, raw: &str) -> AuthResult<()> {
        if raw.is_empty() {
            return Ok(());
        }
        self.inner
            .store
            .consume_token(&digest(raw), TokenPurpose::Remember)
            .await
            .map_err(AuthError::from_store)?;
        Ok(())
    }

    pub(crate) async fn delete_tokens(
        &self,
        user_id: i64,
        purpose: TokenPurpose,
    ) -> AuthResult<()> {
        self.inner
            .store
            .delete_tokens(user_id, purpose)
            .await
            .map_err(AuthError::from_store)?;
        Ok(())
    }
}

pub(crate) fn digest(token: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(token.as_bytes());
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}
