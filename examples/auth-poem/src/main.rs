//! A five-minute Poem auth demo.
//!
//! Run with `cargo run -p auth-poem` and open <http://127.0.0.1:3000>.

use std::sync::Arc;

use iron_auth_core::{Auth, AuthConfig, CookieConfig, MemoryStore};
use iron_auth_poem::{route, CurrentUser};
use poem::listener::TcpListener;
use poem::session::{CookieConfig as SessionCookie, MemoryStorage, ServerSession};
use poem::web::cookie::SameSite;
use poem::web::Html;
use poem::{get, handler, Endpoint, EndpointExt, Server};

const SESSION_COOKIE: &str = "_auth_session";

/// Build the demo app. Tests can call this without binding a port.
pub fn app(auth: Auth) -> impl Endpoint {
    let cookie = SessionCookie::new()
        .name(SESSION_COOKIE)
        .secure(false)
        .same_site(Some(SameSite::Lax));
    route(auth.clone())
        .at("/", get(dashboard))
        .data(auth)
        .with(ServerSession::new(cookie, MemoryStorage::new()))
}

#[handler]
async fn dashboard(user: CurrentUser) -> Html<String> {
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
    Html(format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>iron auth demo</title><style>{CSS}</style></head><body>\
         <main><p class=\"kicker\">IRON AUTH · POEM</p>\
         <h1>One adapter. One auth core.</h1>\
         <p class=\"muted\">This app uses iron-auth-core through iron-auth-poem. \
         Users live in memory; sessions use poem's ServerSession.</p>{body}\
         <p class=\"foot\">Routes: <code>/auth/login</code>, <code>/auth/register</code>, \
         <code>/auth/session</code>, <code>/auth/account</code>, <code>/auth/logout</code></p>\
         </main></body></html>"
    ))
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

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let auth = auth();
    println!("auth demo (poem): http://127.0.0.1:3000");
    Server::new(TcpListener::bind("127.0.0.1:3000"))
        .run(app(auth))
        .await
}
