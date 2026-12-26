//! Provider-neutral one-click OAuth types for the neutral core.
//!
//! The browser flow is OAuth 2.0 authorization code with PKCE. The core owns
//! the state, verifier, account linking and conflict rules. The host supplies
//! the code exchange through [`OAuthApi`] (or the legacy Google-only
//! [`GoogleApi`]); the core has no HTTP client.

use std::fmt;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::AuthError;

/// The built-in OAuth providers.
///
/// The provider id is the stable lowercase name used in config, routes and the
/// `oauth_provider` column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OAuthProvider {
    /// Google OAuth 2.0 / OpenID Connect.
    Google,
    /// GitHub OAuth 2.0.
    GitHub,
    /// Microsoft identity platform (OAuth 2.0 / OpenID Connect).
    Microsoft,
}

impl OAuthProvider {
    /// Every built-in provider in stable order.
    pub const ALL: [OAuthProvider; 3] = [
        OAuthProvider::Google,
        OAuthProvider::GitHub,
        OAuthProvider::Microsoft,
    ];

    /// The stable lowercase provider id.
    pub const fn as_str(self) -> &'static str {
        match self {
            OAuthProvider::Google => "google",
            OAuthProvider::GitHub => "github",
            OAuthProvider::Microsoft => "microsoft",
        }
    }

    /// The human-readable name used in pages and errors.
    pub const fn display_name(self) -> &'static str {
        match self {
            OAuthProvider::Google => "Google",
            OAuthProvider::GitHub => "GitHub",
            OAuthProvider::Microsoft => "Microsoft",
        }
    }

    /// Parse a provider id. Matching is case-insensitive for config and URLs.
    pub fn parse(name: &str) -> Option<OAuthProvider> {
        match name.trim().to_ascii_lowercase().as_str() {
            "google" => Some(OAuthProvider::Google),
            "github" => Some(OAuthProvider::GitHub),
            "microsoft" => Some(OAuthProvider::Microsoft),
            _ => None,
        }
    }

    /// The provider's authorization endpoint.
    pub const fn authorize_url(self) -> &'static str {
        match self {
            OAuthProvider::Google => "https://accounts.google.com/o/oauth2/v2/auth",
            OAuthProvider::GitHub => "https://github.com/login/oauth/authorize",
            OAuthProvider::Microsoft => {
                "https://login.microsoftonline.com/common/oauth2/v2.0/authorize"
            }
        }
    }

    /// The scopes requested for sign-in.
    pub const fn scopes(self) -> &'static str {
        match self {
            OAuthProvider::Google | OAuthProvider::Microsoft => "openid email profile",
            OAuthProvider::GitHub => "read:user user:email",
        }
    }

    /// Provider-specific query parameters appended after the common PKCE set.
    pub const fn extra_query(self) -> &'static str {
        match self {
            OAuthProvider::Google => "&access_type=online&prompt=select_account",
            OAuthProvider::GitHub => "",
            OAuthProvider::Microsoft => "&response_mode=query",
        }
    }

    /// The sign-in method recorded in the session and audit log.
    pub const fn authentication_method(self) -> &'static str {
        match self {
            OAuthProvider::Google => "google",
            OAuthProvider::GitHub | OAuthProvider::Microsoft => "oauth",
        }
    }
}

/// Generic OAuth 2.0 credentials for GitHub or Microsoft.
///
/// `client_secret` is never included in `Debug`. Google keeps [`GoogleOAuth`]
/// for compatibility; both normalize to the same flow.
#[derive(Clone, PartialEq, Eq)]
pub struct OAuthClient {
    /// The OAuth 2.0 client id.
    pub client_id: String,
    /// The OAuth 2.0 client secret. Never log this value.
    pub client_secret: String,
    /// The absolute callback URL registered with the provider.
    pub redirect_url: String,
}

impl OAuthClient {
    /// Credentials for one OAuth web client.
    pub fn new(client_id: impl Into<String>, client_secret: impl Into<String>) -> Self {
        OAuthClient {
            client_id: client_id.into(),
            client_secret: client_secret.into(),
            redirect_url: String::new(),
        }
    }

    /// Set the absolute callback URL. When omitted, auth derives
    /// `<base_url><path_prefix>/oauth/<provider>/callback`.
    pub fn redirect(mut self, url: impl Into<String>) -> Self {
        self.redirect_url = url.into();
        self
    }
}

impl fmt::Debug for OAuthClient {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("OAuthClient")
            .field("client_id", &self.client_id)
            .field("client_secret", &"[redacted]")
            .field("redirect_url", &self.redirect_url)
            .finish()
    }
}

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

/// The verified profile an OAuth provider returns after the code exchange.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuthProfile {
    /// The provider's stable subject id.
    pub subject: String,
    /// The verified email address.
    pub email: String,
    /// Whether the provider says the email is verified.
    pub email_verified: bool,
}

/// A Google profile. Kept as an alias for compatibility with earlier code.
pub type GoogleProfile = OAuthProfile;

/// The provider-neutral exchange seam.
///
/// Implementations are registered per provider with
/// [`Auth::with_oauth_provider`](crate::Auth::with_oauth_provider). Tests and
/// applications supply their own implementation; the facade builds the default
/// HTTP implementation for configured providers.
#[async_trait]
pub trait OAuthApi: Send + Sync {
    /// Exchange an authorization code and return the provider profile.
    async fn profile(&self, code: &str, verifier: &str) -> Result<OAuthProfile, AuthError>;
}

/// The exchange seam for the legacy Google-only constructor.
///
/// Tests and applications supply their own implementation. New code can use
/// [`OAuthApi`] for any provider.
#[async_trait]
pub trait GoogleApi: Send + Sync {
    /// Exchange an authorization code and return the OIDC profile.
    async fn profile(&self, code: &str, verifier: &str) -> Result<GoogleProfile, AuthError>;
}
