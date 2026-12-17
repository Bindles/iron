//! Typed authentication decisions for native framework adapters.
//!
//! This is the semantic plane. It does not return an HTTP response, a body type
//! or a framework request. A core [`AuthError`](crate::AuthError) carries a
//! status category, which this module turns into a challenge; the HTTP adapter
//! chooses the actual status, headers and body. An adapter extracts a
//! credential, asks the core for a [`Decision`], and renders a [`Challenge`] in
//! its own native rejection style.
//!
//! The core stays richer than HTTP: a [`Principal`] carries the subject,
//! authentication methods, authentication time, expiry, scopes and assurance
//! level. A challenge says why a decision failed, so a bearer API and a browser
//! session can render different responses without teaching the core either one.

use std::fmt;

use async_trait::async_trait;

use crate::error::AuthError;
use crate::model::PublicUser;
use crate::recovery::digest;
use crate::service::{Auth, AuthResult, SESSION_METHODS};
use crate::session::Session;

/// How a principal proved its identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthenticationMethod {
    /// An email and password sign-in.
    Password,
    /// A TOTP code.
    Totp,
    /// A single-use recovery code.
    RecoveryCode,
    /// A WebAuthn passkey.
    Passkey,
    /// A one-click Google sign-in.
    Google,
    /// A one-click GitHub or Microsoft sign-in.
    OAuth,
    /// A one-time magic link.
    MagicLink,
    /// A hashed API token.
    ApiToken,
    /// A remembered browser cookie.
    Remember,
}

impl fmt::Display for AuthenticationMethod {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            AuthenticationMethod::Password => "password",
            AuthenticationMethod::Totp => "totp",
            AuthenticationMethod::RecoveryCode => "recovery_code",
            AuthenticationMethod::Passkey => "passkey",
            AuthenticationMethod::Google => "google",
            AuthenticationMethod::OAuth => "oauth",
            AuthenticationMethod::MagicLink => "magic_link",
            AuthenticationMethod::ApiToken => "api_token",
            AuthenticationMethod::Remember => "remember",
        })
    }
}

impl AuthenticationMethod {
    /// A stable storage and wire name.
    pub fn as_str(self) -> &'static str {
        match self {
            AuthenticationMethod::Password => "password",
            AuthenticationMethod::Totp => "totp",
            AuthenticationMethod::RecoveryCode => "recovery_code",
            AuthenticationMethod::Passkey => "passkey",
            AuthenticationMethod::Google => "google",
            AuthenticationMethod::OAuth => "oauth",
            AuthenticationMethod::MagicLink => "magic_link",
            AuthenticationMethod::ApiToken => "api_token",
            AuthenticationMethod::Remember => "remember",
        }
    }

    /// Parse a stored name. Unknown names are ignored, so an old session does
    /// not become a hard failure after a method is added.
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "password" => Some(AuthenticationMethod::Password),
            "totp" => Some(AuthenticationMethod::Totp),
            "recovery_code" => Some(AuthenticationMethod::RecoveryCode),
            "passkey" => Some(AuthenticationMethod::Passkey),
            "google" => Some(AuthenticationMethod::Google),
            "oauth" => Some(AuthenticationMethod::OAuth),
            "magic_link" => Some(AuthenticationMethod::MagicLink),
            "api_token" => Some(AuthenticationMethod::ApiToken),
            "remember" => Some(AuthenticationMethod::Remember),
            _ => None,
        }
    }
}

/// How much confidence the authentication gives.
///
/// The names follow NIST SP 800-63B. A second factor raises the level; an
/// adapter or authorizer can require a higher level for a sensitive action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AssuranceLevel {
    /// One factor, such as a password or an API token.
    Aal1,
    /// Two factors, such as a password plus TOTP.
    Aal2,
    /// Hardware-bound, verifier-impersonation-resistant authentication.
    Aal3,
}

/// The authenticated subject an adapter may trust for one request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Principal {
    /// The auth scope that issued this principal.
    pub scope: String,
    /// The account id.
    pub subject: i64,
    /// The tenant or workspace, when the host has one.
    pub tenant: Option<String>,
    /// Every method that contributed to this authentication.
    pub methods: Vec<AuthenticationMethod>,
    /// When the authentication happened, in Unix seconds.
    pub authenticated_at: i64,
    /// When the authentication stops being valid, in Unix seconds.
    pub expires_at: Option<i64>,
    /// Granted API scopes. An empty list means unrestricted, for a session or a
    /// legacy token.
    pub scopes: Vec<String>,
    /// The assurance level.
    pub assurance: AssuranceLevel,
}

impl Principal {
    /// Build a principal with no tenant and no scopes.
    pub fn new(
        subject: i64,
        methods: Vec<AuthenticationMethod>,
        authenticated_at: i64,
        expires_at: Option<i64>,
        assurance: AssuranceLevel,
    ) -> Self {
        Principal {
            scope: crate::config::DEFAULT_SCOPE.to_string(),
            subject,
            tenant: None,
            methods,
            authenticated_at,
            expires_at,
            scopes: Vec::new(),
            assurance,
        }
    }

    /// Whether this principal carries `scope`.
    ///
    /// An empty scope list is unrestricted. A non-empty list needs an exact
    /// match; there is no implicit hierarchy.
    pub fn allows(&self, scope: &str) -> bool {
        self.scopes.is_empty() || self.scopes.iter().any(|candidate| candidate == scope)
    }

    /// Whether the principal has expired at `now`, in Unix seconds.
    pub fn is_expired_at(&self, now: i64) -> bool {
        self.expires_at.is_some_and(|expires| expires <= now)
    }

    /// Whether at least one of the configured methods is present.
    pub fn has_any_method(&self, methods: &[AuthenticationMethod]) -> bool {
        self.methods.iter().any(|method| methods.contains(method))
    }
}

/// The protocol-aware reason a decision failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChallengeKind {
    /// No credential was supplied.
    Missing,
    /// The credential could not be parsed.
    Malformed,
    /// The credential was valid but has expired.
    Expired,
    /// The credential is wrong, revoked or unknown.
    Invalid,
    /// The principal lacks a required scope.
    InsufficientScope,
    /// A fresh sign-in or a second factor is needed.
    StepUpRequired,
    /// The account is locked.
    AccountLocked,
    /// The account has not confirmed its email.
    Unconfirmed,
    /// Too many attempts in the cool-down window.
    RateLimited,
    /// The credential is valid but the operation is forbidden.
    Forbidden,
    /// The store or session backend is unavailable.
    BackendUnavailable,
}

/// A failure an adapter renders in its native rejection style.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Challenge {
    /// The taxonomy kind.
    pub kind: ChallengeKind,
    /// The protection space, usually the application name.
    pub realm: String,
    /// A short, client-safe message.
    pub message: String,
    /// The scope that was required, when relevant.
    pub required_scope: Option<String>,
}

impl Challenge {
    /// Build a challenge.
    pub fn new(kind: ChallengeKind, realm: impl Into<String>, message: impl Into<String>) -> Self {
        Challenge {
            kind,
            realm: realm.into(),
            message: message.into(),
            required_scope: None,
        }
    }

    /// A missing credential.
    pub fn missing() -> Self {
        Challenge::new(
            ChallengeKind::Missing,
            "iron",
            "Authentication is required.",
        )
    }

    /// A malformed credential.
    pub fn malformed() -> Self {
        Challenge::new(
            ChallengeKind::Malformed,
            "iron",
            "The credential is malformed.",
        )
    }

    /// An expired credential.
    pub fn expired() -> Self {
        Challenge::new(
            ChallengeKind::Expired,
            "iron",
            "The credential has expired.",
        )
    }

    /// An invalid credential. The message is deliberately generic.
    pub fn invalid() -> Self {
        Challenge::new(ChallengeKind::Invalid, "iron", "The credential is invalid.")
    }

    /// A missing scope.
    pub fn insufficient_scope(scope: &str) -> Self {
        let mut challenge = Challenge::new(
            ChallengeKind::InsufficientScope,
            "iron",
            "The credential does not grant the required scope.",
        );
        challenge.required_scope = Some(scope.to_string());
        challenge
    }

    /// A fresh authentication is required.
    pub fn step_up(message: impl Into<String>) -> Self {
        Challenge::new(ChallengeKind::StepUpRequired, "iron", message)
    }

    /// The backend could not answer.
    pub fn backend_unavailable() -> Self {
        Challenge::new(
            ChallengeKind::BackendUnavailable,
            "iron",
            "Authentication is temporarily unavailable.",
        )
    }

    /// Convert a core error into the protocol-aware taxonomy.
    pub fn from_error(error: &AuthError) -> Self {
        challenge_from_error(error)
    }

    /// The realm, for an adapter that has an authentication scheme.
    pub fn with_realm(mut self, realm: impl Into<String>) -> Self {
        self.realm = realm.into();
        self
    }
}

/// The answer to one authentication or authorization question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// The principal may continue.
    Allow(Principal),
    /// The request is refused.
    Deny(Challenge),
    /// The principal must authenticate again, usually with a second factor.
    StepUp(Challenge),
}

impl Decision {
    /// Whether this decision allows the request.
    pub fn is_allowed(&self) -> bool {
        matches!(self, Decision::Allow(_))
    }

    /// The principal, when allowed.
    pub fn principal(&self) -> Option<&Principal> {
        match self {
            Decision::Allow(principal) => Some(principal),
            Decision::Deny(_) | Decision::StepUp(_) => None,
        }
    }

    /// The challenge, when not allowed.
    pub fn challenge(&self) -> Option<&Challenge> {
        match self {
            Decision::Allow(_) => None,
            Decision::Deny(challenge) | Decision::StepUp(challenge) => Some(challenge),
        }
    }
}

/// A credential the adapter extracted from its native request.
pub enum Credential<'a> {
    /// A browser session the host already loaded.
    Session(&'a dyn Session),
    /// A raw bearer token from an `Authorization` header.
    Bearer(&'a str),
}

impl fmt::Debug for Credential<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Credential::Session(_) => formatter.write_str("Credential::Session"),
            Credential::Bearer(_) => formatter.write_str("Credential::Bearer([redacted])"),
        }
    }
}

/// The context a host asks a question in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuthContext {
    /// The scope the protected operation needs.
    pub required_scope: Option<String>,
}

impl AuthContext {
    /// An unrestricted context.
    pub fn new() -> Self {
        AuthContext::default()
    }

    /// A context that requires one scope.
    pub fn requiring_scope(scope: impl Into<String>) -> Self {
        AuthContext {
            required_scope: Some(scope.into()),
        }
    }
}

/// A semantic authenticator. An adapter calls this with a native credential.
#[async_trait]
pub trait Authenticator {
    /// Turn a credential into a decision.
    async fn authenticate(
        &self,
        credential: Credential<'_>,
        context: &AuthContext,
    ) -> AuthResult<Decision>;
}

/// A pure authorization decision over an already-authenticated principal.
pub trait Authorizer {
    /// Allow the principal when it carries the required scope and is unexpired.
    fn authorize(&self, principal: &Principal, context: &AuthContext) -> Decision;
}

#[async_trait]
impl Authenticator for Auth {
    async fn authenticate(
        &self,
        credential: Credential<'_>,
        context: &AuthContext,
    ) -> AuthResult<Decision> {
        match credential {
            Credential::Session(session) => self.authenticate_session(session, context).await,
            Credential::Bearer(raw) => self.authenticate_bearer(raw, context).await,
        }
    }
}

impl Authorizer for Auth {
    fn authorize(&self, principal: &Principal, context: &AuthContext) -> Decision {
        if principal.is_expired_at(crate::time::now_unix()) {
            return Decision::Deny(Challenge::expired());
        }
        if let Some(scope) = context.required_scope.as_deref() {
            if !principal.allows(scope) {
                return Decision::Deny(Challenge::insufficient_scope(scope));
            }
        }
        Decision::Allow(principal.clone())
    }
}

impl Auth {
    /// Authenticate a session and return a typed decision.
    ///
    /// This is the same policy as [`Auth::current_user`], with the session's
    /// sign-in time and expiry lifted into a [`Principal`].
    pub async fn authenticate_session(
        &self,
        session: &dyn Session,
        context: &AuthContext,
    ) -> AuthResult<Decision> {
        let user = match self.current_user(session).await {
            Ok(Some(user)) => user,
            Ok(None) => {
                // A pending second factor is a real step-up state, not a
                // missing credential. A session read failure stays a missing
                // credential so an adapter cannot turn it into an allow.
                if self.has_totp_challenge(session).await.unwrap_or(false) {
                    return Ok(Decision::StepUp(Challenge::step_up(
                        "Complete the second factor to continue.",
                    )));
                }
                return Ok(Decision::Deny(Challenge::missing()));
            }
            Err(error) => return Ok(Decision::Deny(challenge_from_error(&error))),
        };
        let envelope = crate::session_envelope::read(session)
            .await
            .unwrap_or_default();
        let scope = self.config().scope.clone();
        let signed_in_at = envelope
            .get(&scope)
            .map(|entry| entry.started_at)
            .unwrap_or_else(crate::time::now_unix);
        let timeout = self.config().timeout.as_secs() as i64;
        let expires_at = (timeout > 0).then_some(signed_in_at.saturating_add(timeout));
        let methods = session_methods(session, &user, &scope).await;
        let mut principal = principal_from_user(&user, signed_in_at, expires_at, methods);
        principal.scope = scope;
        Ok(self.authorize(&principal, context))
    }

    /// Authenticate a raw bearer token and return a typed decision.
    ///
    /// The token's scopes travel on the principal. A missing scope is a
    /// [`ChallengeKind::InsufficientScope`] decision, not a generic invalid
    /// credential.
    pub async fn authenticate_bearer(
        &self,
        raw: &str,
        context: &AuthContext,
    ) -> AuthResult<Decision> {
        let raw = raw.trim();
        if raw.is_empty() {
            return Ok(Decision::Deny(Challenge::malformed()));
        }
        let Some(token) = self
            .inner
            .store
            .find_api_token(&digest(raw))
            .await
            .map_err(AuthError::from_store)?
        else {
            return Ok(Decision::Deny(Challenge::invalid()));
        };
        if token.expired() {
            return Ok(Decision::Deny(Challenge::expired()));
        }
        if let Some(scope) = context.required_scope.as_deref() {
            if !token.allows(scope) {
                return Ok(Decision::Deny(Challenge::insufficient_scope(scope)));
            }
        }
        let user = match self.authenticate_api_token(raw).await {
            Ok(Some(user)) => user,
            Ok(None) => return Ok(Decision::Deny(Challenge::invalid())),
            Err(error) => return Ok(Decision::Deny(challenge_from_error(&error))),
        };
        let now = crate::time::now_unix();
        let expires_at = crate::time::parse(&token.expires_at);
        let mut principal =
            principal_from_user(&user, now, expires_at, vec![AuthenticationMethod::ApiToken]);
        principal.scopes = token.scopes;
        principal.assurance = AssuranceLevel::Aal1;
        principal.scope = self.config().scope.clone();
        Ok(self.authorize(&principal, context))
    }
}

async fn session_methods(
    session: &dyn Session,
    user: &PublicUser,
    scope: &str,
) -> Vec<AuthenticationMethod> {
    let key = format!("{SESSION_METHODS}.{scope}");
    let stored = match session.get(&key).await.ok().flatten() {
        Some(methods) => Some(methods),
        None if scope == crate::config::DEFAULT_SCOPE => {
            session.get(SESSION_METHODS).await.ok().flatten()
        }
        None => None,
    };
    let mut methods: Vec<AuthenticationMethod> = stored
        .as_deref()
        .unwrap_or_default()
        .split(',')
        .filter_map(AuthenticationMethod::parse)
        .collect();
    if methods.is_empty() && user.password_set {
        // A session created before method tracking existed is at most a
        // password session. Never infer a second factor from the account's
        // current settings: that would grant AAL2 to an old session.
        methods.push(AuthenticationMethod::Password);
    }
    methods
}

fn principal_from_user(
    user: &PublicUser,
    authenticated_at: i64,
    expires_at: Option<i64>,
    mut methods: Vec<AuthenticationMethod>,
) -> Principal {
    methods.sort_by_key(|method| *method as u8);
    methods.dedup();
    let assurance = if methods.contains(&AuthenticationMethod::Totp)
        || methods.contains(&AuthenticationMethod::RecoveryCode)
    {
        AssuranceLevel::Aal2
    } else {
        AssuranceLevel::Aal1
    };
    Principal::new(user.id, methods, authenticated_at, expires_at, assurance)
}

fn challenge_from_error(error: &AuthError) -> Challenge {
    use http::StatusCode;
    match error.status() {
        StatusCode::UNAUTHORIZED => Challenge::invalid(),
        StatusCode::FORBIDDEN => Challenge::new(
            ChallengeKind::Forbidden,
            "iron",
            "The request is forbidden.",
        ),
        StatusCode::TOO_MANY_REQUESTS => Challenge::new(
            ChallengeKind::RateLimited,
            "iron",
            "Too many attempts. Try again in a few minutes.",
        ),
        StatusCode::UNPROCESSABLE_ENTITY => Challenge::malformed(),
        status if status.is_server_error() => Challenge::backend_unavailable(),
        _ => Challenge::invalid(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AuthConfig, AuthStore, CookieConfig, MemorySession, MemoryStore};
    use std::sync::Arc;

    fn service() -> (Auth, Arc<MemoryStore>) {
        let store = Arc::new(MemoryStore::new());
        let auth = Auth::new(
            store.clone() as Arc<dyn AuthStore>,
            AuthConfig::default(),
            CookieConfig::default(),
        )
        .unwrap();
        (auth, store)
    }

    #[tokio::test]
    async fn a_session_becomes_a_typed_principal() {
        let (auth, _) = service();
        auth.register(
            "principal@example.com",
            "correct horse battery staple",
            "correct horse battery staple",
        )
        .await
        .unwrap();
        let mut session = MemorySession::new();
        auth.sign_in(
            "principal@example.com",
            "correct horse battery staple",
            false,
            None,
            &mut session,
        )
        .await
        .unwrap();

        let decision = auth
            .authenticate_session(&session, &AuthContext::new())
            .await
            .unwrap();
        let principal = decision.principal().expect("a session is allowed");
        assert_eq!(principal.subject, 1);
        assert_eq!(principal.methods, [AuthenticationMethod::Password]);
        assert_eq!(principal.assurance, AssuranceLevel::Aal1);
        assert!(principal.allows("anything"));
    }

    #[tokio::test]
    async fn an_api_token_carries_its_scopes_and_refuses_a_missing_scope() {
        let (auth, _) = service();
        let user = auth
            .register(
                "scoped@example.com",
                "correct horse battery staple",
                "correct horse battery staple",
            )
            .await
            .unwrap();
        let issued = auth
            .issue_api_token_with_scopes(
                user.id,
                "cli",
                std::time::Duration::from_secs(3_600),
                &["posts:read".to_string()],
            )
            .await
            .unwrap();

        let allowed = auth
            .authenticate_bearer(&issued.raw, &AuthContext::requiring_scope("posts:read"))
            .await
            .unwrap();
        let principal = allowed.principal().expect("the token grants the scope");
        assert_eq!(principal.scopes, ["posts:read"]);
        assert_eq!(principal.methods, [AuthenticationMethod::ApiToken]);

        let denied = auth
            .authenticate_bearer(&issued.raw, &AuthContext::requiring_scope("posts:write"))
            .await
            .unwrap();
        assert_eq!(
            denied.challenge().map(|challenge| challenge.kind),
            Some(ChallengeKind::InsufficientScope)
        );
    }

    #[test]
    fn method_names_round_trip_and_unknown_names_are_ignored() {
        for method in [
            AuthenticationMethod::Password,
            AuthenticationMethod::Totp,
            AuthenticationMethod::RecoveryCode,
            AuthenticationMethod::Passkey,
            AuthenticationMethod::Google,
            AuthenticationMethod::MagicLink,
            AuthenticationMethod::ApiToken,
            AuthenticationMethod::Remember,
        ] {
            assert_eq!(AuthenticationMethod::parse(method.as_str()), Some(method));
        }
        assert_eq!(AuthenticationMethod::parse("future-method"), None);
    }

    #[tokio::test]
    async fn an_empty_session_is_missing_not_invalid() {
        let (auth, _) = service();
        let decision = auth
            .authenticate_session(&MemorySession::new(), &AuthContext::new())
            .await
            .unwrap();
        assert_eq!(
            decision.challenge().map(|challenge| challenge.kind),
            Some(ChallengeKind::Missing)
        );
    }
}
