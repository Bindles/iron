//! Optional Google one-click sign-in.
//!
//! This module is compiled only with the `oauth` feature. Email/password auth
//! stays the default and has no dependency on it. The browser flow is OAuth
//! 2.0 authorization code with PKCE; the server keeps the state and verifier in
//! the same server-side session as the rest of auth.

use std::fmt;
use std::time::Duration;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::auth::error::AuthError;
use crate::auth::service::{Auth, AuthResult, SignIn};
use crate::auth::user::{AuthUser, PublicUser};
use crate::http::Status;
use crate::orm::Model;
use crate::session::Session;
use crate::time;

const STATE_KEY: &str = "auth.oauth_state";
const VERIFIER_KEY: &str = "auth.oauth_verifier";
const GOOGLE_AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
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
#[async_trait::async_trait]
pub trait GoogleApi: Send + Sync {
    /// Exchange an authorization code and return the OIDC profile.
    async fn profile(&self, code: &str, verifier: &str) -> AuthResult<GoogleProfile>;
}

pub(crate) struct GoogleHttp {
    config: GoogleOAuth,
    client: reqwest::Client,
}

impl GoogleHttp {
    pub(crate) fn new(config: GoogleOAuth) -> Self {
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

#[async_trait::async_trait]
impl GoogleApi for GoogleHttp {
    async fn profile(&self, code: &str, verifier: &str) -> AuthResult<GoogleProfile> {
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

impl Auth {
    /// The URL that starts Google's consent page. Stores state and the PKCE
    /// verifier in the server-side session.
    pub async fn google_authorize_url(&self, session: &mut Session) -> AuthResult<String> {
        let Some(google) = self.inner.config.google.as_ref() else {
            return Err(AuthError::new(
                Status::NOT_FOUND,
                "Google sign-in is not configured.",
            ));
        };
        let state = random_value();
        let verifier = random_value();
        session.set(STATE_KEY, &state);
        session.set(VERIFIER_KEY, &verifier);
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        Ok(format!(
            "{GOOGLE_AUTH_URL}?response_type=code&client_id={}&redirect_uri={}&scope={}&state={}&code_challenge={}&code_challenge_method=S256&access_type=online&prompt=select_account",
            encode(&google.client_id),
            encode(&google.redirect_url),
            encode("openid email profile"),
            encode(&state),
            encode(&challenge),
        ))
    }

    /// Finish the Google flow. A TOTP-enabled account gets a pending
    /// second-factor challenge instead of a session.
    pub async fn google_sign_in(
        &self,
        code: &str,
        state: &str,
        ip: Option<&str>,
        session: &mut Session,
    ) -> AuthResult<SignIn> {
        let Some(google) = self.inner.google.as_ref() else {
            return Err(AuthError::new(
                Status::NOT_FOUND,
                "Google sign-in is not configured.",
            ));
        };
        let expected = session.get(STATE_KEY).unwrap_or_default().to_string();
        let verifier = session.get(VERIFIER_KEY).unwrap_or_default().to_string();
        session.remove(STATE_KEY);
        session.remove(VERIFIER_KEY);
        if expected.is_empty()
            || verifier.is_empty()
            || !super::http::constant_time_eq(expected.as_bytes(), state.as_bytes())
        {
            return Err(AuthError::new(
                Status::UNAUTHORIZED,
                "That Google sign-in link is invalid or expired.",
            ));
        }
        let profile = google.profile(code, &verifier).await?;
        if !profile.email_verified || profile.email.trim().is_empty() || profile.subject.is_empty()
        {
            return Err(AuthError::new(
                Status::UNAUTHORIZED,
                "Google did not return a verified email address.",
            ));
        }
        let email = AuthUser::normalize_email(&profile.email);
        if !AuthUser::valid_email(&email) {
            return Err(AuthError::new(
                Status::UNAUTHORIZED,
                "Google returned an unusable email address.",
            ));
        }
        // The provider subject is the stable identity. Look it up first so a
        // changed Google address signs into the same local account instead of
        // creating a second one.
        //
        // Email fallback is deliberately narrow. A signed-in user may connect
        // Google to the account they already control when the addresses match;
        // an anonymous callback must never adopt a pre-existing password
        // account just because Google controls the same address. Otherwise an
        // attacker could register a victim's address first and inherit the
        // account when the victim later clicks Google.
        let current = self.current_user(session).await?;
        let mut user = if let Some(user) = self.find_by_oauth_subject(&profile.subject).await? {
            if let Some(current) = current.as_ref() {
                if Some(current.id) != user.id {
                    return Err(AuthError::new(
                        Status::CONFLICT,
                        "This Google account is already linked to another account. Sign out first.",
                    ));
                }
            }
            if user.locked() && !super::service::lock_expired(&user, self.inner.config.unlock_in) {
                return Err(AuthError::locked());
            }
            user
        } else if let Some(current) = current.as_ref() {
            if current.email != email {
                return Err(AuthError::new(
                    Status::CONFLICT,
                    "Connect Google from an account whose email matches the Google address.",
                ));
            }
            let user = self.find_by_id(current.id).await?.ok_or_else(|| {
                AuthError::new(Status::UNAUTHORIZED, "That account is no longer available.")
            })?;
            if user.oauth_subject.as_deref().is_some_and(|subject| {
                user.oauth_provider != "google" || subject != profile.subject
            }) {
                return Err(AuthError::new(
                    Status::UNAUTHORIZED,
                    "This account is already linked to a different Google account.",
                ));
            }
            if user.locked() && !super::service::lock_expired(&user, self.inner.config.unlock_in) {
                return Err(AuthError::locked());
            }
            user
        } else {
            match self.find_by_email(&email).await? {
                Some(_) => {
                    return Err(AuthError::new(
                        Status::CONFLICT,
                        "An account with this email already exists. Sign in with your password, or reset it if you do not know it, then connect Google from that account.",
                    ));
                }
                None => AuthUser {
                    email: email.clone(),
                    // No local password yet. The account page can set one
                    // without an old password before Google is disconnected.
                    encrypted_password: String::new(),
                    confirmed_at: time::now().to_db(),
                    ..AuthUser::default()
                },
            }
        };
        if let Some(current) = current.as_ref() {
            if Some(current.id) != user.id {
                return Err(AuthError::new(
                    Status::CONFLICT,
                    "This Google account belongs to a different local account. Sign out first.",
                ));
            }
        }
        // A verified Google address is the same proof a confirmation link
        // gives, so do not leave the account unconfirmed.
        if !user.confirmed() {
            user.confirmed_at = time::now().to_db();
        }
        let email_changed = user.email != email;
        if email_changed {
            if self
                .find_by_email(&email)
                .await?
                .is_some_and(|other| other.id != user.id)
            {
                return Err(AuthError::new(
                    Status::CONFLICT,
                    "That Google email is already used by another account.",
                ));
            }
            user.email = email.clone();
        }
        user.oauth_provider = "google".to_string();
        user.oauth_subject = Some(profile.subject.clone());
        self.ensure_current_credentials(&user).await?;
        let is_new = user.id.is_none();
        let save_result = if is_new {
            user.save(&self.inner.db).await
        } else {
            user.update_columns(
                &self.inner.db,
                &["email", "oauth_provider", "oauth_subject", "confirmed_at"],
            )
            .await
        };
        if let Err(error) = save_result {
            // Two first-time callbacks can both miss the subject and email
            // lookup. The unique subject index picks one winner; the loser
            // signs into that winner instead of returning a 500.
            if is_new {
                if let Some(existing) = self.find_by_oauth_subject(&profile.subject).await? {
                    return self.finish_sign_in(existing, false, ip, session).await;
                }
            }
            if let Some(other) = self.find_by_email(&email).await? {
                if other.id != user.id {
                    return Err(AuthError::new(
                        Status::CONFLICT,
                        "That email is already used by another account.",
                    ));
                }
            }
            if let Some(existing) = self.find_by_oauth_subject(&profile.subject).await? {
                if existing.id != user.id {
                    return Err(AuthError::new(
                        Status::CONFLICT,
                        "This Google account is already linked to another account.",
                    ));
                }
            }
            return Err(AuthError::from_iron(error));
        }
        if email_changed {
            self.revoke_tokens_after_email_change(user.id.unwrap_or_default())
                .await?;
        }
        self.finish_sign_in(user, false, ip, session).await
    }

    /// The compatibility wrapper that returns the account view. Use
    /// [`Auth::google_sign_in`] when a pending TOTP challenge matters.
    pub async fn google_callback(
        &self,
        code: &str,
        state: &str,
        ip: Option<&str>,
        session: &mut Session,
    ) -> AuthResult<PublicUser> {
        self.google_sign_in(code, state, ip, session)
            .await
            .map(|sign_in| sign_in.user)
    }
}

fn random_value() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

fn encode(value: &str) -> String {
    utf8_percent_encode(value, NON_ALPHANUMERIC).to_string()
}
