use axum::extract::{Request as AxumRequest, State};
use axum::routing::any;
use axum::Router;

use crate::auth::page;
use crate::auth::service::{public_sign_in, Auth, SignIn};
use crate::auth::AuthError;
use crate::auth::PublicUser;
use crate::http::{HeaderMap, Method, Request, Response, Status};
use crate::params::Params;
use crate::session::Session;

const MAX_AUTH_BODY: usize = 64 * 1024;

/// The axum router for the auth module.
///
/// The router is mounted under [`AuthConfig::path_prefix`](super::AuthConfig::path_prefix)
/// and works when mounted directly and through
/// [`Application::install_auth`](crate::Application::install_auth). It serves
/// HTML forms and JSON from the same routes, choosing by `Accept` or by a JSON
/// request body. The router is axum, but it uses the `Auth` service's iron
/// database and session store; it is not a standalone auth crate.
pub fn router(auth: &Auth) -> Router {
    let inner = Router::new()
        .route("/", any(dispatch))
        .route("/{*path}", any(dispatch))
        .with_state(auth.clone());
    Router::new().nest(&auth.config().path_prefix, inner)
}

impl Auth {
    /// The axum router for this service.
    ///
    /// It includes the configured path prefix, so it can be merged into any
    /// axum application without another `nest`. iron's
    /// [`Application::install_auth`](crate::Application::install_auth) does
    /// that merge for you.
    pub fn router(&self) -> Router {
        router(self)
    }
}

#[derive(Clone, Copy)]
enum Action {
    Home,
    LoginPage,
    Login,
    RegisterPage,
    Register,
    Logout,
    ForgotPage,
    Forgot,
    ResetPage,
    Reset,
    Confirm,
    ResendConfirmation,
    Unlock,
    RequestUnlock,
    Magic,
    RequestMagic,
    Session,
    Account,
    ChangeEmail,
    ChangePassword,
    DisconnectGoogle,
    StartTotp,
    ConfirmTotp,
    DisableTotp,
    RegenerateRecovery,
    TotpPage,
    Totp,
    #[cfg(feature = "oauth")]
    OAuthStart,
    #[cfg(feature = "oauth")]
    OAuthCallback,
}

impl Action {
    fn mutation(self) -> bool {
        matches!(
            self,
            Action::Login
                | Action::Register
                | Action::Logout
                | Action::Forgot
                | Action::Reset
                | Action::ResendConfirmation
                | Action::RequestUnlock
                | Action::RequestMagic
                | Action::ChangeEmail
                | Action::ChangePassword
                | Action::DisconnectGoogle
                | Action::StartTotp
                | Action::ConfirmTotp
                | Action::DisableTotp
                | Action::RegenerateRecovery
                | Action::Totp
        )
    }
}

fn action(method: Method, path: &str) -> Result<Action, Status> {
    use Action::*;
    use Method::*;
    let action = match (path, method) {
        ("/", Get | Head) => Home,
        ("/login", Get | Head) => LoginPage,
        ("/login", Post) => Login,
        ("/register", Get | Head) => RegisterPage,
        ("/register", Post) => Register,
        ("/logout", Post) => Logout,
        ("/password/forgot", Get | Head) => ForgotPage,
        ("/password/forgot", Post) => Forgot,
        ("/password/reset", Get | Head) => ResetPage,
        ("/password/reset", Post) => Reset,
        ("/confirmation", Get | Head) => Confirm,
        ("/confirmation", Post) => ResendConfirmation,
        ("/unlock", Get | Head) => Unlock,
        ("/unlock", Post) => RequestUnlock,
        ("/magic", Get | Head) => Magic,
        ("/magic", Post) => RequestMagic,
        ("/session", Get | Head) => Session,
        ("/account", Get | Head) => Account,
        ("/account/email", Post) => ChangeEmail,
        ("/account/password", Post) => ChangePassword,
        ("/account/google/disconnect", Post) => DisconnectGoogle,
        ("/account/totp/start", Post) => StartTotp,
        ("/account/totp/confirm", Post) => ConfirmTotp,
        ("/account/totp/disable", Post) => DisableTotp,
        ("/account/totp/recovery", Post) => RegenerateRecovery,
        ("/totp", Get | Head) => TotpPage,
        ("/totp", Post) => Totp,
        #[cfg(feature = "oauth")]
        ("/oauth/google/start", Get | Head) => OAuthStart,
        #[cfg(feature = "oauth")]
        ("/oauth/google/callback", Get | Head) => OAuthCallback,
        ("/", _)
        | ("/login", _)
        | ("/register", _)
        | ("/logout", _)
        | ("/password/forgot", _)
        | ("/password/reset", _)
        | ("/confirmation", _)
        | ("/unlock", _)
        | ("/magic", _)
        | ("/session", _)
        | ("/account", _)
        | ("/account/email", _)
        | ("/account/password", _)
        | ("/account/google/disconnect", _)
        | ("/account/totp/start", _)
        | ("/account/totp/confirm", _)
        | ("/account/totp/disable", _)
        | ("/account/totp/recovery", _)
        | ("/totp", _) => return Err(Status::METHOD_NOT_ALLOWED),
        #[cfg(feature = "oauth")]
        ("/oauth/google/start", _) | ("/oauth/google/callback", _) => {
            return Err(Status::METHOD_NOT_ALLOWED)
        }
        _ => return Err(Status::NOT_FOUND),
    };
    Ok(action)
}

fn first_forwarded_ip(request: &Request) -> Option<String> {
    request
        .headers
        .get("x-forwarded-for")
        .and_then(|value| value.split(',').next())
        .or_else(|| request.headers.get("x-real-ip"))
        .map(str::trim)
        .map(str::to_string)
}

fn relative_path(auth: &Auth, path: &str) -> String {
    let prefix = &auth.config().path_prefix;
    match path.strip_prefix(prefix) {
        Some("") | Some("/") => "/".to_string(),
        Some(rest) if rest.starts_with('/') => rest.to_string(),
        _ => path.to_string(),
    }
}

async fn dispatch(State(auth): State<Auth>, request: AxumRequest) -> axum::response::Response {
    let method = Method::parse(request.method().as_str()).unwrap_or(Method::Get);
    let path = relative_path(&auth, request.uri().path());
    let action = match action(method, &path) {
        Ok(action) => action,
        Err(status) => {
            return finish_without_session(Reply::text(
                status,
                status.canonical_reason().unwrap_or("Error"),
            ));
        }
    };

    let Ok(incoming) = Incoming::read(&auth, request).await else {
        return finish_without_session(Reply::text(Status::BAD_REQUEST, "Bad request."));
    };
    if action.mutation() && !incoming.csrf_valid(&auth) {
        return finish_error(
            &auth,
            incoming,
            &AuthError::new(Status::FORBIDDEN, "Can't verify CSRF token authenticity."),
        );
    }

    match action {
        Action::Home => {
            let location = if incoming.user.is_some() {
                auth.config().after_sign_in_path.clone()
            } else {
                auth.config().path("/login")
            };
            finish(
                &auth,
                incoming,
                Reply::redirect(Status::SEE_OTHER, location),
            )
        }
        Action::LoginPage => {
            if incoming.user.is_some() {
                return redirect_home(&auth, incoming);
            }
            let body = page::login(auth.config(), incoming.session.csrf_token(), "", None);
            finish(&auth, incoming, Reply::html(Status::OK, body))
        }
        Action::Login => login(&auth, incoming).await,
        Action::RegisterPage => {
            if incoming.user.is_some() {
                return redirect_home(&auth, incoming);
            }
            let body = page::register(auth.config(), incoming.session.csrf_token(), "", None);
            finish(&auth, incoming, Reply::html(Status::OK, body))
        }
        Action::Register => register(&auth, incoming).await,
        Action::Logout => logout(&auth, incoming).await,
        Action::ForgotPage => {
            let body = page::forgot(auth.config(), incoming.session.csrf_token(), None);
            finish(&auth, incoming, Reply::html(Status::OK, body))
        }
        Action::Forgot => {
            let _ = auth.request_password_reset(&incoming.field("email")).await;
            inbox(
                &auth,
                incoming,
                "If that address has an account, a reset link is on its way.",
            )
        }
        Action::ResetPage => {
            let body = page::reset(
                auth.config(),
                incoming.session.csrf_token(),
                &incoming.token(),
                None,
            );
            finish(&auth, incoming, Reply::html(Status::OK, body))
        }
        Action::Reset => reset(&auth, incoming).await,
        Action::Confirm => confirm(&auth, incoming).await,
        Action::ResendConfirmation => {
            let _ = auth.resend_confirmation(&incoming.field("email")).await;
            inbox(
                &auth,
                incoming,
                "If that address needs confirming, a new link is on its way.",
            )
        }
        Action::Unlock => unlock(&auth, incoming).await,
        Action::RequestUnlock => {
            let _ = auth.request_unlock(&incoming.field("email")).await;
            inbox(
                &auth,
                incoming,
                "If that account is locked, an unlock link is on its way.",
            )
        }
        Action::Magic => magic(&auth, incoming).await,
        Action::Account => account(&auth, incoming),
        Action::ChangeEmail => change_email(&auth, incoming).await,
        Action::ChangePassword => change_password(&auth, incoming).await,
        Action::DisconnectGoogle => disconnect_google(&auth, incoming).await,
        Action::StartTotp => start_totp(&auth, incoming).await,
        Action::ConfirmTotp => confirm_totp(&auth, incoming).await,
        Action::DisableTotp => disable_totp(&auth, incoming).await,
        Action::RegenerateRecovery => regenerate_recovery(&auth, incoming).await,
        Action::TotpPage => totp_page(&auth, incoming),
        Action::Totp => totp(&auth, incoming).await,
        Action::RequestMagic => {
            let _ = auth.request_magic_link(&incoming.field("email")).await;
            inbox(
                &auth,
                incoming,
                "If that address has an account, a sign-in link is on its way.",
            )
        }
        #[cfg(feature = "oauth")]
        Action::OAuthStart => {
            let mut incoming = incoming;
            match auth.google_authorize_url(&mut incoming.session).await {
                Ok(url) => finish(&auth, incoming, Reply::redirect(Status::SEE_OTHER, url)),
                Err(error) => finish_error(&auth, incoming, &error),
            }
        }
        #[cfg(feature = "oauth")]
        Action::OAuthCallback => {
            let mut incoming = incoming;
            let code = incoming.field("code");
            let state = incoming.field("state");
            match auth
                .google_sign_in(
                    &code,
                    &state,
                    incoming.client_ip.as_deref(),
                    &mut incoming.session,
                )
                .await
            {
                Ok(sign_in) => complete_sign_in_reply(&auth, incoming, sign_in).await,
                Err(error) if incoming.wants_json => finish_error(&auth, incoming, &error),
                Err(error) => {
                    let target = if error.status() == Status::CONFLICT {
                        auth.config().path("/password/forgot")
                    } else {
                        auth.config().path("/login")
                    };
                    let label = if error.status() == Status::CONFLICT {
                        "Reset your password"
                    } else {
                        "Back to sign in"
                    };
                    finish(
                        &auth,
                        incoming,
                        Reply::html(
                            error.status(),
                            page::message(
                                auth.config(),
                                "Google sign-in failed",
                                error.message(),
                                Some((&target, label)),
                            ),
                        ),
                    )
                }
            }
        }
        Action::Session => {
            if incoming.wants_json {
                let reply = Reply::json(
                    Status::OK,
                    &serde_json::json!({
                        "user": incoming.user.as_ref(),
                        "csrf_token": incoming.session.csrf_token(),
                    }),
                );
                finish(&auth, incoming, reply)
            } else {
                account(&auth, incoming)
            }
        }
    }
}

fn redirect_home(auth: &Auth, incoming: Incoming) -> axum::response::Response {
    finish(
        auth,
        incoming,
        Reply::redirect(Status::SEE_OTHER, auth.config().after_sign_in_path.clone()),
    )
}

async fn complete_sign_in_reply(
    auth: &Auth,
    mut incoming: Incoming,
    sign_in: SignIn,
) -> axum::response::Response {
    if sign_in.totp_required {
        let reply = if incoming.wants_json {
            Reply::json(Status::OK, &public_sign_in(&sign_in))
        } else {
            Reply::redirect(Status::SEE_OTHER, auth.config().path("/totp"))
        };
        return finish(auth, incoming, reply);
    }
    settle_remember(auth, &mut incoming, sign_in.remember_token.is_some()).await;
    let reply = if incoming.wants_json {
        Reply::json(Status::OK, &public_sign_in(&sign_in))
    } else {
        Reply::redirect(Status::SEE_OTHER, auth.config().after_sign_in_path.clone())
    };
    let reply = add_remember_cookie(auth, reply, &sign_in);
    finish(auth, incoming, reply)
}

fn account(auth: &Auth, incoming: Incoming) -> axum::response::Response {
    let Some(user) = incoming.user.clone() else {
        return finish(
            auth,
            incoming,
            Reply::redirect(Status::SEE_OTHER, auth.config().path("/login")),
        );
    };
    if incoming.wants_json {
        return finish(
            auth,
            incoming,
            Reply::json(Status::OK, &serde_json::json!({ "user": user })),
        );
    }
    let body = page::account(auth.config(), &user, incoming.session.csrf_token(), None);
    finish(auth, incoming, Reply::html(Status::OK, body))
}

fn account_error(auth: &Auth, incoming: Incoming, error: &AuthError) -> axum::response::Response {
    if incoming.wants_json {
        return finish_error(auth, incoming, error);
    }
    let Some(user) = incoming.user.as_ref() else {
        return finish(
            auth,
            incoming,
            Reply::redirect(Status::SEE_OTHER, auth.config().path("/login")),
        );
    };
    let detail = form_error(error);
    let body = page::account(
        auth.config(),
        user,
        incoming.session.csrf_token(),
        Some(&detail),
    );
    finish(auth, incoming, Reply::html(error.status(), body))
}

fn account_user(incoming: &Incoming) -> Option<i64> {
    incoming.user.as_ref().map(|user| user.id)
}

async fn change_email(auth: &Auth, incoming: Incoming) -> axum::response::Response {
    let Some(user_id) = account_user(&incoming) else {
        return finish(
            auth,
            incoming,
            Reply::redirect(Status::SEE_OTHER, auth.config().path("/login")),
        );
    };
    let email = incoming.field("email");
    let password = incoming.field("current_password");
    match auth.change_email(user_id, &email, &password).await {
        Ok(user) => {
            if auth.config().confirmable {
                let mut incoming = incoming;
                incoming.session.destroy();
                return finish_message(
                    auth,
                    incoming,
                    "Confirm your new email",
                    "We sent a confirmation link. Sign in again after you use it.",
                    Some((&auth.config().path("/login"), "Sign in")),
                );
            }
            if incoming.wants_json {
                return finish(
                    auth,
                    incoming,
                    Reply::json(Status::OK, &serde_json::json!({ "user": user })),
                );
            }
            finish(
                auth,
                incoming,
                Reply::redirect(
                    Status::SEE_OTHER,
                    auth.config().path("/account?email=changed"),
                ),
            )
        }
        Err(error) => account_error(auth, incoming, &error),
    }
}

async fn change_password(auth: &Auth, mut incoming: Incoming) -> axum::response::Response {
    let Some(user_id) = account_user(&incoming) else {
        return finish(
            auth,
            incoming,
            Reply::redirect(Status::SEE_OTHER, auth.config().path("/login")),
        );
    };
    let current = incoming.field("current_password");
    let password = incoming.field("password");
    let confirmation = incoming.field("password_confirmation");
    match auth
        .change_password(user_id, &current, &password, &confirmation)
        .await
    {
        Ok(()) => {
            incoming.session.destroy();
            incoming.forget_remember = true;
            if incoming.wants_json {
                finish(
                    auth,
                    incoming,
                    Reply::json(
                        Status::OK,
                        &serde_json::json!({ "changed": true, "signed_out": true }),
                    ),
                )
            } else {
                finish(
                    auth,
                    incoming,
                    Reply::redirect(
                        Status::SEE_OTHER,
                        auth.config().path("/login?password=changed"),
                    ),
                )
            }
        }
        Err(error) => account_error(auth, incoming, &error),
    }
}

async fn disconnect_google(auth: &Auth, incoming: Incoming) -> axum::response::Response {
    let Some(user_id) = account_user(&incoming) else {
        return finish(
            auth,
            incoming,
            Reply::redirect(Status::SEE_OTHER, auth.config().path("/login")),
        );
    };
    match auth.disconnect_google(user_id).await {
        Ok(()) if incoming.wants_json => finish(
            auth,
            incoming,
            Reply::json(
                Status::OK,
                &serde_json::json!({ "google_connected": false }),
            ),
        ),
        Ok(()) => finish(
            auth,
            incoming,
            Reply::redirect(
                Status::SEE_OTHER,
                auth.config().path("/account?google=disconnected"),
            ),
        ),
        Err(error) => account_error(auth, incoming, &error),
    }
}

async fn start_totp(auth: &Auth, incoming: Incoming) -> axum::response::Response {
    let Some(user_id) = account_user(&incoming) else {
        return finish(
            auth,
            incoming,
            Reply::redirect(Status::SEE_OTHER, auth.config().path("/login")),
        );
    };
    match auth.begin_totp(user_id).await {
        Ok((secret, uri)) => {
            if incoming.wants_json {
                return finish(
                    auth,
                    incoming,
                    Reply::json(
                        Status::OK,
                        &serde_json::json!({ "secret": secret, "otpauth_uri": uri }),
                    ),
                );
            }
            let body = page::totp_setup(
                auth.config(),
                incoming.session.csrf_token(),
                &secret,
                &uri,
                None,
            );
            finish(auth, incoming, Reply::html(Status::OK, body))
        }
        Err(error) => account_error(auth, incoming, &error),
    }
}

async fn confirm_totp(auth: &Auth, incoming: Incoming) -> axum::response::Response {
    let Some(user_id) = account_user(&incoming) else {
        return finish(
            auth,
            incoming,
            Reply::redirect(Status::SEE_OTHER, auth.config().path("/login")),
        );
    };
    let code = incoming.field("code");
    match auth.confirm_totp(user_id, &code).await {
        Ok(codes) => {
            if incoming.wants_json {
                return finish(
                    auth,
                    incoming,
                    Reply::json(
                        Status::OK,
                        &serde_json::json!({ "enabled": true, "recovery_codes": codes }),
                    ),
                );
            }
            let body = page::recovery_codes(
                auth.config(),
                "Two-factor authentication is on",
                "Keep these codes somewhere safe. Each works once, and this is the only time they are shown.",
                &codes,
            );
            finish(auth, incoming, Reply::html(Status::OK, body))
        }
        Err(error) => account_error(auth, incoming, &error),
    }
}

async fn disable_totp(auth: &Auth, incoming: Incoming) -> axum::response::Response {
    let Some(user_id) = account_user(&incoming) else {
        return finish(
            auth,
            incoming,
            Reply::redirect(Status::SEE_OTHER, auth.config().path("/login")),
        );
    };
    let code = incoming.field("code");
    match auth.disable_totp(user_id, &code).await {
        Ok(()) if incoming.wants_json => finish(
            auth,
            incoming,
            Reply::json(Status::OK, &serde_json::json!({ "enabled": false })),
        ),
        Ok(()) => finish(
            auth,
            incoming,
            Reply::redirect(Status::SEE_OTHER, auth.config().path("/account?totp=off")),
        ),
        Err(error) => account_error(auth, incoming, &error),
    }
}

async fn regenerate_recovery(auth: &Auth, incoming: Incoming) -> axum::response::Response {
    let Some(user_id) = account_user(&incoming) else {
        return finish(
            auth,
            incoming,
            Reply::redirect(Status::SEE_OTHER, auth.config().path("/login")),
        );
    };
    let code = incoming.field("code");
    match auth.regenerate_totp_recovery_codes(user_id, &code).await {
        Ok(codes) => {
            if incoming.wants_json {
                return finish(
                    auth,
                    incoming,
                    Reply::json(Status::OK, &serde_json::json!({ "recovery_codes": codes })),
                );
            }
            let body = page::recovery_codes(
                auth.config(),
                "New recovery codes",
                "The old codes no longer work. This is the only time the new codes are shown.",
                &codes,
            );
            finish(auth, incoming, Reply::html(Status::OK, body))
        }
        Err(error) => account_error(auth, incoming, &error),
    }
}

fn totp_page(auth: &Auth, incoming: Incoming) -> axum::response::Response {
    if incoming.user.is_some() {
        return redirect_home(auth, incoming);
    }
    if !crate::auth::totp::has_totp_challenge(&incoming.session) {
        return finish(
            auth,
            incoming,
            Reply::redirect(Status::SEE_OTHER, auth.config().path("/login")),
        );
    }
    let body = page::totp_challenge(auth.config(), incoming.session.csrf_token(), None);
    finish(auth, incoming, Reply::html(Status::OK, body))
}

async fn totp(auth: &Auth, mut incoming: Incoming) -> axum::response::Response {
    let code = incoming.field("code");
    match auth
        .sign_in_totp(&code, incoming.client_ip.as_deref(), &mut incoming.session)
        .await
    {
        Ok(sign_in) => complete_sign_in_reply(auth, incoming, sign_in).await,
        Err(error) if incoming.wants_json => finish_error(auth, incoming, &error),
        Err(error) => {
            if error.status() == Status::UNPROCESSABLE_ENTITY {
                let detail = form_error(&error);
                let body = page::totp_challenge(
                    auth.config(),
                    incoming.session.csrf_token(),
                    Some(&detail),
                );
                finish(auth, incoming, Reply::html(error.status(), body))
            } else {
                let body = page::message(
                    auth.config(),
                    "Sign in again",
                    error.message(),
                    Some((&auth.config().path("/login"), "Back to sign in")),
                );
                finish(auth, incoming, Reply::html(error.status(), body))
            }
        }
    }
}

fn finish_message(
    auth: &Auth,
    incoming: Incoming,
    title: &str,
    message: &str,
    link: Option<(&str, &str)>,
) -> axum::response::Response {
    if incoming.wants_json {
        return finish(
            auth,
            incoming,
            Reply::json(Status::OK, &serde_json::json!({ "message": message })),
        );
    }
    finish(
        auth,
        incoming,
        Reply::html(
            Status::OK,
            page::message(auth.config(), title, message, link),
        ),
    )
}

/// Turn validation fields into the one line an HTML form can show. The JSON
/// route still exposes the full field map; the HTML page should not boil a
/// duplicate email or mismatched confirmation down to "Check the form".
fn form_error(error: &AuthError) -> String {
    if error.fields().is_empty() {
        return error.message().to_string();
    }
    error
        .fields()
        .iter()
        .map(|(field, message)| {
            let label = field.replace('_', " ");
            let mut chars = label.chars();
            let label = match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect::<String>(),
                None => label,
            };
            format!("{label} {message}")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Revoke the cookie presented by the browser before a successful sign-in
/// replaces the session. Without this, a stale cookie from account A could
/// resume A after a later non-remember sign-in as B expires.
async fn settle_remember(auth: &Auth, incoming: &mut Incoming, remember: bool) {
    if let Some(raw) = incoming.remember_token.as_deref() {
        let _ = auth.revoke_remember_token(raw).await;
    }
    if !remember {
        incoming.forget_remember = true;
    }
}

async fn login(auth: &Auth, mut incoming: Incoming) -> axum::response::Response {
    let email = incoming.field("email");
    let password = incoming.field("password");
    match auth
        .sign_in(
            &email,
            &password,
            incoming.remember(),
            incoming.client_ip.as_deref(),
            &mut incoming.session,
        )
        .await
    {
        Ok(sign_in) => complete_sign_in_reply(auth, incoming, sign_in).await,
        Err(error) if incoming.wants_json => finish_error(auth, incoming, &error),
        Err(error) => {
            let detail = form_error(&error);
            let body = page::login(
                auth.config(),
                incoming.session.csrf_token(),
                &email,
                Some(&detail),
            );
            finish(auth, incoming, Reply::html(error.status(), body))
        }
    }
}

async fn register(auth: &Auth, mut incoming: Incoming) -> axum::response::Response {
    let email = incoming.field("email");
    let password = incoming.field("password");
    match auth
        .register(&email, &password, &incoming.field("password_confirmation"))
        .await
    {
        Ok(user) => {
            // Devise signs a new account in unless confirmation is pending.
            if !auth.config().confirmable {
                if let Err(error) = auth
                    .sign_in(
                        &email,
                        &password,
                        false,
                        incoming.client_ip.as_deref(),
                        &mut incoming.session,
                    )
                    .await
                {
                    return finish_error(auth, incoming, &error);
                }
            }
            settle_remember(auth, &mut incoming, false).await;
            if incoming.wants_json {
                let reply = Reply::json(
                    Status::CREATED,
                    &serde_json::json!({
                        "user": user,
                        "confirmation_required": !user.confirmed,
                    }),
                );
                return finish(auth, incoming, reply);
            }
            if auth.config().confirmable {
                return finish_message(
                    auth,
                    incoming,
                    "Check your inbox",
                    "We sent a confirmation link. Open it before signing in.",
                    Some((&auth.config().path("/login"), "Back to sign in")),
                );
            }
            redirect_home(auth, incoming)
        }
        Err(error) if incoming.wants_json => finish_error(auth, incoming, &error),
        Err(error) => {
            let detail = form_error(&error);
            let body = page::register(
                auth.config(),
                incoming.session.csrf_token(),
                &email,
                Some(&detail),
            );
            finish(auth, incoming, Reply::html(error.status(), body))
        }
    }
}

async fn logout(auth: &Auth, mut incoming: Incoming) -> axum::response::Response {
    let user = incoming.user.clone();
    if let Err(error) = auth.sign_out(user.as_ref(), &mut incoming.session).await {
        return finish_error(auth, incoming, &error);
    }
    let reply = if incoming.wants_json {
        Reply::json(Status::OK, &serde_json::json!({ "signed_out": true }))
    } else {
        Reply::redirect(Status::SEE_OTHER, auth.config().after_sign_out_path.clone())
    }
    .cookie(clear_remember_cookie(auth));
    finish(auth, incoming, reply)
}

async fn reset(auth: &Auth, mut incoming: Incoming) -> axum::response::Response {
    let token = incoming.token();
    let password = incoming.field("password");
    let confirmation = incoming.field("password_confirmation");
    match auth
        .reset_password(&token, &password, &confirmation, &mut incoming.session)
        .await
    {
        Ok(user) => {
            settle_remember(auth, &mut incoming, false).await;
            let totp_required = auth.config().sign_in_after_reset && user.totp_enabled;
            let location = if totp_required {
                auth.config().path("/totp")
            } else if auth.config().sign_in_after_reset {
                auth.config().after_sign_in_path.clone()
            } else {
                auth.config().path("/login?reset=1")
            };
            if incoming.wants_json {
                finish(
                    auth,
                    incoming,
                    Reply::json(
                        Status::OK,
                        &serde_json::json!({ "reset": true, "totp_required": totp_required }),
                    ),
                )
            } else {
                finish(auth, incoming, Reply::redirect(Status::SEE_OTHER, location))
            }
        }
        Err(error) if incoming.wants_json => finish_error(auth, incoming, &error),
        Err(error) => {
            let detail = form_error(&error);
            let body = page::reset(
                auth.config(),
                incoming.session.csrf_token(),
                &token,
                Some(&detail),
            );
            finish(auth, incoming, Reply::html(error.status(), body))
        }
    }
}

async fn confirm(auth: &Auth, incoming: Incoming) -> axum::response::Response {
    let token = incoming.token();
    if token.is_empty() {
        let body = page::request_email(
            auth.config(),
            incoming.session.csrf_token(),
            "Resend confirmation",
            "Enter your address and we will send another confirmation link.",
            &auth.config().path("/confirmation"),
            "Resend link",
        );
        return finish(auth, incoming, Reply::html(Status::OK, body));
    }
    match auth.confirm(&token).await {
        Ok(_) => finish_message(
            auth,
            incoming,
            "Email confirmed",
            "Your address is confirmed. You can sign in now.",
            Some((&auth.config().path("/login"), "Sign in")),
        ),
        Err(error) if incoming.wants_json => finish_error(auth, incoming, &error),
        Err(error) => finish(
            auth,
            incoming,
            Reply::html(
                error.status(),
                page::message(
                    auth.config(),
                    "That link didn't work",
                    error.message(),
                    Some((&auth.config().path("/login"), "Back to sign in")),
                ),
            ),
        ),
    }
}

async fn unlock(auth: &Auth, incoming: Incoming) -> axum::response::Response {
    let token = incoming.token();
    if token.is_empty() {
        let body = page::request_email(
            auth.config(),
            incoming.session.csrf_token(),
            "Unlock your account",
            "Enter your address and we will send an unlock link if the account is locked.",
            &auth.config().path("/unlock"),
            "Send unlock link",
        );
        return finish(auth, incoming, Reply::html(Status::OK, body));
    }
    match auth.unlock(&token).await {
        Ok(_) => finish_message(
            auth,
            incoming,
            "Account unlocked",
            "You can sign in again.",
            Some((&auth.config().path("/login"), "Sign in")),
        ),
        Err(error) if incoming.wants_json => finish_error(auth, incoming, &error),
        Err(error) => finish(
            auth,
            incoming,
            Reply::html(
                error.status(),
                page::message(
                    auth.config(),
                    "That link didn't work",
                    error.message(),
                    Some((&auth.config().path("/login"), "Back to sign in")),
                ),
            ),
        ),
    }
}

async fn magic(auth: &Auth, mut incoming: Incoming) -> axum::response::Response {
    let token = incoming.token();
    if token.is_empty() {
        let body = page::magic(auth.config(), incoming.session.csrf_token(), None);
        return finish(auth, incoming, Reply::html(Status::OK, body));
    }
    match auth
        .magic_sign_in(
            &token,
            incoming.remember(),
            incoming.client_ip.as_deref(),
            &mut incoming.session,
        )
        .await
    {
        Ok(sign_in) => complete_sign_in_reply(auth, incoming, sign_in).await,
        Err(error) if incoming.wants_json => finish_error(auth, incoming, &error),
        Err(error) => {
            let body = page::message(
                auth.config(),
                "That link didn't work",
                error.message(),
                Some((&auth.config().path("/magic"), "Email a new link")),
            );
            finish(auth, incoming, Reply::html(error.status(), body))
        }
    }
}

struct Incoming {
    method: Method,
    params: Params,
    session: Session,
    wants_json: bool,
    csrf_submitted: Option<String>,
    client_ip: Option<String>,
    user: Option<PublicUser>,
    /// The raw remember cookie presented by this browser, kept so a successful
    /// sign-in can revoke it even when it is not resumed.
    remember_token: Option<String>,
    remember_invalid: bool,
    forget_remember: bool,
}

impl Incoming {
    async fn read(auth: &Auth, request: AxumRequest) -> Result<Incoming, Reply> {
        let (parts, body) = request.into_parts();
        let remote_addr = parts
            .extensions
            .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
            .map(|connect| connect.0.ip().to_string());
        let bytes = axum::body::to_bytes(body, MAX_AUTH_BODY)
            .await
            .map_err(|_| Reply::text(Status::PAYLOAD_TOO_LARGE, "Request body is too large."))?;
        let uri = parts.uri.clone();
        let method = Method::parse(parts.method.as_str()).unwrap_or(Method::Get);
        let mut headers = HeaderMap::new();
        for (name, value) in &parts.headers {
            if let Ok(value) = value.to_str() {
                headers.append(name.as_str(), value);
            }
        }
        let mut request = Request::new(
            method,
            uri.path_and_query()
                .map(|value| value.as_str())
                .unwrap_or("/"),
        );
        request.headers = headers;
        request.body = bytes.to_vec();
        let params = Params::from_request(&request)
            .map_err(|error| Reply::text(Status::BAD_REQUEST, error.message()))?;
        let wants_json = request.wants_json();
        let client_ip = request
            .remote_addr
            .clone()
            .or(remote_addr)
            .or_else(|| {
                request
                    .headers
                    .get("x-iron-remote-addr")
                    .map(str::to_string)
            })
            .or_else(|| first_forwarded_ip(&request))
            .filter(|ip| !ip.is_empty());
        let mut session = auth.sessions().load(&request);
        let mut csrf_submitted = params.string("authenticity_token");
        if csrf_submitted.is_empty() {
            csrf_submitted = request
                .headers
                .get("x-csrf-token")
                .unwrap_or_default()
                .to_string();
        }
        let csrf_submitted = (!csrf_submitted.is_empty()).then_some(csrf_submitted);
        let mut user = auth
            .current_user(&session)
            .await
            .map_err(|error| Reply::from_error(&error, wants_json))?;
        let remember_token = request
            .cookie(&remember_cookie_name(auth))
            .filter(|raw| !raw.is_empty());
        let mut remember_invalid = false;
        if user.is_none() {
            crate::auth::service::clear_stale_session(&mut session);
            if let Some(raw) = remember_token.as_deref() {
                user = auth
                    .resume(raw, &mut session)
                    .await
                    .map_err(|error| Reply::from_error(&error, wants_json))?;
                remember_invalid = user.is_none();
            }
        }
        Ok(Incoming {
            method,
            params,
            session,
            wants_json,
            csrf_submitted,
            client_ip,
            user,
            remember_token,
            remember_invalid,
            forget_remember: false,
        })
    }

    fn field(&self, name: &str) -> String {
        self.params.string(name)
    }

    fn token(&self) -> String {
        self.field("token")
    }

    fn remember(&self) -> bool {
        self.params.bool_field("remember_me")
    }

    fn csrf_valid(&self, auth: &Auth) -> bool {
        if !auth.config().protect_from_forgery || !self.method.requires_csrf() {
            return true;
        }
        self.csrf_submitted.as_deref().is_some_and(|submitted| {
            constant_time_eq(submitted.as_bytes(), self.session.csrf_token().as_bytes())
        })
    }
}

struct Reply {
    status: Status,
    content_type: &'static str,
    body: String,
    cookies: Vec<String>,
    location: Option<String>,
}

impl Reply {
    fn new(status: Status, content_type: &'static str, body: String) -> Reply {
        Reply {
            status,
            content_type,
            body,
            cookies: Vec::new(),
            location: None,
        }
    }

    fn html(status: Status, body: String) -> Reply {
        Reply::new(status, "text/html; charset=utf-8", body)
    }

    fn json(status: Status, value: &serde_json::Value) -> Reply {
        Reply::new(status, "application/json; charset=utf-8", value.to_string())
    }

    fn text(status: Status, body: impl Into<String>) -> Reply {
        Reply::new(status, "text/plain; charset=utf-8", body.into())
    }

    fn redirect(status: Status, location: impl Into<String>) -> Reply {
        Reply::html(
            status,
            "<html><body>You are being redirected.</body></html>".to_string(),
        )
        .location(location)
    }

    fn location(mut self, location: impl Into<String>) -> Reply {
        self.location = Some(location.into());
        self
    }

    fn cookie(mut self, cookie: String) -> Reply {
        self.cookies.push(cookie);
        self
    }

    fn from_error(error: &AuthError, wants_json: bool) -> Reply {
        if wants_json {
            Reply::json(
                error.status(),
                &serde_json::json!({
                    "error": {
                        "message": error.message(),
                        "fields": error.fields(),
                    }
                }),
            )
        } else {
            Reply::text(error.status(), error.message().to_string())
        }
    }
}

fn finish_error(auth: &Auth, incoming: Incoming, error: &AuthError) -> axum::response::Response {
    let wants_json = incoming.wants_json;
    finish(auth, incoming, Reply::from_error(error, wants_json))
}

fn render(reply: Reply) -> Response {
    let mut response = Response::new(reply.status);
    response.headers.insert("content-type", reply.content_type);
    response.headers.insert("cache-control", "no-store");
    response.headers.insert("referrer-policy", "no-referrer");
    response.headers.insert("x-frame-options", "DENY");
    response.headers.insert(
        "content-security-policy",
        "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'",
    );
    response.body = reply.body.into();
    if let Some(location) = reply.location {
        response.headers.insert("location", location);
    }
    for cookie in reply.cookies {
        response.headers.append("set-cookie", cookie);
    }
    response
}

fn finish(auth: &Auth, mut incoming: Incoming, reply: Reply) -> axum::response::Response {
    let mut response = render(reply);
    if incoming.remember_invalid || incoming.forget_remember {
        response
            .headers
            .append("set-cookie", clear_remember_cookie(auth));
    }
    auth.sessions().commit(&mut incoming.session, &mut response);
    crate::server::to_response(response)
}

fn inbox(auth: &Auth, incoming: Incoming, message: &str) -> axum::response::Response {
    finish_message(
        auth,
        incoming,
        "Check your inbox",
        message,
        Some((&auth.config().path("/login"), "Back to sign in")),
    )
}

fn finish_without_session(reply: Reply) -> axum::response::Response {
    crate::server::to_response(render(reply))
}

fn add_remember_cookie(auth: &Auth, reply: Reply, sign_in: &SignIn) -> Reply {
    match &sign_in.remember_token {
        Some(token) => reply.cookie(remember_cookie(
            auth,
            token,
            auth.config().remember_for.as_secs(),
        )),
        None => reply,
    }
}

fn remember_cookie_name(auth: &Auth) -> String {
    auth.remember_cookie_name()
}

fn remember_cookie(auth: &Auth, value: &str, max_age: u64) -> String {
    let secure = if auth.config().secure_cookies {
        "; Secure"
    } else {
        ""
    };
    format!(
        "{name}={value}; Path=/; Max-Age={max_age}; HttpOnly; SameSite=Lax{secure}",
        name = remember_cookie_name(auth)
    )
}

fn clear_remember_cookie(auth: &Auth) -> String {
    remember_cookie(auth, "", 0)
}

pub(crate) fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (left, right) in left.iter().zip(right) {
        difference |= left ^ right;
    }
    difference == 0
}
