//! Native Actix Web adapter for `iron-auth-core`.
//!
//! Actix keeps its own request, body and rejection types. This crate does not
//! invent a universal middleware trait: it reads the native `Authorization`
//! header for bearer principals, or mounts the full browser-route scope that
//! translates an Actix request into the core's neutral [`RequestData`], bridges
//! the host `actix-session` session to the core [`Session`] trait, calls
//! [`Auth::handle`], and renders the neutral reply as an Actix response.
//!
//! Two surfaces are exported:
//!
//! * [`scope`] mounts every auth route below `AuthConfig::path_prefix` with
//!   HTML pages, forms, CSRF, cookies, TOTP, reset and JSON replies. The host
//!   must install `actix-session` middleware with the same cookie name as
//!   `CookieConfig::session_name`.
//! * [`Authenticated`], [`principal_middleware`] and [`ActixAuth`] keep the
//!   native bearer/principal seam for API routes.
//!
//! [`CurrentUser`] is the application-route extractor over the host session.

use std::collections::BTreeMap;
use std::fmt;
use std::future::{ready, Future};
use std::pin::Pin;

use actix_session::{Session as ActixSession, SessionExt};
use actix_web::body::MessageBody;
use actix_web::dev::{Payload, ServiceResponse};
use actix_web::http::header;
use actix_web::http::StatusCode as ActixStatus;
use actix_web::middleware::Next;
use actix_web::web;
use actix_web::{FromRequest, HttpMessage, HttpRequest, HttpResponse, ResponseError};
use futures_util::StreamExt;
use http::{StatusCode, Uri};
use iron_auth_core::{
    AssuranceLevel, Auth, AuthContext, AuthError, Authenticator, Authorizer, Challenge, Credential,
    Decision, Principal, PublicUser, Reply, RequestData, Session, SessionError, MAX_REQUEST_BODY,
};
use iron_auth_http::ResponseParts;
use uuid::Uuid;

const ANON_CSRF_PREFIX: &str = "auth.csrf_token.";

fn anon_csrf_key(scope: &str) -> String {
    format!("{ANON_CSRF_PREFIX}{scope}")
}

/// Actix application state for the semantic auth service.
#[derive(Clone)]
pub struct ActixAuth {
    auth: Auth,
}

impl ActixAuth {
    /// Wrap an auth service for an Actix application.
    pub fn new(auth: Auth) -> Self {
        ActixAuth { auth }
    }

    /// The wrapped core service.
    pub fn auth(&self) -> &Auth {
        &self.auth
    }

    /// Authenticate a raw bearer token without an HTTP request.
    pub async fn authenticate_bearer(
        &self,
        raw: &str,
        context: &AuthContext,
    ) -> Result<Principal, AuthFailure> {
        match self
            .auth
            .authenticate(Credential::Bearer(raw), context)
            .await
        {
            Ok(Decision::Allow(principal)) => Ok(principal),
            Ok(Decision::Deny(challenge)) | Ok(Decision::StepUp(challenge)) => {
                Err(AuthFailure::new(challenge))
            }
            Err(error) => Err(AuthFailure::new(Challenge::from_error(&error))),
        }
    }

    /// Check an already-extracted principal against one scope.
    pub fn authorize(&self, principal: &Principal, scope: &str) -> Result<(), AuthFailure> {
        match self
            .auth
            .authorize(principal, &AuthContext::requiring_scope(scope))
        {
            Decision::Allow(_) => Ok(()),
            Decision::Deny(challenge) | Decision::StepUp(challenge) => {
                Err(AuthFailure::new(challenge))
            }
        }
    }
}

/// Mount every auth route below `AuthConfig::path_prefix`.
///
/// The host mounts the returned scope at `/` with `service(scope(auth))` and
/// wraps the application with `actix-session` middleware whose cookie name
/// matches `CookieConfig::session_name`:
///
/// ```no_run
/// use actix_session::{storage::MemorySessionStore, SessionMiddleware};
/// use actix_web::cookie::Key;
/// use actix_web::{web, App};
/// use iron_auth_actix::{scope, ActixAuth};
/// # use iron_auth_core::{Auth, AuthConfig, CookieConfig, MemoryStore};
/// # use std::sync::Arc;
/// # fn build(auth: Auth) -> App<impl actix_web::dev::ServiceFactory<
/// #     actix_web::dev::ServiceRequest,
/// #     Config = (),
/// #     Response = actix_web::dev::ServiceResponse,
/// #     Error = actix_web::Error,
/// #     InitError = (),
/// # >> {
/// # let key = Key::generate();
/// # let sessions = SessionMiddleware::builder(MemorySessionStore::new(), key)
/// #     .cookie_name("_auth_session".to_string())
/// #     .cookie_secure(false)
/// #     .build();
/// App::new()
///     .app_data(web::Data::new(ActixAuth::new(auth.clone())))
///     .wrap(sessions)
///     .service(scope(auth))
/// # }
/// ```
///
/// The scope uses the same core service and `iron-auth-http` response parts as
/// the Axum adapter: statuses, redirects, HTML, JSON, CSRF, cookies, security
/// headers, `HEAD` body suppression and the 64 KiB body cap match.
pub fn scope(auth: Auth) -> actix_web::Scope {
    let prefix = auth.config().path_prefix.clone();
    web::scope(&prefix)
        .app_data(web::Data::new(ActixAuth::new(auth)))
        .default_service(web::route().to(dispatch))
}

/// Read the current user from a host `actix-session` session.
///
/// This is the application-route convenience. The core remains the only place
/// that decides whether the session is valid.
pub async fn current_user(
    auth: &Auth,
    session: &ActixSession,
) -> Result<Option<PublicUser>, AuthError> {
    let bridge = Bridge::read_for(session, &auth.config().scope).map_err(|_| session_error())?;
    auth.current_user(&bridge).await
}

/// The current user of the host session, for application route handlers.
///
/// The extractor reads `web::Data<ActixAuth>` application data and the session
/// installed by `actix-session` middleware. A missing state, a session read
/// failure or an unavailable auth backend is a native [`AuthFailure`], never a
/// silent anonymous session.
#[derive(Debug, Clone)]
pub struct CurrentUser(pub Option<PublicUser>);

impl CurrentUser {
    /// The signed-in user, when there is one.
    pub fn user(&self) -> Option<&PublicUser> {
        self.0.as_ref()
    }
}

impl FromRequest for CurrentUser {
    type Error = AuthFailure;
    type Future = Pin<Box<dyn Future<Output = Result<Self, Self::Error>>>>;

    fn from_request(request: &HttpRequest, _payload: &mut Payload) -> Self::Future {
        let Some(state) = request.app_data::<web::Data<ActixAuth>>().cloned() else {
            return Box::pin(ready(Err(AuthFailure::new(
                Challenge::backend_unavailable(),
            ))));
        };
        let session = request.get_session();
        Box::pin(async move {
            let bridge = Bridge::read_for(&session, &state.auth.config().scope)
                .map_err(|_| AuthFailure::new(Challenge::backend_unavailable()))?;
            let user = state
                .auth
                .current_user(&bridge)
                .await
                .map_err(|error| AuthFailure::new(Challenge::from_error(&error)))?;
            Ok(CurrentUser(user))
        })
    }
}

async fn dispatch(request: HttpRequest, payload: web::Payload) -> HttpResponse {
    let Some(state) = request.app_data::<web::Data<ActixAuth>>().cloned() else {
        return actix_response(ResponseParts::from_challenge(
            &Challenge::backend_unavailable(),
            false,
        ));
    };
    let auth = &state.auth;
    let session = request.get_session();
    let head = request.method() == actix_web::http::Method::HEAD;
    let bytes = match read_body(payload).await {
        Ok(bytes) => bytes,
        Err(()) => {
            return text_response(StatusCode::PAYLOAD_TOO_LARGE, "Request body is too large.")
        }
    };
    let parts = match request_parts(&request) {
        Ok(parts) => parts,
        Err(status) => {
            return text_response(status, status.canonical_reason().unwrap_or("Bad request."))
        }
    };
    let client = client_ip(&request, &parts, auth.config().trust_proxy_headers);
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

async fn read_body(mut payload: web::Payload) -> Result<Vec<u8>, ()> {
    let mut body = Vec::new();
    while let Some(chunk) = payload.next().await {
        let chunk = chunk.map_err(|_| ())?;
        if body.len() + chunk.len() > MAX_REQUEST_BODY {
            return Err(());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn request_parts(request: &HttpRequest) -> Result<http::request::Parts, StatusCode> {
    let method = http::Method::from_bytes(request.method().as_str().as_bytes())
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    let path = request.path();
    let query = request.query_string();
    let target = if query.is_empty() {
        path.to_string()
    } else {
        format!("{path}?{query}")
    };
    let uri: Uri = target.parse().map_err(|_| StatusCode::BAD_REQUEST)?;
    let mut headers = http::HeaderMap::new();
    for (name, value) in request.headers() {
        let Ok(name) = http::HeaderName::from_bytes(name.as_str().as_bytes()) else {
            continue;
        };
        let Ok(value) = http::HeaderValue::from_bytes(value.as_bytes()) else {
            continue;
        };
        headers.append(name, value);
    }
    let built = http::Request::builder()
        .method(method)
        .uri(uri)
        .body(())
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    let (mut parts, ()) = built.into_parts();
    parts.headers = headers;
    Ok(parts)
}

fn client_ip(
    request: &HttpRequest,
    parts: &http::request::Parts,
    trust_proxy_headers: bool,
) -> Option<String> {
    let peer = request.peer_addr().map(|address| address.ip().to_string());
    if trust_proxy_headers {
        RequestData::forwarded_client_ip(&parts.headers).or(peer)
    } else {
        peer
    }
}

fn into_response(reply: Reply, head: bool) -> HttpResponse {
    match ResponseParts::from_reply(reply, head) {
        Ok(parts) => actix_response(parts),
        Err(_) => text_response(StatusCode::INTERNAL_SERVER_ERROR, "Response error."),
    }
}

fn text_response(status: StatusCode, message: &'static str) -> HttpResponse {
    actix_response(ResponseParts::text(status, message))
}

fn actix_response(parts: ResponseParts) -> HttpResponse {
    let (status, headers, body) = parts.into_parts();
    let mut response = HttpResponse::build(actix_status(status));
    for (name, value) in headers.iter() {
        if let (Ok(name), Ok(value)) = (
            header::HeaderName::from_bytes(name.as_str().as_bytes()),
            header::HeaderValue::from_bytes(value.as_bytes()),
        ) {
            response.append_header((name, value));
        }
    }
    response.body(body)
}

fn session_error() -> AuthError {
    AuthError::new(StatusCode::INTERNAL_SERVER_ERROR, "Session is unavailable.")
}

fn new_csrf() -> String {
    Uuid::new_v4().simple().to_string()
}

/// The bridge from `actix-session` to the core session contract.
///
/// `actix_session::Session` is `Rc`-based and not `Send`, while the core
/// session trait is `Send + Sync`. The bridge snapshots the session entries
/// into an owned map, serves the core from that map, and commits only the
/// changed keys back to the host session. Non-string application keys survive
/// untouched.
struct Bridge {
    original: BTreeMap<String, serde_json::Value>,
    values: BTreeMap<String, serde_json::Value>,
    csrf_key: String,
    csrf: String,
    regenerated: bool,
    destroyed: bool,
}

impl Bridge {
    fn snapshot(session: &ActixSession) -> BTreeMap<String, serde_json::Value> {
        session
            .entries()
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect()
    }

    fn read_for(session: &ActixSession, scope: &str) -> Result<Self, SessionError> {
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

    fn load_for(session: &ActixSession, scope: &str) -> Result<Self, SessionError> {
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

    fn commit(self, session: &ActixSession) -> Result<(), SessionError> {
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
                session
                    .insert(key.clone(), value.clone())
                    .map_err(backend)?;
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

fn backend(error: impl fmt::Display) -> SessionError {
    SessionError::Backend(error.to_string())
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

/// A native Actix rejection built from a semantic challenge.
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
    fn status_code(&self) -> ActixStatus {
        actix_status(ResponseParts::challenge_status(self.challenge.kind))
    }

    fn error_response(&self) -> HttpResponse {
        actix_response(ResponseParts::from_challenge(&self.challenge, false))
    }
}

impl FromRequest for Authenticated {
    type Error = AuthFailure;
    type Future = Pin<Box<dyn Future<Output = Result<Self, Self::Error>>>>;

    fn from_request(request: &HttpRequest, _payload: &mut Payload) -> Self::Future {
        if let Some(principal) = request.extensions().get::<Principal>() {
            return Box::pin(ready(Ok(Authenticated(principal.clone()))));
        }
        let Some(state) = request.app_data::<web::Data<ActixAuth>>().cloned() else {
            return Box::pin(ready(Err(AuthFailure::new(
                Challenge::backend_unavailable(),
            ))));
        };
        let Some(raw) = bearer_value(request) else {
            return Box::pin(ready(Err(AuthFailure::new(Challenge::missing()))));
        };
        Box::pin(async move {
            let principal = state.authenticate_bearer(&raw, &AuthContext::new()).await?;
            Ok(Authenticated(principal))
        })
    }
}

/// Native Actix middleware that turns a bearer token into request extensions.
///
/// A request without an `Authorization` header continues unchanged, so a
/// public route can coexist with a protected one. A bad header is rejected
/// before the handler runs. Install it with `App::wrap_fn` or
/// `actix_web::middleware::from_fn`; the extractor remains the typed surface.
pub async fn principal_middleware<B>(
    request: actix_web::dev::ServiceRequest,
    next: Next<B>,
) -> Result<ServiceResponse<B>, actix_web::Error>
where
    B: MessageBody + 'static,
{
    let Some(raw) = bearer_value(request.request()) else {
        return next.call(request).await;
    };
    let Some(state) = request.app_data::<web::Data<ActixAuth>>().cloned() else {
        return Err(AuthFailure::new(Challenge::backend_unavailable()).into());
    };
    let principal = state.authenticate_bearer(&raw, &AuthContext::new()).await?;
    request.extensions_mut().insert(principal);
    next.call(request).await
}

fn bearer_value(request: &HttpRequest) -> Option<String> {
    let value = request
        .headers()
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?;
    let (scheme, token) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let token = token.trim();
    (!token.is_empty()).then(|| token.to_string())
}

fn actix_status(status: StatusCode) -> ActixStatus {
    ActixStatus::from_u16(status.as_u16()).unwrap_or(ActixStatus::INTERNAL_SERVER_ERROR)
}

#[cfg(test)]
mod tests {
    use super::*;
    use actix_web::test;
    use actix_web::{web, App};
    use iron_auth_core::{AuthConfig, AuthStore, ChallengeKind, CookieConfig, MemoryStore};
    use std::sync::Arc;
    use std::time::Duration;

    async fn state() -> (ActixAuth, String) {
        let store = Arc::new(MemoryStore::new());
        let auth = Auth::new(
            store as Arc<dyn AuthStore>,
            AuthConfig::default(),
            CookieConfig::default(),
        )
        .unwrap();
        let user = auth
            .register(
                "actix@example.com",
                "correct horse battery staple",
                "correct horse battery staple",
            )
            .await
            .unwrap();
        let token = auth
            .issue_api_token_with_scopes(
                user.id,
                "actix-test",
                Duration::from_secs(3_600),
                &["posts:read".to_string()],
            )
            .await
            .unwrap();
        (ActixAuth::new(auth), token.raw)
    }

    #[actix_web::test]
    async fn a_bearer_token_becomes_a_typed_principal() {
        let (state, raw) = state().await;
        let app = test::init_service(App::new().app_data(web::Data::new(state)).route(
            "/me",
            web::get().to(|user: Authenticated| async move {
                format!("{} {}", user.principal().subject, user.assurance() as u8)
            }),
        ))
        .await;

        let request = test::TestRequest::get()
            .uri("/me")
            .insert_header(("Authorization", format!("Bearer {raw}")))
            .to_request();
        let response = test::call_service(&app, request).await;
        assert!(response.status().is_success());
        let body = test::read_body(response).await;
        assert_eq!(body, "1 0");
    }

    #[actix_web::test]
    async fn a_bad_token_is_a_native_401_with_a_challenge_header() {
        let (state, _) = state().await;
        let app = test::init_service(
            App::new()
                .app_data(web::Data::new(state))
                .route("/me", web::get().to(|_: Authenticated| async { "ok" })),
        )
        .await;

        let request = test::TestRequest::get()
            .uri("/me")
            .insert_header(("Authorization", "Bearer not-a-token"))
            .to_request();
        let response = test::call_service(&app, request).await;
        assert_eq!(response.status(), ActixStatus::UNAUTHORIZED);
        assert!(response
            .headers()
            .get(header::WWW_AUTHENTICATE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.contains("invalid_token")));
    }

    #[actix_web::test]
    async fn middleware_inserts_a_principal_for_the_extractor() {
        let (state, raw) = state().await;
        let app = test::init_service(
            App::new()
                .app_data(web::Data::new(state))
                .wrap(actix_web::middleware::from_fn(principal_middleware))
                .route(
                    "/me",
                    web::get().to(|user: Authenticated| async move {
                        user.principal().subject.to_string()
                    }),
                ),
        )
        .await;

        let request = test::TestRequest::get()
            .uri("/me")
            .insert_header(("Authorization", format!("Bearer {raw}")))
            .to_request();
        let response = test::call_service(&app, request).await;
        assert!(response.status().is_success());
        let body = test::read_body(response).await;
        assert_eq!(body, "1");
    }

    #[actix_web::test]
    async fn a_missing_token_is_a_401_and_scope_check_is_separate() {
        let (state, raw) = state().await;
        let principal = state
            .authenticate_bearer(&raw, &AuthContext::new())
            .await
            .unwrap();
        assert!(state.authorize(&principal, "posts:read").is_ok());
        assert_eq!(
            state
                .authorize(&principal, "posts:write")
                .unwrap_err()
                .challenge()
                .kind,
            ChallengeKind::InsufficientScope
        );

        let app = test::init_service(
            App::new()
                .app_data(web::Data::new(state))
                .route("/me", web::get().to(|_: Authenticated| async { "ok" })),
        )
        .await;
        let response =
            test::call_service(&app, test::TestRequest::get().uri("/me").to_request()).await;
        assert_eq!(response.status(), ActixStatus::UNAUTHORIZED);
    }
}
