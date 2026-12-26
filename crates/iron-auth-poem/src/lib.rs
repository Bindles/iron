//! Native Poem adapter for `iron-auth-core`.
//!
//! Poem keeps its own request, body and endpoint types. This crate does not
//! invent a universal middleware trait: it mounts the full browser-route
//! surface as one Poem [`Route`], translates a Poem request into the core's
//! neutral [`RequestData`], bridges the host `poem::session` session to the
//! core [`Session`] trait, calls [`Auth::handle`], and renders the neutral
//! reply through `iron-auth-http`.
//!
//! Two surfaces are exported:
//!
//! * [`route`] mounts every auth route below `AuthConfig::path_prefix` with
//!   HTML pages, forms, CSRF, cookies, TOTP, reset and JSON replies. The host
//!   must install the Poem `ServerSession` middleware with the same cookie
//!   name as `CookieConfig::session_name`.
//! * [`CurrentUser`], [`Authenticated`], [`AuthFailure`] and [`current_user`]
//!   are the native extractor and helper for application routes, plus the
//!   bearer/principal seam for API routes.

use std::collections::BTreeMap;
use std::fmt;

use http::{header, StatusCode, Uri};
use iron_auth_core::{
    AssuranceLevel, Auth, AuthContext, AuthError, Authenticator, Challenge, Credential, Decision,
    Principal, PublicUser, Reply, RequestData, Session, SessionError, MAX_REQUEST_BODY,
};
use iron_auth_http::ResponseParts;
use poem::error::ResponseError;
use poem::session::Session as PoemSession;
use poem::web::{FromRequest, RequestBody};
use poem::{Body, Endpoint, Error, Request, Response, Route};
use uuid::Uuid;

const ANON_CSRF_PREFIX: &str = "auth.csrf_token.";

fn anon_csrf_key(scope: &str) -> String {
    format!("{ANON_CSRF_PREFIX}{scope}")
}

/// Mount every auth route below `AuthConfig::path_prefix`.
///
/// The returned route already carries the auth routes. The host adds its own
/// routes directly to it, attaches `.data(auth.clone())` for application
/// routes that use [`CurrentUser`], and wraps the application with
/// `poem::session::ServerSession` whose cookie name matches
/// `CookieConfig::session_name`:
///
/// ```no_run
/// use iron_auth_poem::route;
/// use iron_auth_core::{Auth, CookieConfig, MemoryStore};
/// use poem::session::{CookieConfig as SessionCookie, MemoryStorage, ServerSession};
/// use poem::web::cookie::SameSite;
/// use poem::{get, handler, EndpointExt};
/// use std::sync::Arc;
///
/// #[handler]
/// fn index() -> &'static str {
///     "home"
/// }
///
/// # fn build(auth: Auth) -> impl poem::Endpoint {
/// let cookie = SessionCookie::new()
///     .name("_auth_session")
///     .secure(false)
///     .same_site(Some(SameSite::Lax));
/// route(auth.clone())
///     .at("/", get(index))
///     .data(auth)
///     .with(ServerSession::new(cookie, MemoryStorage::new()))
/// # }
/// ```
///
/// The route uses the same core service and `iron-auth-http` response parts as
/// the Axum and Actix adapters: statuses, redirects, HTML, JSON, CSRF,
/// cookies, security headers, `HEAD` body suppression and the 64 KiB body cap
/// match.
pub fn route(auth: Auth) -> Route {
    let prefix = auth.config().path_prefix.clone();
    Route::new().nest(&prefix, AuthEndpoint { auth })
}

/// Read the current user from a host `poem::session` session.
///
/// This is the application-route convenience. The core remains the only place
/// that decides whether the session is valid.
pub async fn current_user(
    auth: &Auth,
    session: &PoemSession,
) -> Result<Option<PublicUser>, AuthError> {
    let bridge = Bridge::read_for(session, &auth.config().scope).map_err(|_| session_error())?;
    auth.current_user(&bridge).await
}

/// The current user of the host session, for application route handlers.
///
/// The extractor reads the `Auth` attached with `.data(auth)` and the session
/// installed by the Poem `ServerSession` middleware. A missing state, a
/// session read failure or an unavailable auth backend is a native
/// [`AuthFailure`], never a silent anonymous session.
#[derive(Debug, Clone)]
pub struct CurrentUser(pub Option<PublicUser>);

impl CurrentUser {
    /// The signed-in user, when there is one.
    pub fn user(&self) -> Option<&PublicUser> {
        self.0.as_ref()
    }
}

impl<'a> FromRequest<'a> for CurrentUser {
    async fn from_request(req: &'a Request, _body: &mut RequestBody) -> poem::Result<Self> {
        let Some(auth) = req.data::<Auth>() else {
            return Err(Error::from(AuthFailure::new(
                Challenge::backend_unavailable(),
            )));
        };
        let session = host_session(req);
        let bridge = Bridge::read_for(&session, &auth.config().scope)
            .map_err(|_| AuthFailure::new(Challenge::backend_unavailable()))?;
        let user = auth
            .current_user(&bridge)
            .await
            .map_err(|error| AuthFailure::new(Challenge::from_error(&error)))?;
        Ok(CurrentUser(user))
    }
}

fn host_session(req: &Request) -> PoemSession {
    req.extensions()
        .get::<PoemSession>()
        .cloned()
        .unwrap_or_default()
}

struct AuthEndpoint {
    auth: Auth,
}

impl Endpoint for AuthEndpoint {
    type Output = Response;

    async fn call(&self, req: Request) -> poem::Result<Response> {
        Ok(dispatch(&self.auth, req).await)
    }
}

async fn dispatch(auth: &Auth, req: Request) -> Response {
    let session = host_session(&req);
    let head = req.method() == http::Method::HEAD;
    let parts = match request_parts(&req) {
        Ok(parts) => parts,
        Err(status) => {
            return text_response(status, status.canonical_reason().unwrap_or("Bad request."))
        }
    };
    let client = client_ip(&req, &parts, auth.config().trust_proxy_headers);
    let bytes = match req.into_body().into_bytes_limit(MAX_REQUEST_BODY).await {
        Ok(bytes) => bytes,
        Err(_) => {
            return text_response(StatusCode::PAYLOAD_TOO_LARGE, "Request body is too large.")
        }
    };
    let request = match RequestData::parse_with_client_ip(
        &parts,
        &bytes,
        auth.config().path_prefix.as_str(),
        auth.remember_cookie_name(),
        client,
    ) {
        Ok(request) => request,
        Err(status) => {
            return text_response(status, status.canonical_reason().unwrap_or("Bad request."))
        }
    };

    let mut bridge = match Bridge::load_for(&session, &auth.config().scope) {
        Ok(bridge) => bridge,
        Err(_) => {
            return text_response(StatusCode::INTERNAL_SERVER_ERROR, "Session is unavailable.")
        }
    };
    let reply = auth.handle(request, &mut bridge).await;
    if bridge.commit(&session).is_err() {
        return text_response(StatusCode::INTERNAL_SERVER_ERROR, "Session is unavailable.");
    }
    into_response(reply, head)
}

fn request_parts(req: &Request) -> Result<http::request::Parts, StatusCode> {
    // `Route::nest` strips the configured prefix from `uri` (and keeps the
    // query string). The core accepts the path below the prefix directly.
    let uri: Uri = req.uri().clone();
    let built = http::Request::builder()
        .method(req.method().clone())
        .uri(uri)
        .body(())
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    let (mut parts, ()) = built.into_parts();
    parts.headers = req.headers().clone();
    Ok(parts)
}

fn client_ip(
    req: &Request,
    parts: &http::request::Parts,
    trust_proxy_headers: bool,
) -> Option<String> {
    let peer = req
        .remote_addr()
        .as_socket_addr()
        .map(|address| address.ip().to_string());
    if trust_proxy_headers {
        RequestData::forwarded_client_ip(&parts.headers).or(peer)
    } else {
        peer
    }
}

fn into_response(reply: Reply, head: bool) -> Response {
    match ResponseParts::from_reply(reply, head) {
        Ok(parts) => poem_response(parts),
        Err(_) => text_response(StatusCode::INTERNAL_SERVER_ERROR, "Response error."),
    }
}

fn text_response(status: StatusCode, message: &'static str) -> Response {
    poem_response(ResponseParts::text(status, message))
}

fn poem_response(parts: ResponseParts) -> Response {
    let (status, headers, body) = parts.into_parts();
    let mut response = Response::builder().status(status).body(Body::from(body));
    *response.headers_mut() = headers;
    response
}

fn session_error() -> AuthError {
    AuthError::new(StatusCode::INTERNAL_SERVER_ERROR, "Session is unavailable.")
}

fn new_csrf() -> String {
    Uuid::new_v4().simple().to_string()
}

/// The bridge from `poem::session` to the core session contract.
///
/// The bridge snapshots the session entries into an owned map, serves the core
/// from that map, and commits only the changed keys back to the host session.
/// Non-string application keys survive untouched.
struct Bridge {
    original: BTreeMap<String, serde_json::Value>,
    values: BTreeMap<String, serde_json::Value>,
    csrf_key: String,
    csrf: String,
    regenerated: bool,
    destroyed: bool,
}

impl Bridge {
    fn snapshot(session: &PoemSession) -> BTreeMap<String, serde_json::Value> {
        session.entries()
    }

    fn read_for(session: &PoemSession, scope: &str) -> Result<Self, SessionError> {
        let original = Self::snapshot(session);
        let csrf_key = anon_csrf_key(scope);
        let csrf = original
            .get(&csrf_key)
            .and_then(serde_json::Value::as_str)
            .filter(|token| !token.is_empty())
            .unwrap_or_default()
            .to_string();
        let values = original.clone();
        Ok(Bridge {
            original,
            values,
            csrf_key,
            csrf,
            regenerated: false,
            destroyed: false,
        })
    }

    fn load_for(session: &PoemSession, scope: &str) -> Result<Self, SessionError> {
        let mut bridge = Self::read_for(session, scope)?;
        if bridge.csrf.is_empty() {
            let csrf = new_csrf();
            bridge.csrf = csrf.clone();
            bridge
                .values
                .insert(bridge.csrf_key.clone(), serde_json::Value::String(csrf));
        }
        Ok(bridge)
    }

    fn commit(self, session: &PoemSession) -> Result<(), SessionError> {
        if self.destroyed {
            session.purge();
            return Ok(());
        }
        if self.regenerated {
            session.renew();
        }
        for key in self.original.keys() {
            if !self.values.contains_key(key) {
                session.remove(key);
            }
        }
        for (key, value) in &self.values {
            if self.original.get(key) != Some(value) {
                session.set(key, value);
            }
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl Session for Bridge {
    async fn get(&self, key: &str) -> Result<Option<String>, SessionError> {
        Ok(self
            .values
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::to_string))
    }

    async fn set(&mut self, key: &str, value: String) -> Result<(), SessionError> {
        self.values
            .insert(key.to_string(), serde_json::Value::String(value));
        Ok(())
    }

    async fn remove(&mut self, key: &str) -> Result<Option<String>, SessionError> {
        Ok(self
            .values
            .remove(key)
            .and_then(|value| value.as_str().map(str::to_string)))
    }

    async fn regenerate(&mut self) -> Result<(), SessionError> {
        self.regenerated = true;
        self.csrf = new_csrf();
        self.values.insert(
            self.csrf_key.clone(),
            serde_json::Value::String(self.csrf.clone()),
        );
        Ok(())
    }

    async fn destroy(&mut self) -> Result<(), SessionError> {
        self.destroyed = true;
        self.values.clear();
        self.csrf.clear();
        Ok(())
    }

    fn csrf_token(&self) -> &str {
        &self.csrf
    }
}

/// A principal inserted by this adapter or by an earlier native middleware.
#[derive(Debug, Clone)]
pub struct Authenticated(pub Principal);

impl Authenticated {
    /// The authenticated principal.
    pub fn principal(&self) -> &Principal {
        &self.0
    }

    /// The assurance level of the authentication.
    pub fn assurance(&self) -> AssuranceLevel {
        self.0.assurance
    }
}

/// A native Poem rejection built from a semantic challenge.
#[derive(Debug, Clone)]
pub struct AuthFailure {
    challenge: Challenge,
}

impl AuthFailure {
    /// Wrap a challenge.
    pub fn new(challenge: Challenge) -> Self {
        AuthFailure { challenge }
    }

    /// The challenge an application can log or inspect.
    pub fn challenge(&self) -> &Challenge {
        &self.challenge
    }
}

impl fmt::Display for AuthFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.challenge.message)
    }
}

impl std::error::Error for AuthFailure {}

impl ResponseError for AuthFailure {
    fn status(&self) -> StatusCode {
        ResponseParts::challenge_status(self.challenge.kind)
    }

    fn as_response(&self) -> Response {
        poem_response(ResponseParts::from_challenge(&self.challenge, false))
    }
}

impl<'a> FromRequest<'a> for Authenticated {
    async fn from_request(req: &'a Request, _body: &mut RequestBody) -> poem::Result<Self> {
        if let Some(principal) = req.extensions().get::<Principal>() {
            return Ok(Authenticated(principal.clone()));
        }
        let Some(auth) = req.data::<Auth>() else {
            return Err(Error::from(AuthFailure::new(
                Challenge::backend_unavailable(),
            )));
        };
        let Some(raw) = bearer_value(&req.headers().clone()) else {
            return Err(Error::from(AuthFailure::new(Challenge::missing())));
        };
        match auth
            .authenticate(Credential::Bearer(&raw), &AuthContext::new())
            .await
        {
            Ok(Decision::Allow(principal)) => Ok(Authenticated(principal)),
            Ok(Decision::Deny(challenge)) | Ok(Decision::StepUp(challenge)) => {
                Err(Error::from(AuthFailure::new(challenge)))
            }
            Err(error) => Err(Error::from(AuthFailure::new(Challenge::from_error(&error)))),
        }
    }
}

fn bearer_value(headers: &http::HeaderMap) -> Option<String> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let token = token.trim();
    (!token.is_empty()).then(|| token.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use iron_auth_core::{AuthConfig, AuthStore, ChallengeKind, CookieConfig, MemoryStore};
    use poem::handler;
    use poem::session::SessionStatus;
    use poem::test::TestClient;
    use poem::{get, EndpointExt, Route};
    use std::sync::Arc;
    use std::time::Duration;

    async fn state() -> (Auth, String) {
        let store = Arc::new(MemoryStore::new());
        let auth = Auth::new(
            store as Arc<dyn AuthStore>,
            AuthConfig::default(),
            CookieConfig::default(),
        )
        .unwrap();
        let user = auth
            .register(
                "poem@example.com",
                "correct horse battery staple",
                "correct horse battery staple",
            )
            .await
            .unwrap();
        let token = auth
            .issue_api_token_with_scopes(
                user.id,
                "poem-test",
                Duration::from_secs(3_600),
                &["posts:read".to_string()],
            )
            .await
            .unwrap();
        (auth, token.raw)
    }

    #[handler]
    async fn me(user: Authenticated) -> String {
        format!("{} {}", user.principal().subject, user.assurance() as u8)
    }

    #[tokio::test]
    async fn a_bearer_token_becomes_a_typed_principal() {
        let (auth, raw) = state().await;
        let app = Route::new().at("/me", get(me)).data(auth);
        let client = TestClient::new(app);

        let response = client
            .get("/me")
            .header("Authorization", format!("Bearer {raw}"))
            .send()
            .await;
        assert_eq!(response.0.status(), StatusCode::OK);
        let body = response.0.into_body().into_string().await.unwrap();
        assert_eq!(body, "1 0");
    }

    #[tokio::test]
    async fn a_bad_token_is_a_native_401_with_a_challenge_header() {
        let (auth, _) = state().await;
        let app = Route::new().at("/me", get(me)).data(auth);
        let client = TestClient::new(app);

        let response = client
            .get("/me")
            .header("Authorization", "Bearer not-a-token")
            .send()
            .await;
        assert_eq!(response.0.status(), StatusCode::UNAUTHORIZED);
        assert!(response
            .0
            .headers()
            .get(header::WWW_AUTHENTICATE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.contains("invalid_token")));
    }

    #[tokio::test]
    async fn a_missing_token_is_a_401_and_scope_check_is_separate() {
        use iron_auth_core::Authorizer;

        let (auth, raw) = state().await;
        let principal = auth
            .authenticate(Credential::Bearer(&raw), &AuthContext::new())
            .await
            .unwrap();
        let Decision::Allow(principal) = principal else {
            panic!("a valid token must allow");
        };
        assert!(matches!(
            auth.authorize(&principal, &AuthContext::requiring_scope("posts:read")),
            Decision::Allow(_)
        ));
        let denied = auth.authorize(&principal, &AuthContext::requiring_scope("posts:write"));
        let Decision::Deny(challenge) = denied else {
            panic!("a missing scope must deny");
        };
        assert_eq!(challenge.kind, ChallengeKind::InsufficientScope);

        let app = Route::new().at("/me", get(me)).data(auth);
        let client = TestClient::new(app);
        let response = client.get("/me").send().await;
        assert_eq!(response.0.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn bridge_loads_without_writing_and_commits_changed_keys() {
        let session = PoemSession::default();
        let bridge = Bridge::read_for(&session, "/auth").unwrap();
        bridge.commit(&session).unwrap();
        assert_eq!(session.status(), SessionStatus::Unchanged);
        assert!(session.entries().is_empty());

        let mut bridge = Bridge::load_for(&session, "/auth").unwrap();
        assert!(session.entries().is_empty());
        bridge.set("auth.user", "one".to_string()).await.unwrap();
        bridge.commit(&session).unwrap();
        assert_eq!(session.status(), SessionStatus::Changed);
        let entries = session.entries();
        assert_eq!(entries.get("auth.user"), Some(&serde_json::json!("one")));
        assert!(entries.keys().any(|key| key.starts_with(ANON_CSRF_PREFIX)));
    }

    #[tokio::test]
    async fn bridge_regenerate_and_destroy_follow_the_host_session() {
        let session = PoemSession::default();
        session.set("app::note", "kept");
        let mut bridge = Bridge::read_for(&session, "/auth").unwrap();
        bridge.regenerate().await.unwrap();
        bridge.commit(&session).unwrap();
        assert_eq!(session.status(), SessionStatus::Renewed);
        assert_eq!(
            session.entries().get("app::note"),
            Some(&serde_json::json!("kept"))
        );

        let mut bridge = Bridge::read_for(&session, "/auth").unwrap();
        bridge.destroy().await.unwrap();
        bridge.commit(&session).unwrap();
        assert_eq!(session.status(), SessionStatus::Purged);
        assert!(session.entries().is_empty());
    }
}
