//! Optional Google one-click sign-in types.
//!
//! The neutral core owns the browser flow. This module keeps the public
//! provider types and the default Google HTTP exchange that iron injects.

use std::fmt;
use std::time::Duration;

use async_trait::async_trait;

use crate::auth::error::AuthError;
use crate::http::Status;

const GOOGLE_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const GOOGLE_USERINFO_URL: &str = "https://openidconnect.googleapis.com/v1/userinfo";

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

/// The exchange seam. The default implementation calls Google over HTTPS;
/// tests and applications with a custom HTTP stack can provide their own.
#[async_trait]
pub trait GoogleApi: Send + Sync {
    /// Exchange an authorization code and return the OIDC profile.
    async fn profile(&self, code: &str, verifier: &str) -> Result<GoogleProfile, AuthError>;
}

/// Every callback a test built an HTTP provider with. The default-provider
/// test uses it to prove the config was normalized before the provider was
/// made.
#[cfg(test)]
static BUILT_REDIRECTS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

#[cfg(test)]
pub(crate) fn built_redirects() -> Vec<String> {
    BUILT_REDIRECTS
        .lock()
        .map(|urls| urls.clone())
        .unwrap_or_default()
}

pub(crate) struct GoogleHttp {
    config: GoogleOAuth,
    client: reqwest::Client,
}

impl GoogleHttp {
    pub(crate) fn new(config: GoogleOAuth) -> Self {
        #[cfg(test)]
        if let Ok(mut urls) = BUILT_REDIRECTS.lock() {
            urls.push(config.redirect_url.clone());
        }
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap_or_default();
        GoogleHttp { config, client }
    }

    fn failed() -> AuthError {
        AuthError::new(Status::UNAUTHORIZED, "Google sign-in failed.")
    }
}

#[async_trait]
impl GoogleApi for GoogleHttp {
    async fn profile(&self, code: &str, verifier: &str) -> Result<GoogleProfile, AuthError> {
        let response = self
            .client
            .post(GOOGLE_TOKEN_URL)
            .form(&[
                ("code", code),
                ("client_id", self.config.client_id.as_str()),
                ("client_secret", self.config.client_secret.as_str()),
                ("redirect_uri", self.config.redirect_url.as_str()),
                ("grant_type", "authorization_code"),
                ("code_verifier", verifier),
            ])
            .send()
            .await
            .map_err(AuthError::internal)?;
        if !response.status().is_success() {
            return Err(Self::failed());
        }
        let token: serde_json::Value = response.json().await.map_err(AuthError::internal)?;
        let Some(access_token) = token["access_token"].as_str() else {
            return Err(Self::failed());
        };
        let response = self
            .client
            .get(GOOGLE_USERINFO_URL)
            .bearer_auth(access_token)
            .send()
            .await
            .map_err(AuthError::internal)?;
        if !response.status().is_success() {
            return Err(Self::failed());
        }
        let profile: serde_json::Value = response.json().await.map_err(AuthError::internal)?;
        Ok(GoogleProfile {
            subject: profile["sub"].as_str().unwrap_or_default().to_string(),
            email: profile["email"].as_str().unwrap_or_default().to_string(),
            email_verified: profile["email_verified"].as_bool().unwrap_or(false),
        })
    }
}
