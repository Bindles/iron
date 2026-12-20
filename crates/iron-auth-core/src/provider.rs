//! Provider-neutral OAuth sign-in over the neutral session and store contracts.
//!
//! The flow is OAuth 2.0 authorization code with PKCE. It supports Google,
//! GitHub and Microsoft behind one seam; a host supplies the code exchange with
//! [`OAuthApi`], and the legacy [`GoogleApi`] constructor remains compatible.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use http::StatusCode;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::audit::{AuditResult, AuthAuditEvent};
use crate::decision::AuthenticationMethod;
use crate::error::AuthError;
use crate::model::{AuthUser, Patch, PublicUser, UserPatch};
use crate::oauth::{OAuthProfile, OAuthProvider};
use crate::service::{lock_expired, Auth, AuthResult, SignIn};
use crate::session::Session;

/// Provider-specific wording for the shared flow.
struct ProviderFlow {
    provider: OAuthProvider,
    client_id: String,
    redirect_url: String,
}

impl ProviderFlow {
    fn name(&self) -> &'static str {
        self.provider.as_str()
    }

    fn display(&self) -> &'static str {
        self.provider.display_name()
    }

    fn link_action(&self) -> String {
        format!("auth.{}_link", self.name())
    }
}

impl Auth {
    /// The URL that starts a provider's consent page. Stores the provider's
    /// state and PKCE verifier in the server-side session.
    pub async fn oauth_authorize_url(
        &self,
        provider: &str,
        session: &mut dyn Session,
    ) -> AuthResult<String> {
        let flow = self.oauth_flow(provider)?;
        let state = random_value();
        let verifier = random_value();
        session
            .set(&state_key(flow.name()), state.clone())
            .await
            .map_err(AuthError::from_session)?;
        session
            .set(&verifier_key(flow.name()), verifier.clone())
            .await
            .map_err(AuthError::from_session)?;
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        Ok(format!(
            "{url}?response_type=code&client_id={}&redirect_uri={}&scope={}&state={}&code_challenge={}&code_challenge_method=S256{extra}",
            encode(&flow.client_id),
            encode(&flow.redirect_url),
            encode(flow.provider.scopes()),
            encode(&state),
            encode(&challenge),
            extra = flow.provider.extra_query(),
            url = flow.provider.authorize_url(),
        ))
    }

    /// Finish a provider flow. A TOTP-enabled account gets a pending
    /// second-factor challenge instead of a session.
    pub async fn oauth_sign_in(
        &self,
        provider: &str,
        code: &str,
        state: &str,
        ip: Option<&str>,
        session: &mut dyn Session,
    ) -> AuthResult<SignIn> {
        let flow = self.oauth_flow(provider)?;
        let expected = session
            .get(&state_key(flow.name()))
            .await
            .map_err(AuthError::from_session)?
            .unwrap_or_default();
        let verifier = session
            .get(&verifier_key(flow.name()))
            .await
            .map_err(AuthError::from_session)?
            .unwrap_or_default();
        session
            .remove(&state_key(flow.name()))
            .await
            .map_err(AuthError::from_session)?;
        session
            .remove(&verifier_key(flow.name()))
            .await
            .map_err(AuthError::from_session)?;
        if expected.is_empty()
            || verifier.is_empty()
            || !crate::totp::constant_time_eq(expected.as_bytes(), state.as_bytes())
        {
            return Err(AuthError::new(
                StatusCode::UNAUTHORIZED,
                format!(
                    "That {} sign-in link is invalid or expired.",
                    flow.display()
                ),
            ));
        }
        // Load the requester before the policy checks so a refusal can name
        // the account it belongs to. The account is reused below.
        let current = self.current_user(session).await?;
        let profile = self.oauth_profile(&flow, code, &verifier).await?;
        if !profile.email_verified || profile.email.trim().is_empty() || profile.subject.is_empty()
        {
            self.audit_oauth_event(
                &flow.link_action(),
                AuditResult::Failure,
                current.as_ref().map(|user| user.id),
                Some("unverified_email"),
                Some(flow.name()),
            )
            .await;
            return Err(AuthError::new(
                StatusCode::UNAUTHORIZED,
                format!(
                    "{} did not return a verified email address.",
                    flow.display()
                ),
            ));
        }
        let email = AuthUser::normalize_email(&profile.email);
        if self.inner.config.validate_email(&email).is_err() {
            return Err(AuthError::new(
                StatusCode::UNAUTHORIZED,
                format!("{} returned an unusable email address.", flow.display()),
            ));
        }
        let subject_owner = self
            .inner
            .store
            .find_user_by_oauth_subject(&profile.subject)
            .await
            .map_err(AuthError::from_store)?;
        if let Some(existing) = subject_owner
            .as_ref()
            .filter(|user| user.oauth_provider != flow.name())
        {
            self.audit_oauth_event(
                &flow.link_action(),
                AuditResult::Failure,
                current.as_ref().map(|user| user.id).or(existing.id),
                Some("subject_linked_elsewhere"),
                Some(flow.name()),
            )
            .await;
            return Err(AuthError::new(
                StatusCode::CONFLICT,
                format!(
                    "This {} account is already linked to another account.",
                    flow.display()
                ),
            ));
        }
        let mut user = if let Some(user) = subject_owner {
            if let Some(current) = current.as_ref() {
                if Some(current.id) != user.id {
                    self.audit_oauth_event(
                        &flow.link_action(),
                        AuditResult::Failure,
                        Some(current.id),
                        Some("subject_linked_elsewhere"),
                        Some(flow.name()),
                    )
                    .await;
                    return Err(AuthError::new(
                        StatusCode::CONFLICT,
                        format!(
                            "This {} account is already linked to another account. Sign out first.",
                            flow.display()
                        ),
                    ));
                }
            }
            if user.locked() && !lock_expired(&user, self.inner.config.unlock_in, self.now_unix()) {
                return Err(AuthError::locked());
            }
            user
        } else if let Some(current) = current.as_ref() {
            if current.email != email {
                self.audit_oauth_event(
                    &flow.link_action(),
                    AuditResult::Failure,
                    Some(current.id),
                    Some("address_mismatch"),
                    Some(flow.name()),
                )
                .await;
                return Err(AuthError::new(
                    StatusCode::CONFLICT,
                    format!(
                        "Connect {} from an account whose email matches the {} address.",
                        flow.display(),
                        flow.display()
                    ),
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
                user.oauth_provider != flow.name() || subject != profile.subject
            }) {
                self.audit_oauth_event(
                    &flow.link_action(),
                    AuditResult::Failure,
                    user.id,
                    Some("already_linked"),
                    Some(flow.name()),
                )
                .await;
                return Err(AuthError::new(
                    StatusCode::UNAUTHORIZED,
                    format!(
                        "This account is already linked to a different {} account.",
                        flow.display()
                    ),
                ));
            }
            if user.locked() && !lock_expired(&user, self.inner.config.unlock_in, self.now_unix()) {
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
                    self.audit_oauth_event(
                        &flow.link_action(),
                        AuditResult::Failure,
                        None,
                        Some("account_exists"),
                        Some(flow.name()),
                    )
                    .await;
                    return Err(AuthError::new(
                        StatusCode::CONFLICT,
                        format!(
                            "An account with this email already exists. Sign in with your password, or reset it if you do not know it, then connect {} from that account.",
                            flow.display()
                        ),
                    ));
                }
                None => AuthUser {
                    email: email.clone(),
                    encrypted_password: String::new(),
                    confirmed_at: crate::time::format(self.now_unix()),
                    ..AuthUser::default()
                },
            }
        };
        if let Some(current) = current.as_ref() {
            if Some(current.id) != user.id {
                self.audit_oauth_event(
                    &flow.link_action(),
                    AuditResult::Failure,
                    Some(current.id),
                    Some("subject_linked_elsewhere"),
                    Some(flow.name()),
                )
                .await;
                return Err(AuthError::new(
                    StatusCode::CONFLICT,
                    format!(
                        "This {} account belongs to a different local account. Sign out first.",
                        flow.display()
                    ),
                ));
            }
        }
        if !user.confirmed() {
            user.confirmed_at = crate::time::format(self.now_unix());
        }
        let email_changed = user.email != email;
        if email_changed {
            if self
                .find_by_email(&email)
                .await
                .map_err(AuthError::from_store)?
                .is_some_and(|other| other.id != user.id)
            {
                self.audit_oauth_event(
                    &flow.link_action(),
                    AuditResult::Failure,
                    user.id,
                    Some("email_taken"),
                    Some(flow.name()),
                )
                .await;
                return Err(AuthError::new(
                    StatusCode::CONFLICT,
                    format!(
                        "That {} email is already used by another account.",
                        flow.display()
                    ),
                ));
            }
            user.email = email.clone();
        }
        let linked_already = user.oauth_subject.as_deref() == Some(profile.subject.as_str())
            && user.oauth_provider == flow.name();
        user.oauth_provider = flow.name().to_string();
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
                                oauth_provider: Some(flow.name().to_string()),
                                oauth_subject: Patch::Set(profile.subject.clone()),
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
                        oauth_provider: Some(flow.name().to_string()),
                        oauth_subject: Patch::Set(profile.subject.clone()),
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
                    .filter(|existing| existing.oauth_provider == flow.name())
                {
                    return self
                        .finish_sign_in_as(
                            existing,
                            authentication_method(flow.provider),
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
            self.audit_oauth_event(
                &flow.link_action(),
                AuditResult::Failure,
                user.id,
                Some("store_error"),
                Some(flow.name()),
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
                .ok_or_else(|| {
                    AuthError::internal(format!("the new {} account is missing", flow.display()))
                })?;
        }
        // A returning linked account is a sign-in, not a new link. Record the
        // link only when the subject, provider or address actually changed.
        if !linked_already {
            self.audit_oauth_event(
                &flow.link_action(),
                AuditResult::Success,
                user.id,
                None,
                Some(flow.name()),
            )
            .await;
        }
        self.finish_sign_in_as(
            user,
            authentication_method(flow.provider),
            false,
            ip,
            session,
        )
        .await
    }

    /// The account view returned to callers. Use [`Auth::oauth_sign_in`] when
    /// a pending TOTP challenge matters.
    pub async fn oauth_callback(
        &self,
        provider: &str,
        code: &str,
        state: &str,
        ip: Option<&str>,
        session: &mut dyn Session,
    ) -> AuthResult<PublicUser> {
        self.oauth_sign_in(provider, code, state, ip, session)
            .await
            .map(|sign_in| sign_in.user)
    }

    fn oauth_flow(&self, provider: &str) -> AuthResult<ProviderFlow> {
        let Some(kind) = OAuthProvider::parse(provider) else {
            return Err(AuthError::new(StatusCode::NOT_FOUND, "Not found."));
        };
        if !self.inner.config.modules.omniauthable {
            return Err(AuthError::new(
                StatusCode::NOT_FOUND,
                format!("{} sign-in is not configured.", kind.display_name()),
            ));
        }
        let Some((client_id, redirect_url)) = self.inner.config.oauth_client(kind) else {
            return Err(AuthError::new(
                StatusCode::NOT_FOUND,
                format!("{} sign-in is not configured.", kind.display_name()),
            ));
        };
        Ok(ProviderFlow {
            provider: kind,
            client_id,
            redirect_url,
        })
    }

    async fn oauth_profile(
        &self,
        flow: &ProviderFlow,
        code: &str,
        verifier: &str,
    ) -> AuthResult<OAuthProfile> {
        if let Some(api) = self
            .inner
            .oauth_providers
            .read()
            .ok()
            .and_then(|providers| providers.get(flow.name()).cloned())
        {
            return api.profile(code, verifier).await;
        }
        if flow.provider == OAuthProvider::Google {
            if let Some(google) = self.inner.google.as_ref() {
                return google.profile(code, verifier).await;
            }
        }
        Err(AuthError::new(
            StatusCode::NOT_FOUND,
            format!("{} sign-in is not configured.", flow.display()),
        ))
    }

    /// Record one OAuth link or unlink event. Metadata is a label only: an
    /// address, a subject, a token or a password must never reach the sink.
    pub(crate) async fn audit_oauth_event(
        &self,
        action: &str,
        result: AuditResult,
        user_id: Option<i64>,
        reason: Option<&str>,
        provider: Option<&str>,
    ) {
        let mut event = AuthAuditEvent::new(action, result);
        if let Some(user_id) = user_id {
            event = event.with_user(user_id);
        }
        if let Some(reason) = reason {
            event = event.with_metadata("reason", reason);
        }
        if let Some(provider) = provider.filter(|provider| *provider != "google") {
            event = event.with_metadata("provider", provider);
        }
        self.audit(event).await;
    }
}

fn authentication_method(provider: OAuthProvider) -> AuthenticationMethod {
    match provider {
        OAuthProvider::Google => AuthenticationMethod::Google,
        OAuthProvider::GitHub | OAuthProvider::Microsoft => AuthenticationMethod::OAuth,
    }
}

fn state_key(provider: &str) -> String {
    format!("auth.oauth_state.{provider}")
}

fn verifier_key(provider: &str) -> String {
    format!("auth.oauth_verifier.{provider}")
}

fn random_value() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

fn encode(value: &str) -> String {
    utf8_percent_encode(value, NON_ALPHANUMERIC).to_string()
}
