use crate::auth::error::AuthError;
use crate::auth::service::{hash_password, validate_password, verify_password, Auth};
use crate::auth::user::{AuthUser, PublicUser};
use crate::http::Status;

impl Auth {
    /// Change the email after checking the current password. With
    /// [`confirmable`](super::AuthConfig::confirmable) on, the new address must
    /// be confirmed again, so existing sessions stop working until it is.
    pub async fn change_email(
        &self,
        user_id: i64,
        email: &str,
        password: &str,
    ) -> crate::auth::AuthResult<PublicUser> {
        let Some(mut user) = self.find_by_id(user_id).await? else {
            return Err(AuthError::new(
                Status::UNAUTHORIZED,
                "That account is no longer available.",
            ));
        };
        if user.encrypted_password.is_empty()
            || !verify_password(password, &user.encrypted_password)
        {
            return Err(AuthError::field(
                Status::UNPROCESSABLE_ENTITY,
                "Check the form.",
                "current_password",
                "is not valid",
            ));
        }
        let email = AuthUser::normalize_email(email);
        if !AuthUser::valid_email(&email) {
            return Err(AuthError::field(
                Status::UNPROCESSABLE_ENTITY,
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
            .await?
            .is_some_and(|other| other.id != user.id)
        {
            return Err(AuthError::field(
                Status::UNPROCESSABLE_ENTITY,
                "Check the form.",
                "email",
                "has already been taken",
            ));
        }
        user.email = email;
        let mut columns = vec!["email"];
        if self.inner.config.confirmable {
            user.confirmed_at.clear();
            columns.push("confirmed_at");
        }
        user.update_columns(&self.inner.db, &columns)
            .await
            .map_err(AuthError::from_iron)?;
        self.revoke_tokens_after_email_change(user_id).await?;
        if self.inner.config.confirmable {
            self.issue_confirmation(&user).await?;
        }
        self.public_user(&user).await
    }

    /// Change the password. The current password is required unless the
    /// account has no password yet, which is true for an account first created
    /// through Google. Every other session and remember token is revoked.
    pub async fn change_password(
        &self,
        user_id: i64,
        current: &str,
        password: &str,
        confirmation: &str,
    ) -> crate::auth::AuthResult<()> {
        let Some(mut user) = self.find_by_id(user_id).await? else {
            return Err(AuthError::new(
                Status::UNAUTHORIZED,
                "That account is no longer available.",
            ));
        };
        if !user.encrypted_password.is_empty()
            && !verify_password(current, &user.encrypted_password)
        {
            return Err(AuthError::field(
                Status::UNPROCESSABLE_ENTITY,
                "Check the form.",
                "current_password",
                "is not valid",
            ));
        }
        validate_password(&self.inner.config, password, confirmation)?;
        user.encrypted_password = hash_password(password)?;
        user.session_version += 1;
        user.failed_attempts = 0;
        user.locked_at.clear();
        user.update_columns(
            &self.inner.db,
            &[
                "encrypted_password",
                "session_version",
                "failed_attempts",
                "locked_at",
            ],
        )
        .await
        .map_err(AuthError::from_iron)?;
        self.revoke_remember_tokens(user_id).await?;
        Ok(())
    }

    /// Remove the Google subject from an account that has a password. An
    /// account created through Google must set a password first, so it cannot
    /// be left without a way to sign in.
    pub async fn disconnect_google(&self, user_id: i64) -> crate::auth::AuthResult<()> {
        let Some(mut user) = self.find_by_id(user_id).await? else {
            return Err(AuthError::new(
                Status::UNAUTHORIZED,
                "That account is no longer available.",
            ));
        };
        if user.oauth_provider != "google" || user.oauth_subject.is_none() {
            return Err(AuthError::new(
                Status::CONFLICT,
                "Google is not connected to this account.",
            ));
        }
        if user.encrypted_password.is_empty() {
            return Err(AuthError::new(
                Status::CONFLICT,
                "Set a password before you disconnect Google.",
            ));
        }
        user.oauth_provider.clear();
        user.oauth_subject = None;
        user.update_columns(&self.inner.db, &["oauth_provider", "oauth_subject"])
            .await
            .map_err(AuthError::from_iron)?;
        Ok(())
    }
}
