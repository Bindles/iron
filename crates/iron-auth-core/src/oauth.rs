//! One-click provider types for the neutral core.
//!
//! The browser flow is OAuth 2.0 authorization code with PKCE. The core owns
//! the state, verifier, account linking and conflict rules. The host supplies
//! the code exchange through [`GoogleApi`]; the core has no HTTP client.

use std::fmt;

use async_trait::async_trait;

use crate::error::AuthError;

/// Google OAuth credentials. `client_secret` is never included in `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub struct GoogleOAuth {
    /// The OAuth 2.0 web client id from Google Cloud.
    pub client_id: String,
    /// The OAuth 2.0 web client secret from Google Cloud.
    pub client_secret: String,
    /// The absolute callback URL registered in Google Cloud.
    pub redirect_url: String,
}

impl GoogleOAuth {
    /// Credentials for the standard Google web client.
    pub fn new(client_id: impl Into<String>, client_secret: impl Into<String>) -> Self {
        GoogleOAuth {
            client_id: client_id.into(),
            client_secret: client_secret.into(),
            redirect_url: String::new(),
        }
    }

    /// Set the absolute callback URL. When omitted, auth derives
    /// `<base_url><path_prefix>/oauth/google/callback`.
    pub fn redirect(mut self, url: impl Into<String>) -> Self {
        self.redirect_url = url.into();
        self
    }
}

impl fmt::Debug for GoogleOAuth {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("GoogleOAuth")
            .field("client_id", &self.client_id)
            .field("client_secret", &"[redacted]")
            .field("redirect_url", &self.redirect_url)
            .finish()
    }
}

/// The verified profile Google returns after the code exchange.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoogleProfile {
    /// Google's stable subject id.
    pub subject: String,
    /// The verified email address.
    pub email: String,
    /// Whether Google says the email is verified.
    pub email_verified: bool,
}

/// The exchange seam. Tests and applications supply their own implementation.
#[async_trait]
pub trait GoogleApi: Send + Sync {
    /// Exchange an authorization code and return the OIDC profile.
    async fn profile(&self, code: &str, verifier: &str) -> Result<GoogleProfile, AuthError>;
}
