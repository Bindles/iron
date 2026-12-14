//! Account email, password and provider changes.

use http::StatusCode;

use crate::audit::AuditResult;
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
        if !crate::model::AuthUser::valid_email(&email) {
            return Err(AuthError::field(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Check the form.",
                "email",
                "is invalid",
            ));
        }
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

    /// Remove the Google subject from an account that has a password. An
    /// account created through Google must set a password first.
    pub async fn disconnect_google(&self, user_id: i64) -> AuthResult<()> {
        let Some(user) = self
            .find_by_id(user_id)
            .await
            .map_err(AuthError::from_store)?
        else {
            self.audit_google_event(
                "auth.google_unlink",
                AuditResult::Failure,
                Some(user_id),
                Some("no_account"),
            )
            .await;
            return Err(AuthError::new(
                StatusCode::UNAUTHORIZED,
                "That account is no longer available.",
            ));
        };
        if user.oauth_provider != "google" || user.oauth_subject.is_none() {
            self.audit_google_event(
                "auth.google_unlink",
                AuditResult::Failure,
                Some(user_id),
                Some("not_connected"),
            )
            .await;
            return Err(AuthError::new(
                StatusCode::CONFLICT,
                "Google is not connected to this account.",
            ));
        }
        if user.encrypted_password.is_empty() {
            self.audit_google_event(
                "auth.google_unlink",
                AuditResult::Failure,
                Some(user_id),
                Some("password_required"),
            )
            .await;
            return Err(AuthError::new(
                StatusCode::CONFLICT,
                "Set a password before you disconnect Google.",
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
        self.audit_google_event(
            "auth.google_unlink",
            AuditResult::Success,
            Some(user_id),
            None,
        )
        .await;
        Ok(())
    }
}
