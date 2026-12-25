//! Native Rocket adapter for `iron-auth-core`.
//!
//! Rocket keeps its own request, body, guard and response types. This crate
//! does not invent a universal middleware trait: it mounts the full browser
//! auth surface as a set of Rocket routes below `AuthConfig::path_prefix`,
//! translates a Rocket request into the core's neutral [`RequestData`], bridges
//! the adapter's server-side session store to the core [`Session`] trait, calls
//! [`Auth::handle`], and renders the neutral reply through `iron-auth-http`.
//!
//! Two surfaces are exported:
//!
//! * [`routes`] (and the [`route`] alias) mounts every auth route below
//!   `AuthConfig::path_prefix` with HTML pages, forms, CSRF, cookies, TOTP,
//!   reset and JSON replies. The host attaches [`Fairing`] for the default
//!   server-side session store, or manages its own [`RocketSessions`]. The
//!   session cookie name comes from `CookieConfig::session_name`.
//! * [`CurrentUser`], [`Authenticated`], [`AuthFailure`] and [`current_user`]
//!   are the native request guards and helper for application routes, plus the
//!   bearer/principal seam for API routes.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::io::Cursor;
use std::sync::{Arc, Mutex};

use http::{header, StatusCode, Uri};
use iron_auth_core::{
    AssuranceLevel, Auth, AuthContext, AuthError, Authenticator, Challenge, Credential, Decision,
    Principal, PublicUser, Reply, RequestData, Session, SessionError, MAX_REQUEST_BODY,
};
use iron_auth_http::ResponseParts;
use rocket::data::{Data, ToByteUnit};
use rocket::fairing::{Fairing as RocketFairing, Info, Kind};
use rocket::http::{Cookie, CookieJar, Method as RocketMethod, SameSite, Status};
use rocket::outcome::Outcome as RocketOutcome;
use rocket::request::{self, FromRequest, Request};
use rocket::response::{Responder, Response};
use rocket::route::{Handler, Outcome as RouteOutcome};
use rocket::{Build, Rocket, Route};
use uuid::Uuid;

const ANON_CSRF_PREFIX: &str = "auth.csrf_token.";

fn anon_csrf_key(scope: &str) -> String {
    format!("{ANON_CSRF_PREFIX}{scope}")
}

/// Server-side session storage for the Rocket adapter.
///
/// The adapter keys the store by an opaque session id carried in a Rocket
/// private cookie. The cookie value is encrypted and authenticated by Rocket;
/// the session data stays on the server, so a sign-out or rotation can remove
/// it.
#[async_trait::async_trait]
pub trait SessionStore: Send + Sync {
    /// Load the entries of one session, when it exists.
    async fn load(
        &self,
        id: &str,
    ) -> Result<Option<BTreeMap<String, serde_json::Value>>, SessionError>;

    /// Replace the entries of one session.
    async fn save(
        &self,
        id: &str,
        entries: &BTreeMap<String, serde_json::Value>,
    ) -> Result<(), SessionError>;

    /// Remove one session.
    async fn remove(&self, id: &str) -> Result<(), SessionError>;
}

/// A process-local session store for tests, demos and single-process hosts.
#[derive(Debug, Default)]
pub struct MemorySessionStore {
    entries: Mutex<HashMap<String, BTreeMap<String, serde_json::Value>>>,
}

impl MemorySessionStore {
    /// Create an empty store.
    pub fn new() -> Self {
        MemorySessionStore::default()
    }

    fn lock(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<String, BTreeMap<String, serde_json::Value>>> {
        self.entries
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }
}

#[async_trait::async_trait]
impl SessionStore for MemorySessionStore {
    async fn load(
        &self,
        id: &str,
    ) -> Result<Option<BTreeMap<String, serde_json::Value>>, SessionError> {
        Ok(self.lock().get(id).cloned())
    }

    async fn save(
        &self,
        id: &str,
        entries: &BTreeMap<String, serde_json::Value>,
    ) -> Result<(), SessionError> {
        self.lock().insert(id.to_string(), entries.clone());
        Ok(())
    }

    async fn remove(&self, id: &str) -> Result<(), SessionError> {
        self.lock().remove(id);
        Ok(())
    }
}

/// The managed Rocket state that holds the adapter's session store.
#[derive(Clone)]
pub struct RocketSessions {
    store: Arc<dyn SessionStore>,
}

impl RocketSessions {
    /// Wrap a custom session store.
    pub fn new<S: SessionStore + 'static>(store: S) -> Self {
        RocketSessions {
            store: Arc::new(store),
        }
    }

    /// Wrap a shared session store.
    pub fn from_arc(store: Arc<dyn SessionStore>) -> Self {
        RocketSessions { store }
    }

    /// Use a new process-local memory store.
    pub fn memory() -> Self {
        RocketSessions::new(MemorySessionStore::new())
    }
}

impl fmt::Debug for RocketSessions {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("RocketSessions")
    }
}

/// The Rocket fairing that installs a default session store when the
/// application did not manage one.
///
/// Attach it after `.manage(auth)` and mount [`routes`] at `/`:
///
/// ```no_run
/// use iron_auth_core::{Auth, AuthConfig, CookieConfig, MemoryStore};
/// use iron_auth_rocket::{routes, Fairing};
/// use std::sync::Arc;
///
/// # fn build(auth: Auth) -> impl Sized {
/// rocket::build()
///     .manage(auth.clone())
///     .attach(Fairing)
///     .mount("/", routes(auth))
/// # }
/// ```
///
/// Hosts with a shared store call `.manage(RocketSessions::new(store))`
/// before attaching the fairing; the fairing keeps the managed store.
#[derive(Debug, Clone, Copy, Default)]
pub struct Fairing;

#[rocket::async_trait]
impl RocketFairing for Fairing {
    fn info(&self) -> Info {
        Info {
            name: "iron-auth-rocket",
            kind: Kind::Ignite,
        }
    }

    async fn on_ignite(&self, rocket: Rocket<Build>) -> rocket::fairing::Result {
        if rocket.state::<RocketSessions>().is_none() {
            Ok(rocket.manage(RocketSessions::memory()))
        } else {
            Ok(rocket)
        }
    }
}

/// Mount every auth route below `AuthConfig::path_prefix`.
///
/// The returned routes include `AuthConfig::path_prefix` and are mounted at
/// `/` in Rocket (`mount("/", routes(auth))`). The host manages `Auth`
/// (`.manage(auth.clone())`) so application guards can read it, and attaches
/// [`Fairing`] for the default session store:
///
/// ```no_run
/// use iron_auth_core::{Auth, AuthConfig, CookieConfig, MemoryStore};
/// use iron_auth_rocket::{routes, Fairing};
/// use std::sync::Arc;
///
/// # fn build(auth: Auth) -> impl Sized {
/// rocket::build()
///     .manage(auth.clone())
///     .attach(Fairing)
///     .mount("/", routes(auth))
/// # }
/// ```
///
/// Statuses, redirects, HTML, JSON, CSRF, cookies, security headers, `HEAD`
/// and the 64 KiB body cap use the same core service and `iron-auth-http`
/// response parts as the Axum, Actix and Poem adapters.
pub fn routes(auth: Auth) -> Vec<Route> {
    let prefix = auth.config().path_prefix.trim_end_matches('/');
    let (exact, wildcard) = if prefix.is_empty() {
        ("/".to_string(), "/<path..>".to_string())
    } else {
        (prefix.to_string(), format!("{prefix}/<path..>"))
    };
    let handler = AuthHandler { auth };
    let methods = [
        RocketMethod::Get,
        RocketMethod::Head,
        RocketMethod::Post,
        RocketMethod::Put,
        RocketMethod::Patch,
        RocketMethod::Delete,
        RocketMethod::Options,
    ];
    let mut routes = Vec::with_capacity(methods.len() * 2);
    for method in methods {
        routes.push(Route::new(method, &exact, handler.clone()));
        routes.push(Route::new(method, &wildcard, handler.clone()));
    }
    routes
}

/// Alias for [`routes`], matching the single-entry shape of the other adapters.
pub fn route(auth: Auth) -> Vec<Route> {
    routes(auth)
}

/// Read the current user from a Rocket cookie jar and session state.
///
/// This is the application-route convenience. The core remains the only place
/// that decides whether the session is valid. In a handler use the built-in
/// `&CookieJar` guard and the managed [`RocketSessions`] state (for example
/// `sessions: &rocket::State<RocketSessions>`).
pub async fn current_user(
    auth: &Auth,
    jar: &CookieJar<'_>,
    sessions: Option<&RocketSessions>,
) -> Result<Option<PublicUser>, AuthError> {
    let bridge = Bridge::read_for(
        &auth.cookies().session_name,
        jar,
        sessions,
        &auth.config().scope,
    )
    .await
    .map_err(|_| session_error())?;
    auth.current_user(&bridge).await
}

/// Read one application value from the adapter session for this request.
///
/// This is the small application-facing seam over the same server-side store
/// the auth routes use. Non-auth keys survive auth sign-in, rotation and
/// sign-out.
pub async fn session_get(
    auth: &Auth,
    jar: &CookieJar<'_>,
    sessions: Option<&RocketSessions>,
    key: &str,
) -> Result<Option<String>, SessionError> {
    let bridge = Bridge::read_for(
        &auth.cookies().session_name,
        jar,
        sessions,
        &auth.config().scope,
    )
    .await?;
    Session::get(&bridge, key).await
}

/// Set or remove one application value in the adapter session for this
/// request.
///
/// Pass `None` to remove the key. The change is saved and the session cookie
/// is emitted on the response when the store is installed.
pub async fn session_set(
    auth: &Auth,
    jar: &CookieJar<'_>,
    sessions: Option<&RocketSessions>,
    key: &str,
    value: Option<&str>,
) -> Result<(), SessionError> {
    let mut bridge = Bridge::read_for(
        &auth.cookies().session_name,
        jar,
        sessions,
        &auth.config().scope,
    )
    .await?;
    match value {
        Some(value) => Session::set(&mut bridge, key, value.to_string()).await?,
        None => {
            Session::remove(&mut bridge, key).await?;
        }
    }
    bridge.commit(jar).await
}

/// The current user of the host session, for application route handlers.
///
/// The guard reads the `Auth` managed with `.manage(auth)` and the session
/// installed by [`Fairing`] or by a managed [`RocketSessions`]. A missing
/// state, a session read failure or an unavailable auth backend is a native
/// [`AuthFailure`], never a silent anonymous session.
#[derive(Debug, Clone)]
pub struct CurrentUser(pub Option<PublicUser>);

impl CurrentUser {
    /// The signed-in user, when there is one.
    pub fn user(&self) -> Option<&PublicUser> {
        self.0.as_ref()
    }
}

#[rocket::async_trait]
impl<'r> FromRequest<'r> for CurrentUser {
    type Error = AuthFailure;

    async fn from_request(request: &'r Request<'_>) -> request::Outcome<Self, Self::Error> {
        let Some(auth) = request.rocket().state::<Auth>() else {
            return RocketOutcome::Error((
                rocket_status(StatusCode::SERVICE_UNAVAILABLE),
                AuthFailure::new(Challenge::backend_unavailable()),
            ));
        };
        let sessions = request.rocket().state::<RocketSessions>();
        let bridge = match Bridge::read_for(
            &auth.cookies().session_name,
            request.cookies(),
            sessions,
            &auth.config().scope,
        )
        .await
        {
            Ok(bridge) => bridge,
            Err(_) => {
                return RocketOutcome::Error((
                    rocket_status(StatusCode::SERVICE_UNAVAILABLE),
                    AuthFailure::new(Challenge::backend_unavailable()),
                ))
            }
        };
        match auth.current_user(&bridge).await {
            Ok(user) => RocketOutcome::Success(CurrentUser(user)),
            Err(error) => {
                let challenge = Challenge::from_error(&error);
                RocketOutcome::Error((
                    rocket_status(ResponseParts::challenge_status(challenge.kind)),
                    AuthFailure::new(challenge),
                ))
            }
        }
    }
}

#[derive(Clone)]
struct AuthHandler {
    auth: Auth,
}

#[rocket::async_trait]
impl Handler for AuthHandler {
    async fn handle<'r>(&self, request: &'r Request<'_>, data: Data<'r>) -> RouteOutcome<'r> {
        RocketOutcome::Success(dispatch(&self.auth, request, data).await)
    }
}

async fn dispatch<'r>(auth: &Auth, request: &'r Request<'_>, data: Data<'r>) -> Response<'r> {
    let head = request.method() == RocketMethod::Head;
    let parts = match request_parts(request) {
        Ok(parts) => parts,
        Err(status) => {
            return text_response(status, status.canonical_reason().unwrap_or("Bad request."))
        }
    };
    let client = client_ip(request, &parts, auth.config().trust_proxy_headers);
    let bytes = match read_body(data).await {
        Ok(bytes) => bytes,
        Err(()) => {
            return text_response(StatusCode::PAYLOAD_TOO_LARGE, "Request body is too large.")
        }
    };
    let request_data = match RequestData::parse_with_client_ip(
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

    let sessions = request.rocket().state::<RocketSessions>();
    let session_name = auth.cookies().session_name.as_str();
    let mut bridge = match Bridge::load_for(
        session_name,
        request.cookies(),
        sessions,
        &auth.config().scope,
    )
    .await
    {
        Ok(bridge) => bridge,
        Err(_) => {
            return text_response(StatusCode::INTERNAL_SERVER_ERROR, "Session is unavailable.")
        }
    };
    let reply = auth.handle(request_data, &mut bridge).await;
    if bridge.commit(request.cookies()).await.is_err() {
        return text_response(StatusCode::INTERNAL_SERVER_ERROR, "Session is unavailable.");
    }
    into_response(reply, head)
}

async fn read_body(data: Data<'_>) -> Result<Vec<u8>, ()> {
    let capped = data
        .open((MAX_REQUEST_BODY as u64).bytes())
        .into_bytes()
        .await
        .map_err(|_| ())?;
    if !capped.is_complete() {
        return Err(());
    }
    Ok(capped.into_inner())
}

fn request_parts(req: &Request<'_>) -> Result<http::request::Parts, StatusCode> {
    let method = http::Method::from_bytes(req.method().as_str().as_bytes())
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    let path = req.uri().path().as_str();
    let target = match req.uri().query() {
        Some(query) if !query.as_str().is_empty() => format!("{path}?{}", query.as_str()),
        _ => path.to_string(),
    };
    let uri: Uri = target.parse().map_err(|_| StatusCode::BAD_REQUEST)?;
    let mut headers = http::HeaderMap::new();
    for value in req.headers().iter() {
        let Ok(name) = http::HeaderName::from_bytes(value.name.as_str().as_bytes()) else {
            continue;
        };
        let Ok(value) = http::HeaderValue::from_str(value.value.as_ref()) else {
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
    req: &Request<'_>,
    parts: &http::request::Parts,
    trust_proxy_headers: bool,
) -> Option<String> {
    let peer = req.remote().map(|address| address.ip().to_string());
    if trust_proxy_headers {
        RequestData::forwarded_client_ip(&parts.headers).or(peer)
    } else {
        peer
    }
}

fn into_response<'r>(reply: Reply, head: bool) -> Response<'r> {
    match ResponseParts::from_reply(reply, head) {
        Ok(parts) => rocket_response(parts),
        Err(_) => text_response(StatusCode::INTERNAL_SERVER_ERROR, "Response error."),
    }
}

fn text_response<'r>(status: StatusCode, message: &'static str) -> Response<'r> {
    rocket_response(ResponseParts::text(status, message))
}

fn rocket_response<'r>(parts: ResponseParts) -> Response<'r> {
    let (status, headers, body) = parts.into_parts();
    let mut builder = Response::build();
    builder.status(rocket_status(status));
    for (name, value) in headers.iter() {
        if let Ok(value) = value.to_str() {
            builder.raw_header_adjoin(name.as_str().to_string(), value.to_string());
        }
    }
    if !body.is_empty() {
        builder.sized_body(body.len(), Cursor::new(body));
    }
    builder.finalize()
}

fn rocket_status(status: StatusCode) -> Status {
    Status::new(status.as_u16())
}

fn session_error() -> AuthError {
    AuthError::new(StatusCode::INTERNAL_SERVER_ERROR, "Session is unavailable.")
}

fn new_csrf() -> String {
    Uuid::new_v4().simple().to_string()
}

/// The bridge from the adapter's server-side store to the core session
/// contract.
///
/// The bridge snapshots the session entries into an owned map, serves the core
/// from that map, and commits only the changed keys back to the store. Non-auth
/// application entries survive untouched.
struct Bridge {
    sessions: Option<RocketSessions>,
    session_name: String,
    session_id: Option<String>,
    original: BTreeMap<String, serde_json::Value>,
    values: BTreeMap<String, serde_json::Value>,
    csrf_key: String,
    csrf: String,
    regenerated: bool,
    destroyed: bool,
}

impl Bridge {
    async fn read_for<'r>(
        session_name: &str,
        jar: &CookieJar<'r>,
        sessions: Option<&RocketSessions>,
        scope: &str,
    ) -> Result<Self, SessionError> {
        let sessions = sessions.cloned();
        let (session_id, original) = match (&sessions, session_id(jar, session_name)) {
            (Some(sessions), Some(id)) => match sessions.store.load(&id).await? {
                Some(entries) => (Some(id), entries),
                None => (None, BTreeMap::new()),
            },
            _ => (None, BTreeMap::new()),
        };
        let csrf_key = anon_csrf_key(scope);
        let csrf = original
            .get(&csrf_key)
            .and_then(serde_json::Value::as_str)
            .filter(|token| !token.is_empty())
            .unwrap_or_default()
            .to_string();
        let values = original.clone();
        Ok(Bridge {
            sessions,
            session_name: session_name.to_string(),
            session_id,
            original,
            values,
            csrf_key,
            csrf,
            regenerated: false,
            destroyed: false,
        })
    }

    async fn load_for<'r>(
        session_name: &str,
        jar: &CookieJar<'r>,
        sessions: Option<&RocketSessions>,
        scope: &str,
    ) -> Result<Self, SessionError> {
        let mut bridge = Self::read_for(session_name, jar, sessions, scope).await?;
        if bridge.csrf.is_empty() {
            let csrf = new_csrf();
            bridge.csrf = csrf.clone();
            bridge
                .values
                .insert(bridge.csrf_key.clone(), serde_json::Value::String(csrf));
        }
        Ok(bridge)
    }

    async fn commit(self, jar: &CookieJar<'_>) -> Result<(), SessionError> {
        let Some(sessions) = self.sessions else {
            return Ok(());
        };
        if self.destroyed {
            if let Some(id) = self.session_id {
                sessions.store.remove(&id).await?;
            }
            remove_session_cookie(jar, &self.session_name);
            return Ok(());
        }
        let changed = self.values != self.original || self.regenerated;
        if !changed {
            return Ok(());
        }
        let id = if self.regenerated || self.session_id.is_none() {
            new_session_id()
        } else {
            self.session_id.clone().unwrap_or_else(new_session_id)
        };
        if let Some(old) = self.session_id.as_deref() {
            if old != id {
                sessions.store.remove(old).await?;
            }
        }
        sessions.store.save(&id, &self.values).await?;
        set_session_cookie(jar, &self.session_name, &id);
        Ok(())
    }
}

fn session_id(jar: &CookieJar<'_>, name: &str) -> Option<String> {
    jar.get_private(name)
        .map(|cookie| cookie.value().to_string())
        .filter(|value| !value.is_empty())
}

fn new_session_id() -> String {
    Uuid::new_v4().simple().to_string()
}

fn set_session_cookie(jar: &CookieJar<'_>, name: &str, id: &str) {
    let cookie = Cookie::build((name.to_string(), id.to_string()))
        .path("/")
        .http_only(true)
        .same_site(SameSite::Lax);
    jar.add_private(cookie);
}

fn remove_session_cookie(jar: &CookieJar<'_>, name: &str) {
    jar.remove_private(Cookie::build(name.to_string()).path("/"));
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

/// A principal produced by this adapter's bearer guard.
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

/// A native Rocket rejection built from a semantic challenge.
///
/// It implements [`Responder`] so an application route can return
/// `Result<T, AuthFailure>` and get the challenge status, message and
/// `WWW-Authenticate` header.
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

impl<'r> Responder<'r, 'static> for AuthFailure {
    fn respond_to(self, _request: &'r Request<'_>) -> rocket::response::Result<'static> {
        Ok(rocket_response(ResponseParts::from_challenge(
            &self.challenge,
            false,
        )))
    }
}

#[rocket::async_trait]
impl<'r> FromRequest<'r> for Authenticated {
    type Error = AuthFailure;

    async fn from_request(request: &'r Request<'_>) -> request::Outcome<Self, Self::Error> {
        let Some(auth) = request.rocket().state::<Auth>() else {
            let challenge = Challenge::backend_unavailable();
            return RocketOutcome::Error((
                rocket_status(ResponseParts::challenge_status(challenge.kind)),
                AuthFailure::new(challenge),
            ));
        };
        let Some(raw) = bearer_value(request.headers()) else {
            let challenge = Challenge::missing();
            return RocketOutcome::Error((
                rocket_status(ResponseParts::challenge_status(challenge.kind)),
                AuthFailure::new(challenge),
            ));
        };
        match auth
            .authenticate(Credential::Bearer(&raw), &AuthContext::new())
            .await
        {
            Ok(Decision::Allow(principal)) => RocketOutcome::Success(Authenticated(principal)),
            Ok(Decision::Deny(challenge)) | Ok(Decision::StepUp(challenge)) => {
                RocketOutcome::Error((
                    rocket_status(ResponseParts::challenge_status(challenge.kind)),
                    AuthFailure::new(challenge),
                ))
            }
            Err(error) => {
                let challenge = Challenge::from_error(&error);
                RocketOutcome::Error((
                    rocket_status(ResponseParts::challenge_status(challenge.kind)),
                    AuthFailure::new(challenge),
                ))
            }
        }
    }
}

fn bearer_value(headers: &rocket::http::HeaderMap<'_>) -> Option<String> {
    let value = headers.get(header::AUTHORIZATION.as_str()).next()?;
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
    use rocket::http::Method;
    use rocket::local::asynchronous::Client;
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
                "rocket@example.com",
                "correct horse battery staple",
                "correct horse battery staple",
            )
            .await
            .unwrap();
        let token = auth
            .issue_api_token_with_scopes(
                user.id,
                "rocket-test",
                Duration::from_secs(3_600),
                &["posts:read".to_string()],
            )
            .await
            .unwrap();
        (auth, token.raw)
    }

    #[rocket::get("/me")]
    async fn me(user: Result<Authenticated, AuthFailure>) -> Result<String, AuthFailure> {
        let user = user?;
        Ok(format!(
            "{} {}",
            user.principal().subject,
            user.assurance() as u8
        ))
    }

    #[tokio::test]
    async fn a_bearer_token_becomes_a_typed_principal() {
        let (auth, raw) = state().await;
        let rocket = rocket::build().manage(auth).mount("/", rocket::routes![me]);
        let client = Client::untracked(rocket).await.unwrap();

        let response = client
            .get("/me")
            .header(rocket::http::Header::new(
                "Authorization",
                format!("Bearer {raw}"),
            ))
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::Ok);
        assert_eq!(response.into_string().await.unwrap_or_default(), "1 0");
    }

    #[tokio::test]
    async fn a_bad_token_is_a_native_401_with_a_challenge_header() {
        let (auth, _) = state().await;
        let rocket = rocket::build().manage(auth).mount("/", rocket::routes![me]);
        let client = Client::untracked(rocket).await.unwrap();

        let response = client
            .get("/me")
            .header(rocket::http::Header::new(
                "Authorization",
                "Bearer not-a-token",
            ))
            .dispatch()
            .await;
        assert_eq!(response.status(), Status::Unauthorized);
        assert!(response
            .headers()
            .get("WWW-Authenticate")
            .any(|value| value.contains("invalid_token")));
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

        let rocket = rocket::build().manage(auth).mount("/", rocket::routes![me]);
        let client = Client::untracked(rocket).await.unwrap();
        let response = client.get("/me").dispatch().await;
        assert_eq!(response.status(), Status::Unauthorized);
    }

    #[tokio::test]
    async fn route_mounts_the_configured_prefix_and_methods() {
        let (auth, _) = state().await;
        let routes = routes(auth);
        assert!(routes
            .iter()
            .any(|route| route.method == Method::Get && route.uri.path() == "/auth"));
        assert!(routes
            .iter()
            .any(|route| route.method == Method::Post && route.uri.path() == "/auth/<path..>"));
    }
}
