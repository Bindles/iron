//! Google one-click compatibility methods.
//!
//! The provider-neutral flow lives in `provider.rs`; these wrappers preserve
//! the public Google methods that existing applications and tests call.

use crate::model::PublicUser;
use crate::service::{Auth, AuthResult, SignIn};
use crate::session::Session;

impl Auth {
    /// The URL that starts Google's consent page.
    pub async fn google_authorize_url(&self, session: &mut dyn Session) -> AuthResult<String> {
        self.oauth_authorize_url("google", session).await
    }

    /// Finish the Google flow.
    pub async fn google_sign_in(
        &self,
        code: &str,
        state: &str,
        ip: Option<&str>,
        session: &mut dyn Session,
    ) -> AuthResult<SignIn> {
        self.oauth_sign_in("google", code, state, ip, session).await
    }

    /// The account view returned to callers. Use [`Auth::google_sign_in`] when
    /// a pending TOTP challenge matters.
    pub async fn google_callback(
        &self,
        code: &str,
        state: &str,
        ip: Option<&str>,
        session: &mut dyn Session,
    ) -> AuthResult<PublicUser> {
        self.oauth_callback("google", code, state, ip, session)
            .await
    }
}
