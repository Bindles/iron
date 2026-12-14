//! Test helpers for applications and integration tests.
//!
//! Enable the `testing` feature to use them. They build on the public service
//! API only: no check is skipped, no store is reached around, and no password
//! or raw token is logged. The helpers exist so a test can reach a signed-in
//! session without a browser and without hand-rolling the mail and session
//! steps each time.
//!
//! ```rust,ignore
//! use iron_auth_core::testing::TestApp;
//!
//! let app = TestApp::confirmable().unwrap();
//! let user = app.register_confirmed("ada@example.com", "correct horse battery staple").await.unwrap();
//! let (auth, mut session, signed_in) = app.signed_in("ada@example.com", "correct horse battery staple").await.unwrap();
//! assert_eq!(signed_in.id, user.id);
//! ```

use std::sync::Arc;

use crate::{
    Auth, AuthConfig, AuthError, AuthResult, CookieConfig, MemoryMailer, MemorySession,
    MemoryStore, PublicUser,
};

/// An auth service with an in-memory store and a recording mailer.
///
/// Every message the service sends is kept by [`TestApp::mailer`]. The service
/// is the normal one; the only difference from an application is that the
/// store is in memory and the transport is a mailbox.
pub struct TestApp {
    /// The service under test.
    pub auth: Auth,
    /// Every message the service sent, in delivery order.
    pub mailer: MemoryMailer,
}

impl TestApp {
    /// Build a service with the given configuration.
    pub fn new(config: AuthConfig) -> AuthResult<TestApp> {
        let mailer = MemoryMailer::new();
        let auth = Auth::new_with_mailer(
            Arc::new(MemoryStore::new()),
            config,
            CookieConfig::default(),
            Arc::new(mailer.clone()),
        )?;
        Ok(TestApp { auth, mailer })
    }

    /// Build a service that requires email confirmation.
    ///
    /// The default profile signs a new account in immediately. This profile
    /// sends the confirmation mail, so [`TestApp::register_confirmed`] and
    /// [`last_link_token`] have something to work with.
    pub fn confirmable() -> AuthResult<TestApp> {
        TestApp::new(AuthConfig {
            confirmable: true,
            ..AuthConfig::default()
        })
    }

    /// Register an account and confirm its address.
    ///
    /// With a confirmable profile the confirmation mail is delivered before
    /// this returns, and the helper spends the link. With the default profile
    /// registration is already confirmed, so the mail step is skipped.
    pub async fn register_confirmed(&self, email: &str, password: &str) -> AuthResult<PublicUser> {
        let user = self.auth.register(email, password, password).await?;
        if user.confirmed {
            return Ok(user);
        }
        let token = self.last_link_token("confirmation").ok_or_else(|| {
            AuthError::new(
                http::StatusCode::INTERNAL_SERVER_ERROR,
                "the confirmation mail did not arrive",
            )
        })?;
        self.auth.confirm(&token).await
    }

    /// Sign in an account that has no second factor.
    ///
    /// Returns the service, the signed-in session and the account. An account
    /// with TOTP on is refused here rather than quietly put past the factor:
    /// call [`TestApp::password_step`] and then [`TestApp::finish_totp`].
    pub async fn signed_in(
        &self,
        email: &str,
        password: &str,
    ) -> AuthResult<(Auth, MemorySession, PublicUser)> {
        let mut session = MemorySession::new();
        let sign_in = self
            .auth
            .sign_in(email, password, false, None, &mut session)
            .await?;
        if sign_in.totp_required {
            return Err(AuthError::new(
                http::StatusCode::CONFLICT,
                "this account needs a TOTP code; use password_step and finish_totp",
            ));
        }
        Ok((self.auth.clone(), session, sign_in.user))
    }

    /// Complete the password step of a TOTP-protected sign-in.
    ///
    /// The returned session holds the challenge; it is not signed in yet.
    pub async fn password_step(
        &self,
        email: &str,
        password: &str,
    ) -> AuthResult<(MemorySession, PublicUser)> {
        let mut session = MemorySession::new();
        let sign_in = self
            .auth
            .sign_in(email, password, false, None, &mut session)
            .await?;
        Ok((session, sign_in.user))
    }

    /// Finish a TOTP challenge with an authenticator or recovery code.
    pub async fn finish_totp(
        &self,
        session: &mut MemorySession,
        code: &str,
    ) -> AuthResult<PublicUser> {
        let sign_in = self.auth.sign_in_totp(code, None, session).await?;
        Ok(sign_in.user)
    }

    /// The most recent message, if any.
    pub fn last_mail(&self) -> Option<crate::Email> {
        last_mail(&self.mailer)
    }

    /// The most recent one-time token for a flow, such as `reset_password`.
    pub fn last_link_token(&self, purpose: &str) -> Option<String> {
        last_link_token(&self.mailer, purpose)
    }
}

/// The most recent message from a recording mailer.
///
/// The body is a secret: it holds the action link and the token. Print the
/// subject, purpose or recipient when a test fails, never the body.
pub fn last_mail(mailer: &MemoryMailer) -> Option<crate::Email> {
    mailer.last()
}

/// The one-time token from the most recent message for a flow.
///
/// `purpose` is the `purpose` field of the delivered [`Email`](crate::Email):
/// `reset_password`, `confirmation`, `unlock` or `magic_link`. Returns `None`
/// when no message for that flow arrived or its body has no `token=` link.
pub fn last_link_token(mailer: &MemoryMailer, purpose: &str) -> Option<String> {
    let message = mailer.last_for(purpose)?;
    let (_, rest) = message.body.rsplit_once("token=")?;
    rest.split(|character: char| {
        character.is_whitespace()
            || character == '&'
            || character == '"'
            || character == '\''
            || character == '<'
            || character == '>'
    })
    .next()
    .filter(|token| !token.is_empty())
    .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::totp_code;
    use std::time::{SystemTime, UNIX_EPOCH};

    const PASSWORD: &str = "correct horse battery staple";

    fn now() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
    }

    #[tokio::test]
    async fn a_confirmed_user_can_sign_in() {
        let app = TestApp::confirmable().unwrap();
        let user = app
            .register_confirmed("ada@example.com", PASSWORD)
            .await
            .unwrap();
        assert!(user.confirmed);

        let (auth, mut session, signed_in) =
            app.signed_in("ada@example.com", PASSWORD).await.unwrap();
        assert_eq!(signed_in.id, user.id);
        let current = auth.current_user(&mut session).await.unwrap().unwrap();
        assert_eq!(current.email, "ada@example.com");
    }

    #[tokio::test]
    async fn the_token_helper_returns_a_working_reset_token() {
        let app = TestApp::confirmable().unwrap();
        app.register_confirmed("ada@example.com", PASSWORD)
            .await
            .unwrap();

        app.auth
            .request_password_reset("ada@example.com")
            .await
            .unwrap();
        let token = last_link_token(&app.mailer, "reset_password").unwrap();
        assert_eq!(app.last_mail().unwrap().purpose, "reset_password");

        let mut session = MemorySession::new();
        app.auth
            .reset_password(
                &token,
                "a different correct horse",
                "a different correct horse",
                &mut session,
            )
            .await
            .unwrap();
        app.signed_in("ada@example.com", "a different correct horse")
            .await
            .unwrap();

        let replay = app
            .auth
            .reset_password(&token, PASSWORD, PASSWORD, &mut session)
            .await;
        assert!(replay.is_err(), "the link is one-use");
    }

    #[tokio::test]
    async fn a_totp_account_is_not_signed_in_by_the_helper() {
        let app = TestApp::confirmable().unwrap();
        let user = app
            .register_confirmed("ada@example.com", PASSWORD)
            .await
            .unwrap();
        let (secret, _uri) = app.auth.begin_totp(user.id).await.unwrap();
        let code = totp_code(&secret, now()).unwrap();
        app.auth.confirm_totp(user.id, &code).await.unwrap();

        let error = app
            .signed_in("ada@example.com", PASSWORD)
            .await
            .unwrap_err();
        assert_eq!(error.status().as_u16(), 409);

        let (mut session, _) = app
            .password_step("ada@example.com", PASSWORD)
            .await
            .unwrap();
        assert!(
            app.auth.current_user(&session).await.unwrap().is_none(),
            "the password step alone starts no session"
        );
        let signed_in = app
            .finish_totp(&mut session, &totp_code(&secret, now()).unwrap())
            .await
            .unwrap();
        assert_eq!(signed_in.id, user.id);
    }

    #[tokio::test]
    async fn a_missing_mail_returns_no_token() {
        let app = TestApp::confirmable().unwrap();
        assert!(app.last_mail().is_none());
        assert!(app.last_link_token("confirmation").is_none());
    }
}
