//! A five-minute Actix Web auth demo.
//!
//! Run with `cargo run -p auth-actix` and open <http://127.0.0.1:3000>.

use std::sync::Arc;

use actix_session::{storage::MemorySessionStore, SessionMiddleware};
use actix_web::cookie::Key;
use actix_web::{web, App, HttpServer, Responder};
use iron_auth_actix::{scope, ActixAuth, CurrentUser};
use iron_auth_core::{Auth, AuthConfig, CookieConfig, MemoryStore};

const SESSION_COOKIE: &str = "_auth_session";

/// Build the demo app. Tests can call this without binding a port.
pub fn app(
    auth: Auth,
    key: Key,
) -> App<
    impl actix_web::dev::ServiceFactory<
        actix_web::dev::ServiceRequest,
        Config = (),
        Response = actix_web::dev::ServiceResponse,
        Error = actix_web::Error,
        InitError = (),
    >,
> {
    let sessions = SessionMiddleware::builder(MemorySessionStore::new(), key)
        .cookie_name(SESSION_COOKIE.to_string())
        .cookie_secure(false)
        .build();
    App::new()
        .app_data(web::Data::new(ActixAuth::new(auth.clone())))
        .wrap(sessions)
        .service(scope(auth))
        .route("/", web::get().to(dashboard))
}

async fn dashboard(user: CurrentUser) -> impl Responder {
    let body = match user.user() {
        Some(user) => format!(
            "<p class=\"who\">Signed in as <strong>{}</strong>.</p>\
             <p class=\"muted\">Sign-ins: {}</p>\
             <p><a class=\"btn\" href=\"/auth/account\">Your account</a></p>",
            escape_html(&user.email),
            user.sign_in_count
        ),
        None => "<p class=\"who\">You are not signed in yet.</p>\
                 <p><a class=\"btn\" href=\"/auth/login\">Sign in</a>\
                 <a class=\"btn secondary\" href=\"/auth/register\">Create an account</a></p>"
            .to_string(),
    };
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>iron auth demo</title><style>{CSS}</style></head><body>\
         <main><p class=\"kicker\">IRON AUTH · ACTIX</p>\
         <h1>One adapter. One auth core.</h1>\
         <p class=\"muted\">This app uses iron-auth-core through iron-auth-actix. \
         Users live in memory; sessions use actix-session.</p>{body}\
         <p class=\"foot\">Routes: <code>/auth/login</code>, <code>/auth/register</code>, \
         <code>/auth/session</code>, <code>/auth/account</code>, <code>/auth/logout</code></p>\
         </main></body></html>"
    )
}

fn escape_html(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

const CSS: &str = "\
*{box-sizing:border-box}\
body{margin:0;min-height:100vh;display:grid;place-items:center;background:#0b0d10;color:#e9e5dc;\
font:16px/1.6 system-ui,-apple-system,Segoe UI,sans-serif}\
main{width:min(680px,calc(100% - 32px));padding:38px;border:1px solid #2b3038;border-radius:16px;background:#12161b}\
.kicker{color:#ff9b78;font:650 .75rem/1.2 ui-monospace,monospace;letter-spacing:.14em}\
h1{margin:8px 0 12px;font-size:2rem;letter-spacing:-.03em}.muted{color:#9aa4b2}\
.who{font-size:1.15rem}.btn{display:inline-block;margin:14px 8px 0 0;padding:10px 14px;border-radius:8px;\
background:#e8663d;color:#fff;text-decoration:none;font-weight:650}.btn.secondary{background:#2d3540}\
.foot{margin-top:26px;border-top:1px solid #2b3038;padding-top:14px;color:#9aa4b2;font-size:.85rem}\
code{color:#ffd0bf}";

fn auth() -> Auth {
    let config = AuthConfig {
        app_name: "iron auth demo".to_string(),
        base_url: "http://127.0.0.1:3000".to_string(),
        after_sign_in_path: "/".to_string(),
        after_sign_out_path: "/auth/login".to_string(),
        ..Default::default()
    };
    Auth::new(
        Arc::new(MemoryStore::new()),
        config,
        CookieConfig {
            session_name: SESSION_COOKIE.to_string(),
        },
    )
    .expect("default auth config is valid")
}

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    let auth = auth();
    let key = Key::generate();
    println!("auth demo (actix): http://127.0.0.1:3000");
    HttpServer::new(move || app(auth.clone(), key.clone()))
        .bind(("127.0.0.1", 3000))?
        .run()
        .await
}
