//! Account email, password and provider changes.

use http::StatusCode;

use crate::audit::{AuditResult, AuthAuditEvent};
use crate::error::AuthError;
use crate::model::{Patch, PublicUser, UserPatch};
use crate::service::{Auth, AuthResult};

impl Auth {
    /// Change the email after checking the current password. With
    /// `confirmable` on, the new address must be confirmed again.
    pub async fn change_email(
        &self,
        user_id: i64,
        email: &str,
        password: &str,
    ) -> AuthResult<PublicUser> {
        if !self.inner.config.modules.registerable {
            return Err(AuthError::new(StatusCode::NOT_FOUND, "Not found."));
        }
        let Some(mut user) = self
            .find_by_id(user_id)
            .await
            .map_err(AuthError::from_store)?
        else {
            return Err(AuthError::new(
                StatusCode::UNAUTHORIZED,
                "That account is no longer available.",
            ));
        };
        if user.encrypted_password.is_empty()
            || !self
                .verify_password(password, &user.encrypted_password)
                .await?
        {
            return Err(AuthError::field(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Check the form.",
                "current_password",
                "is not valid",
            ));
        }
        let email = crate::model::AuthUser::normalize_email(email);
        self.validate_email_rule(&email)?;
        if email == user.email {
            return self.public_user(&user).await;
        }
        if self
            .find_by_email(&email)
            .await
            .map_err(AuthError::from_store)?
            .is_some_and(|other| other.id != user.id)
        {
            return Err(AuthError::field(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Check the form.",
                "email",
                "has already been taken",
            ));
        }
        user.email = email;
        if self.inner.config.confirmable {
            user.confirmed_at.clear();
        }
        self.inner
            .store
            .change_email(
                user_id,
                UserPatch {
                    email: Some(user.email.clone()),
                    confirmed_at: self.inner.config.confirmable.then(String::new),
                    ..UserPatch::default()
                },
            )
            .await
            .map_err(AuthError::from_store)?;
        if self.inner.config.confirmable {
            self.issue_confirmation(&user).await?;
        }
        self.public_user(&user).await
    }

    /// Change the password. The current password is required unless the
    /// account has no password yet, which is true for an account first created
    /// through Google.
    pub async fn change_password(
        &self,
        user_id: i64,
        current: &str,
        password: &str,
        confirmation: &str,
    ) -> AuthResult<()> {
        if !self.inner.config.modules.registerable
            || !self.inner.config.modules.database_authenticatable
        {
            return Err(AuthError::new(StatusCode::NOT_FOUND, "Not found."));
        }
        let Some(mut user) = self
            .find_by_id(user_id)
            .await
            .map_err(AuthError::from_store)?
        else {
            return Err(AuthError::new(
                StatusCode::UNAUTHORIZED,
                "That account is no longer available.",
            ));
        };
        if !user.encrypted_password.is_empty()
            && !self
                .verify_password(current, &user.encrypted_password)
                .await?
        {
            return Err(AuthError::field(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Check the form.",
                "current_password",
                "is not valid",
            ));
        }
        self.validate_password(password, confirmation)?;
        let encrypted_password = self.hash_password(password).await?;
        user.session_version = self
            .inner
            .store
            .reset_password(user_id, encrypted_password.clone())
            .await
            .map_err(AuthError::from_store)?;
        user.encrypted_password = encrypted_password;
        Ok(())
    }

    /// Delete the current account after checking its password.
    ///
    /// The store removes the account and its stored credentials in one
    /// operation: one-time tokens, remember tokens, API tokens and TOTP state.
    /// When a passkey backend is registered, every passkey and pending
    /// ceremony for the account is removed too. The current scope session is
    /// cleared and the host's session inventory for the account is revoked
    /// when available.
    pub async fn delete_account(
        &self,
        user_id: i64,
        password: &str,
        session: &mut dyn crate::session::Session,
    ) -> AuthResult<()> {
        if !self.inner.config.modules.registerable {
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
        if user.encrypted_password.is_empty()
            || !self
                .verify_password(password, &user.encrypted_password)
                .await?
        {
            return Err(AuthError::field(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Check the form.",
                "current_password",
                "is not valid",
            ));
        }
        self.inner
            .store
            .delete_user(user_id)
            .await
            .map_err(AuthError::from_store)?;
        if let Ok(backend) = self.passkey_backend() {
            if backend.delete_all(user_id).await.is_err() {
                self.audit(
                    AuthAuditEvent::new("auth.passkey_cleanup", AuditResult::Failure)
                        .with_user_id(Some(user_id)),
                )
                .await;
            }
        }
        if let Some(directory) = self.session_directory() {
            if let Ok(summaries) = directory.list(user_id).await {
                for summary in summaries {
                    let _ = directory.revoke(user_id, &summary.id).await;
                }
            }
        }
        self.clear_scope_session(session).await?;
        self.audit(
            AuthAuditEvent::new("auth.account_deleted", AuditResult::Success)
                .with_user_id(Some(user_id)),
        )
        .await;
        Ok(())
    }

    /// Remove an OAuth provider subject from an account that has a password.
    /// An account created through the provider must set a password first.
    pub async fn disconnect_oauth(&self, user_id: i64, provider: &str) -> AuthResult<()> {
        let Some(kind) = crate::oauth::OAuthProvider::parse(provider) else {
            return Err(AuthError::new(StatusCode::NOT_FOUND, "Not found."));
        };
        if !self.inner.config.modules.omniauthable {
            return Err(AuthError::new(StatusCode::NOT_FOUND, "Not found."));
        }
        let provider = kind.as_str();
        let display = kind.display_name();
        let action = format!("auth.{provider}_unlink");
        let audit_provider = (provider != "google").then_some(provider);
        let Some(user) = self
            .find_by_id(user_id)
            .await
            .map_err(AuthError::from_store)?
        else {
            self.audit_oauth_event(
                &action,
                AuditResult::Failure,
                Some(user_id),
                Some("no_account"),
                audit_provider,
            )
            .await;
            return Err(AuthError::new(
                StatusCode::UNAUTHORIZED,
                "That account is no longer available.",
            ));
        };
        if user.oauth_provider != provider || user.oauth_subject.is_none() {
            self.audit_oauth_event(
                &action,
                AuditResult::Failure,
                Some(user_id),
                Some("not_connected"),
                audit_provider,
            )
            .await;
            return Err(AuthError::new(
                StatusCode::CONFLICT,
                format!("{display} is not connected to this account."),
            ));
        }
        if user.encrypted_password.is_empty() {
            self.audit_oauth_event(
                &action,
                AuditResult::Failure,
                Some(user_id),
                Some("password_required"),
                audit_provider,
            )
            .await;
            return Err(AuthError::new(
                StatusCode::CONFLICT,
                format!("Set a password before you disconnect {display}."),
            ));
        }
        self.inner
            .store
            .update_user(
                user_id,
                UserPatch {
                    oauth_provider: Some(String::new()),
                    oauth_subject: Patch::Clear,
                    ..UserPatch::default()
                },
            )
            .await
            .map_err(AuthError::from_store)?;
        self.audit_oauth_event(
            &action,
            AuditResult::Success,
            Some(user_id),
            None,
            audit_provider,
        )
        .await;
        Ok(())
    }

    /// Remove the Google subject from an account that has a password. An
    /// account created through Google must set a password first.
    pub async fn disconnect_google(&self, user_id: i64) -> AuthResult<()> {
        self.disconnect_oauth(user_id, "google").await
    }
}
