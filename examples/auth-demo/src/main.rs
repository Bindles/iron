//! The smallest useful iron auth application.
//!
//! Run it with:
//!
//! ```text
//! cargo run -p auth-demo
//! ```
//!
//! Open <http://127.0.0.1:3000>. The demo uses an in-memory database, so every
//! restart starts with no accounts. Mail is captured in memory; the development
//! mailbox at `/demo/mail` shows the action links. See `AUTH_DEMO.md` for the
//! full walkthrough.

use std::sync::{Arc, OnceLock};

use iron::auth::{AuthConfig, MemoryMailer};
use iron::http::escape_html;
use iron::prelude::*;

/// The development mailbox. A real application uses a provider instead.
static INBOX: OnceLock<MemoryMailer> = OnceLock::new();

/// Send the browser to the right surface.
pub struct HomeController {
    ctx: Context,
}

#[iron::controller]
impl HomeController {
    async fn index(&mut self) -> Result<Response> {
        if self.ctx.current_user().await?.is_some() {
            Ok(self.ctx.redirect_to("/dashboard"))
        } else {
            Ok(self.ctx.redirect_to("/auth"))
        }
    }
}

/// A page owned by the application, not by the auth router.
pub struct DashboardController {
    ctx: Context,
}

#[iron::controller]
impl DashboardController {
    async fn index(&mut self) -> Result<Response> {
        let Some(user) = self.ctx.current_user().await? else {
            return Ok(self.ctx.redirect_to("/auth/login"));
        };
        let email = escape_html(&user.email);
        Ok(Response::html(format!(
            "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
             <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
             <title>Dashboard · iron auth demo</title></head><body>\
             <h1>Dashboard</h1><p>Signed in as <strong>{email}</strong>.</p>\
             <p><a href=\"/auth/account\">Account settings</a> · \
             <a href=\"/demo/mail\">Development mailbox</a></p>\
             </body></html>"
        )))
    }
}

/// A development-only inbox. A real deployment sends mail instead.
pub struct MailController {
    ctx: Context,
}

#[iron::controller]
impl MailController {
    async fn index(&mut self) -> Result<Response> {
        let _ = &self.ctx;
        let messages = INBOX.get().map(MemoryMailer::messages).unwrap_or_default();
        let mut items = String::new();
        for mail in messages.iter().rev().take(10) {
            let link = mail
                .body
                .split_whitespace()
                .last()
                .filter(|word| word.starts_with("http://") || word.starts_with("https://"));
            let link = link
                .map(|url| {
                    format!(
                        "<p><a href=\"{}\">Open action link</a></p>",
                        escape_html(url)
                    )
                })
                .unwrap_or_default();
            items.push_str(&format!(
                "<article><h2>{}</h2><p>To <strong>{}</strong> · {}</p><p>{}</p>{link}</article>",
                escape_html(&mail.subject),
                escape_html(&mail.to),
                escape_html(&mail.purpose),
                escape_html(&mail.body)
            ));
        }
        if items.is_empty() {
            items.push_str(
                "<p>No mail yet. Open <a href=\"/auth/password/forgot\">Forgot password</a>, \
                 submit an address, then reload this page.</p>",
            );
        }
        Ok(Response::html(format!(
            "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
             <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
             <title>Development mailbox · iron auth demo</title></head><body>\
             <h1>Development mailbox</h1>\
             <p>This page is a local demo tool. It shows action links and tokens; \
             never expose it in production.</p>{items}</body></html>"
        )))
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let config = AuthConfig {
        app_name: "iron auth demo".to_string(),
        base_url: "http://127.0.0.1:3000".to_string(),
        after_sign_in_path: "/dashboard".to_string(),
        ..AuthConfig::default()
    };

    let mailer = MemoryMailer::new();
    let _ = INBOX.set(mailer.clone());

    // One install call adds both auth migrations and mounts /auth beside the
    // application's own routes.
    let mut app = Application::new("auth-demo");
    app.root::<HomeController>("index");
    app.routes()
        .get::<DashboardController>("/dashboard", "index");
    app.routes().get::<MailController>("/demo/mail", "index");
    app.install_auth_with_mailer(config, Arc::new(mailer))?;
    app.migrate().await?;

    println!("iron auth demo: http://127.0.0.1:3000/");
    println!("Development mailbox: http://127.0.0.1:3000/demo/mail");
    println!("Accounts live in memory and reset when the process exits.");
    println!("Mail is captured in memory; the development mailbox shows each link.");
    app.run_default().await
}
