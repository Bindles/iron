//! Password reset, confirmation, unlock and magic-link flows.

use std::time::Duration;

use crate::error::AuthError;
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
            TokenPurpose::ResetPassword,
            self.inner.config.reset_within,
            "reset_password",
            "Reset your password",
            "Use this link to choose a new password for",
            "/password/reset",
        )
        .await
    }

    /// Exchange a reset token for a new password.
    pub async fn reset_password(
        &self,
        token: &str,
        password: &str,
        confirmation: &str,
        session: &mut dyn Session,
    ) -> AuthResult<crate::model::PublicUser> {
        self.validate_password(password, confirmation)?;
        let mut user = self
            .consume_user(token, TokenPurpose::ResetPassword)
            .await?;
        user.encrypted_password = self.hash_password(password).await?;
        user.session_version += 1;
        user.failed_attempts = 0;
        user.locked_at.clear();
        self.inner
            .store
            .set_password(
                user.id.unwrap_or_default(),
                UserPatch {
                    encrypted_password: Some(user.encrypted_password.clone()),
                    session_version: Some(user.session_version),
                    failed_attempts: Some(0),
                    locked_at: Some(String::new()),
                    ..UserPatch::default()
                },
            )
            .await
            .map_err(AuthError::from_store)?;
        session.destroy().await.map_err(AuthError::from_session)?;
        if self.inner.config.sign_in_after_reset {
            if self.totp_enabled(user.id.unwrap_or_default()).await? {
                self.start_totp_challenge(&user, false, None, session)
                    .await?;
            } else {
                self.start_session(&user, session).await?;
            }
        }
        self.public_user(&user).await
    }

    /// Confirm an account from its raw confirmation token.
    pub async fn confirm(&self, token: &str) -> AuthResult<crate::model::PublicUser> {
        let mut user = self.consume_user(token, TokenPurpose::Confirmation).await?;
        user.confirmed_at = crate::time::now();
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
        self.public_user(&user).await
    }

    /// Send another confirmation link, without revealing whether the account
    /// exists or is already confirmed.
    pub async fn resend_confirmation(&self, email: &str) -> AuthResult<()> {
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
            TokenPurpose::Unlock,
            self.inner.config.unlock_in,
            "unlock",
            "Unlock your account",
            "Use this link to unlock your",
            "/unlock",
        )
        .await
    }

    /// Unlock an account with a raw unlock token.
    pub async fn unlock(&self, token: &str) -> AuthResult<crate::model::PublicUser> {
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
        self.public_user(&user).await
    }

    /// Send a passwordless sign-in link, without revealing whether the account
    /// exists.
    pub async fn request_magic_link(&self, email: &str) -> AuthResult<()> {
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
            TokenPurpose::MagicLink,
            self.inner.config.magic_within,
            "magic_link",
            "Sign in to your account",
            "Use this link to sign in to",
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
        let user = self.consume_user(token, TokenPurpose::MagicLink).await?;
        if user.locked() && !lock_expired(&user, self.inner.config.unlock_in) {
            return Err(AuthError::locked());
        }
        if self.inner.config.confirmable && !user.confirmed() && !self.unconfirmed_access(&user) {
            return Err(AuthError::unconfirmed());
        }
        self.finish_sign_in(user, remember, ip, session).await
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
            TokenPurpose::Confirmation,
            self.inner.config.confirmation_within,
            "confirmation",
            "Confirm your email",
            "Confirm your email with this link for",
            "/confirmation",
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn send_link(
        &self,
        user: &crate::model::AuthUser,
        purpose: TokenPurpose,
        ttl: Duration,
        mail_purpose: &str,
        subject: &str,
        lead: &str,
        path: &str,
    ) -> AuthResult<()> {
        let token = self
            .issue(user.id.unwrap_or_default(), purpose, ttl)
            .await?;
        let url = self.inner.config.url(&format!("{path}?token={token}"));
        self.send(
            user,
            mail_purpose,
            subject,
            &format!("{lead} {}: {url}", self.inner.config.app_name),
        )
        .await;
        Ok(())
    }

    async fn send(&self, user: &crate::model::AuthUser, purpose: &str, subject: &str, body: &str) {
        let email = Email {
            to: user.email.clone(),
            subject: subject.to_string(),
            body: body.to_string(),
            purpose: purpose.to_string(),
        };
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
        let expires_at = crate::time::format(crate::time::now_unix() + ttl.as_secs() as i64);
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
        Ok((!token.expired()).then_some(token.user_id))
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
