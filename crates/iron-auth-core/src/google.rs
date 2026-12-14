//! Google one-click sign-in over the neutral session and store contracts.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use http::StatusCode;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::audit::{AuditResult, AuthAuditEvent};
use crate::error::AuthError;
use crate::model::{AuthUser, PublicUser, UserPatch};
use crate::service::{lock_expired, Auth, AuthResult, SignIn};
use crate::session::Session;

const STATE_KEY: &str = "auth.oauth_state";
const VERIFIER_KEY: &str = "auth.oauth_verifier";
const GOOGLE_AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const GOOGLE_LINK: &str = "auth.google_link";

impl Auth {
    /// The URL that starts Google's consent page. Stores state and the PKCE
    /// verifier in the server-side session.
    pub async fn google_authorize_url(&self, session: &mut dyn Session) -> AuthResult<String> {
        let Some(google) = self.inner.config.google.as_ref() else {
            return Err(AuthError::new(
                StatusCode::NOT_FOUND,
                "Google sign-in is not configured.",
            ));
        };
        let state = random_value();
        let verifier = random_value();
        session
            .set(STATE_KEY, state.clone())
            .await
            .map_err(AuthError::from_session)?;
        session
            .set(VERIFIER_KEY, verifier.clone())
            .await
            .map_err(AuthError::from_session)?;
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
        session: &mut dyn Session,
    ) -> AuthResult<SignIn> {
        let Some(google) = self.inner.google.as_ref() else {
            return Err(AuthError::new(
                StatusCode::NOT_FOUND,
                "Google sign-in is not configured.",
            ));
        };
        let expected = session
            .get(STATE_KEY)
            .await
            .map_err(AuthError::from_session)?
            .unwrap_or_default();
        let verifier = session
            .get(VERIFIER_KEY)
            .await
            .map_err(AuthError::from_session)?
            .unwrap_or_default();
        session
            .remove(STATE_KEY)
            .await
            .map_err(AuthError::from_session)?;
        session
            .remove(VERIFIER_KEY)
            .await
            .map_err(AuthError::from_session)?;
        if expected.is_empty()
            || verifier.is_empty()
            || !crate::totp::constant_time_eq(expected.as_bytes(), state.as_bytes())
        {
            return Err(AuthError::new(
                StatusCode::UNAUTHORIZED,
                "That Google sign-in link is invalid or expired.",
            ));
        }
        // Load the requester before the policy checks so a refusal can name
        // the account it belongs to. The account is reused below.
        let current = self.current_user(session).await?;
        let profile = google.profile(code, &verifier).await?;
        if !profile.email_verified || profile.email.trim().is_empty() || profile.subject.is_empty()
        {
            self.audit_google_event(
                GOOGLE_LINK,
                AuditResult::Failure,
                current.as_ref().map(|user| user.id),
                Some("unverified_email"),
            )
            .await;
            return Err(AuthError::new(
                StatusCode::UNAUTHORIZED,
                "Google did not return a verified email address.",
            ));
        }
        let email = AuthUser::normalize_email(&profile.email);
        if !AuthUser::valid_email(&email) {
            return Err(AuthError::new(
                StatusCode::UNAUTHORIZED,
                "Google returned an unusable email address.",
            ));
        }
        let mut user = if let Some(user) = self
            .inner
            .store
            .find_user_by_oauth_subject(&profile.subject)
            .await
            .map_err(AuthError::from_store)?
            .filter(|user| user.oauth_provider == "google")
        {
            if let Some(current) = current.as_ref() {
                if Some(current.id) != user.id {
                    self.audit_google_event(
                        GOOGLE_LINK,
                        AuditResult::Failure,
                        Some(current.id),
                        Some("subject_linked_elsewhere"),
                    )
                    .await;
                    return Err(AuthError::new(
                        StatusCode::CONFLICT,
                        "This Google account is already linked to another account. Sign out first.",
                    ));
                }
            }
            if user.locked() && !lock_expired(&user, self.inner.config.unlock_in) {
                return Err(AuthError::locked());
            }
            user
        } else if let Some(current) = current.as_ref() {
            if current.email != email {
                self.audit_google_event(
                    GOOGLE_LINK,
                    AuditResult::Failure,
                    Some(current.id),
                    Some("address_mismatch"),
                )
                .await;
                return Err(AuthError::new(
                    StatusCode::CONFLICT,
                    "Connect Google from an account whose email matches the Google address.",
                ));
            }
            let user = self
                .find_by_id(current.id)
                .await
                .map_err(AuthError::from_store)?
                .ok_or_else(|| {
                    AuthError::new(
                        StatusCode::UNAUTHORIZED,
                        "That account is no longer available.",
                    )
                })?;
            if user.oauth_subject.as_deref().is_some_and(|subject| {
                user.oauth_provider != "google" || subject != profile.subject
            }) {
                self.audit_google_event(
                    GOOGLE_LINK,
                    AuditResult::Failure,
                    user.id,
                    Some("already_linked"),
                )
                .await;
                return Err(AuthError::new(
                    StatusCode::UNAUTHORIZED,
                    "This account is already linked to a different Google account.",
                ));
            }
            if user.locked() && !lock_expired(&user, self.inner.config.unlock_in) {
                return Err(AuthError::locked());
            }
            user
        } else {
            match self
                .find_by_email(&email)
                .await
                .map_err(AuthError::from_store)?
            {
                Some(_) => {
                    self.audit_google_event(
                        GOOGLE_LINK,
                        AuditResult::Failure,
                        None,
                        Some("account_exists"),
                    )
                    .await;
                    return Err(AuthError::new(
                        StatusCode::CONFLICT,
                        "An account with this email already exists. Sign in with your password, or reset it if you do not know it, then connect Google from that account.",
                    ));
                }
                None => AuthUser {
                    email: email.clone(),
                    encrypted_password: String::new(),
                    confirmed_at: crate::time::now(),
                    ..AuthUser::default()
                },
            }
        };
        if let Some(current) = current.as_ref() {
            if Some(current.id) != user.id {
                self.audit_google_event(
                    GOOGLE_LINK,
                    AuditResult::Failure,
                    Some(current.id),
                    Some("subject_linked_elsewhere"),
                )
                .await;
                return Err(AuthError::new(
                    StatusCode::CONFLICT,
                    "This Google account belongs to a different local account. Sign out first.",
                ));
            }
        }
        if !user.confirmed() {
            user.confirmed_at = crate::time::now();
        }
        let email_changed = user.email != email;
        if email_changed {
            if self
                .find_by_email(&email)
                .await
                .map_err(AuthError::from_store)?
                .is_some_and(|other| other.id != user.id)
            {
                self.audit_google_event(
                    GOOGLE_LINK,
                    AuditResult::Failure,
                    user.id,
                    Some("email_taken"),
                )
                .await;
                return Err(AuthError::new(
                    StatusCode::CONFLICT,
                    "That Google email is already used by another account.",
                ));
            }
            user.email = email.clone();
        }
        let linked_already = user.oauth_subject.as_deref() == Some(profile.subject.as_str())
            && user.oauth_provider == "google";
        user.oauth_provider = "google".to_string();
        user.oauth_subject = Some(profile.subject.clone());
        self.ensure_current_credentials(&user).await?;
        let is_new = user.id.is_none();
        let result = if is_new {
            self.inner.store.insert_user(user.clone()).await.map(|_| ())
        } else if email_changed {
            let id = user.id.unwrap_or_default();
            match self
                .inner
                .store
                .change_email(
                    id,
                    UserPatch {
                        email: Some(user.email.clone()),
                        confirmed_at: Some(user.confirmed_at.clone()),
                        ..UserPatch::default()
                    },
                )
                .await
            {
                Ok(()) => {
                    self.inner
                        .store
                        .update_user(
                            id,
                            UserPatch {
                                oauth_provider: Some("google".to_string()),
                                oauth_subject: crate::model::Patch::Set(profile.subject.clone()),
                                ..UserPatch::default()
                            },
                        )
                        .await
                }
                Err(error) => Err(error),
            }
        } else {
            self.inner
                .store
                .update_user(
                    user.id.unwrap_or_default(),
                    UserPatch {
                        email: Some(user.email.clone()),
                        confirmed_at: Some(user.confirmed_at.clone()),
                        oauth_provider: Some("google".to_string()),
                        oauth_subject: crate::model::Patch::Set(profile.subject.clone()),
                        ..UserPatch::default()
                    },
                )
                .await
        };
        if let Err(error) = result {
            if is_new {
                if let Some(existing) = self
                    .inner
                    .store
                    .find_user_by_oauth_subject(&profile.subject)
                    .await
                    .map_err(AuthError::from_store)?
                {
                    return self
                        .finish_sign_in_as(
                            existing,
                            crate::decision::AuthenticationMethod::Google,
                            false,
                            ip,
                            session,
                        )
                        .await;
                }
            }
            if let Some(other) = self
                .find_by_email(&email)
                .await
                .map_err(AuthError::from_store)?
            {
                if other.id != user.id {
                    return Err(AuthError::new(
                        StatusCode::CONFLICT,
                        "That email is already used by another account.",
                    ));
                }
            }
            self.audit_google_event(
                GOOGLE_LINK,
                AuditResult::Failure,
                user.id,
                Some("store_error"),
            )
            .await;
            return Err(AuthError::from_store(error));
        }
        if is_new {
            user = self
                .inner
                .store
                .find_user_by_oauth_subject(&profile.subject)
                .await
                .map_err(AuthError::from_store)?
                .ok_or_else(|| AuthError::internal("the new Google account is missing"))?;
        }
        // A returning linked account is a sign-in, not a new link. Record the
        // link only when the subject, provider or address actually changed.
        if !linked_already {
            self.audit_google_event(GOOGLE_LINK, AuditResult::Success, user.id, None)
                .await;
        }
        self.finish_sign_in_as(
            user,
            crate::decision::AuthenticationMethod::Google,
            false,
            ip,
            session,
        )
        .await
    }

    /// Record one Google link event. Metadata is a reason label only: an
    /// address, a subject, a token or a password must never reach the sink.
    pub(crate) async fn audit_google_event(
        &self,
        action: &str,
        result: AuditResult,
        user_id: Option<i64>,
        reason: Option<&str>,
    ) {
        let mut event = AuthAuditEvent::new(action, result);
        if let Some(user_id) = user_id {
            event = event.with_user(user_id);
        }
        if let Some(reason) = reason {
            event = event.with_metadata("reason", reason);
        }
        self.audit(event).await;
    }

    /// The account view returned to callers. Use
    /// [`Auth::google_sign_in`] when a pending TOTP challenge matters.
    pub async fn google_callback(
        &self,
        code: &str,
        state: &str,
        ip: Option<&str>,
        session: &mut dyn Session,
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::config::CookieConfig;
    use crate::memory::MemoryStore;
    use crate::model::UserPatch;
    use crate::service::Auth;
    use crate::session::MemorySession;
    use crate::store::AuthStore;

    const PASSWORD: &str = "correct horse battery staple";

    #[tokio::test]
    async fn a_credential_change_while_signing_in_is_refused() {
        let store = Arc::new(MemoryStore::new());
        let auth = Auth::new(
            store.clone(),
            crate::config::AuthConfig::default(),
            CookieConfig::default(),
        )
        .unwrap();
        auth.register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap();
        let stale = store
            .find_user_by_email("ada@example.com")
            .await
            .unwrap()
            .unwrap();
        store
            .set_password(
                stale.id.unwrap(),
                UserPatch {
                    encrypted_password: Some("changed".to_string()),
                    session_version: Some(stale.session_version + 1),
                    ..UserPatch::default()
                },
            )
            .await
            .unwrap();
        let mut session = MemorySession::new();
        let error = auth
            .complete_sign_in_as(
                stale,
                &[crate::decision::AuthenticationMethod::Google],
                false,
                None,
                &mut session,
            )
            .await
            .unwrap_err();
        assert_eq!(error.status(), http::StatusCode::CONFLICT);
        assert!(auth.current_user(&session).await.unwrap().is_none());
    }
}
