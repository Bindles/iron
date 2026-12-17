//! Optional Google one-click sign-in types.
//!
//! The neutral core owns the browser flow. This module keeps the public
//! provider types and the default Google HTTP exchange that iron injects.

use std::fmt;
use std::time::Duration;

use async_trait::async_trait;

use crate::auth::error::AuthError;
use crate::http::Status;
use iron_auth_core::AuthError as CoreAuthError;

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

/// Generic OAuth 2.0 credentials, re-exported from the neutral core.
pub use iron_auth_core::{OAuthApi, OAuthClient, OAuthProfile, OAuthProvider};
/// Compatibility alias for GitHub credentials.
pub type GitHubOAuth = OAuthClient;
/// Compatibility alias for Microsoft credentials.
pub type MicrosoftOAuth = OAuthClient;

const GITHUB_TOKEN_URL: &str = "https://github.com/login/oauth/access_token";
const GITHUB_USER_URL: &str = "https://api.github.com/user";
const GITHUB_EMAILS_URL: &str = "https://api.github.com/user/emails";
const MICROSOFT_TOKEN_URL: &str = "https://login.microsoftonline.com/common/oauth2/v2.0/token";
const MICROSOFT_USERINFO_URL: &str = "https://graph.microsoft.com/oidc/userinfo";

pub(crate) struct OAuthHttp {
    provider: OAuthProvider,
    client_id: String,
    client_secret: String,
    redirect_url: String,
    client: reqwest::Client,
}

impl OAuthHttp {
    pub(crate) fn new(provider: OAuthProvider, client: OAuthClient) -> Self {
        let client_http = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap_or_default();
        OAuthHttp {
            provider,
            client_id: client.client_id,
            client_secret: client.client_secret,
            redirect_url: client.redirect_url,
            client: client_http,
        }
    }

    fn failed(&self) -> CoreAuthError {
        CoreAuthError::new(
            axum::http::StatusCode::UNAUTHORIZED,
            format!("{} sign-in failed.", self.provider.display_name()),
        )
    }

    fn internal(_error: reqwest::Error) -> CoreAuthError {
        CoreAuthError::new(
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            "Authentication is temporarily unavailable.",
        )
    }

    async fn token(&self, code: &str, verifier: &str) -> Result<String, CoreAuthError> {
        let token_url = match self.provider {
            OAuthProvider::Google => GOOGLE_TOKEN_URL,
            OAuthProvider::GitHub => GITHUB_TOKEN_URL,
            OAuthProvider::Microsoft => MICROSOFT_TOKEN_URL,
        };
        let mut request = self.client.post(token_url).form(&[
            ("code", code),
            ("client_id", self.client_id.as_str()),
            ("client_secret", self.client_secret.as_str()),
            ("redirect_uri", self.redirect_url.as_str()),
            ("grant_type", "authorization_code"),
            ("code_verifier", verifier),
        ]);
        if self.provider == OAuthProvider::GitHub {
            request = request.header("Accept", "application/json");
        }
        let response = request.send().await.map_err(Self::internal)?;
        if !response.status().is_success() {
            return Err(self.failed());
        }
        let token: serde_json::Value = response.json().await.map_err(Self::internal)?;
        token["access_token"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| self.failed())
    }

    async fn google_profile(&self, access_token: &str) -> Result<OAuthProfile, CoreAuthError> {
        let response = self
            .client
            .get(GOOGLE_USERINFO_URL)
            .bearer_auth(access_token)
            .send()
            .await
            .map_err(Self::internal)?;
        if !response.status().is_success() {
            return Err(self.failed());
        }
        let profile: serde_json::Value = response.json().await.map_err(Self::internal)?;
        Ok(OAuthProfile {
            subject: profile["sub"].as_str().unwrap_or_default().to_string(),
            email: profile["email"].as_str().unwrap_or_default().to_string(),
            email_verified: profile["email_verified"].as_bool().unwrap_or(false),
        })
    }

    async fn github_profile(&self, access_token: &str) -> Result<OAuthProfile, CoreAuthError> {
        let response = self
            .client
            .get(GITHUB_USER_URL)
            .header("Accept", "application/vnd.github+json")
            .header("User-Agent", "iron-auth")
            .bearer_auth(access_token)
            .send()
            .await
            .map_err(Self::internal)?;
        if !response.status().is_success() {
            return Err(self.failed());
        }
        let user: serde_json::Value = response.json().await.map_err(Self::internal)?;
        let subject = user["id"]
            .as_i64()
            .map(|id| id.to_string())
            .or_else(|| user["id"].as_str().map(str::to_string))
            .unwrap_or_default();
        let fallback_email = user["email"].as_str().unwrap_or_default().to_string();
        let mut email = String::new();
        let mut verified = false;
        if let Ok(response) = self
            .client
            .get(GITHUB_EMAILS_URL)
            .header("Accept", "application/vnd.github+json")
            .header("User-Agent", "iron-auth")
            .bearer_auth(access_token)
            .send()
            .await
        {
            if response.status().is_success() {
                if let Ok(emails) = response.json::<serde_json::Value>().await {
                    if let Some(list) = emails.as_array() {
                        let chosen = list
                            .iter()
                            .find(|item| {
                                item["primary"].as_bool() == Some(true)
                                    && item["verified"].as_bool() == Some(true)
                            })
                            .or_else(|| {
                                list.iter()
                                    .find(|item| item["verified"].as_bool() == Some(true))
                            });
                        if let Some(chosen) = chosen {
                            email = chosen["email"].as_str().unwrap_or_default().to_string();
                            verified = true;
                        }
                    }
                }
            }
        }
        if email.is_empty() {
            email = fallback_email;
        }
        Ok(OAuthProfile {
            subject,
            email,
            email_verified: verified,
        })
    }

    async fn microsoft_profile(&self, access_token: &str) -> Result<OAuthProfile, CoreAuthError> {
        let response = self
            .client
            .get(MICROSOFT_USERINFO_URL)
            .bearer_auth(access_token)
            .send()
            .await
            .map_err(Self::internal)?;
        if !response.status().is_success() {
            return Err(self.failed());
        }
        let profile: serde_json::Value = response.json().await.map_err(Self::internal)?;
        Ok(microsoft_profile_from_json(&profile))
    }
}

fn microsoft_profile_from_json(profile: &serde_json::Value) -> OAuthProfile {
    let subject = profile["sub"]
        .as_str()
        .or_else(|| profile["id"].as_str())
        .unwrap_or_default()
        .to_string();
    let email = profile["email"]
        .as_str()
        .or_else(|| profile["preferred_username"].as_str())
        .unwrap_or_default()
        .to_string();
    let verified = profile["email_verified"].as_bool().unwrap_or(false) && !email.is_empty();
    OAuthProfile {
        subject,
        email,
        email_verified: verified,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn microsoft_requires_an_explicit_verified_email() {
        let verified = microsoft_profile_from_json(&serde_json::json!({
            "sub": "ms-1",
            "email": "ada@example.com",
            "email_verified": true
        }));
        assert!(verified.email_verified);
        assert_eq!(verified.email, "ada@example.com");

        let missing_claim = microsoft_profile_from_json(&serde_json::json!({
            "sub": "ms-1",
            "preferred_username": "ada@example.com"
        }));
        assert!(!missing_claim.email_verified);

        let explicit_false = microsoft_profile_from_json(&serde_json::json!({
            "sub": "ms-1",
            "email": "ada@example.com",
            "email_verified": false
        }));
        assert!(!explicit_false.email_verified);
    }
}

#[async_trait]
impl OAuthApi for OAuthHttp {
    async fn profile(&self, code: &str, verifier: &str) -> Result<OAuthProfile, CoreAuthError> {
        let access_token = self.token(code, verifier).await?;
        match self.provider {
            OAuthProvider::Google => self.google_profile(&access_token).await,
            OAuthProvider::GitHub => self.github_profile(&access_token).await,
            OAuthProvider::Microsoft => self.microsoft_profile(&access_token).await,
        }
    }
}
