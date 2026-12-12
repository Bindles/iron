//! Native Actix Web extractor and guard for `iron-auth-core`.
//!
//! Actix keeps its own request, body and rejection types. This crate does not
//! invent a universal middleware trait: it reads the native `Authorization`
//! header, asks the semantic core for a [`Decision`], inserts a typed
//! [`Principal`] into the request extensions, and renders a [`Challenge`] as an
//! Actix `ResponseError`.
//!
//! The extractor covers bearer API tokens and any principal a host inserts in
//! an earlier native middleware. The full browser flow (cookies, CSRF forms and
//! session bridge) stays in `iron-auth-axum` and `iron::auth`; this adapter is
//! the second native seam, not a copy of those HTML routes.

use std::fmt;
use std::future::{ready, Future};
use std::pin::Pin;

use actix_web::body::MessageBody;
use actix_web::dev::{Payload, ServiceResponse};
use actix_web::http::header;
use actix_web::http::StatusCode as ActixStatus;
use actix_web::middleware::Next;
use actix_web::web;
use actix_web::{FromRequest, HttpMessage, HttpRequest, HttpResponse, ResponseError};
use iron_auth_core::{
    AssuranceLevel, Auth, AuthContext, Authenticator, Authorizer, Challenge, Credential, Decision,
    Principal,
};
use iron_auth_http::ResponseParts;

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
        let parts = ResponseParts::from_challenge(&self.challenge, false);
        let mut response = HttpResponse::build(actix_status(parts.status));
        for (name, value) in parts.headers.iter() {
            if let (Ok(name), Ok(value)) = (
                header::HeaderName::from_bytes(name.as_str().as_bytes()),
                header::HeaderValue::from_str(value.to_str().unwrap_or_default()),
            ) {
                response.insert_header((name, value));
            }
        }
        response.body(parts.body)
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

fn actix_status(status: http::StatusCode) -> ActixStatus {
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
