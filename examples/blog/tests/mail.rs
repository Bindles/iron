//! Auth mail through the blog proof app.
//!
//! The forgot and reset pages run through `Application::call`; the auth mailer
//! is the real `iron_mail::AuthMailer` over `TestTransport`, so the test sees
//! the exact text and HTML messages a deployment would hand to SMTP.

use std::sync::Arc;

use blog::{auth_config, build_in_memory_with_mailer, prepare};
use iron::prelude::*;
use iron_mail::{AuthMailer, TestTransport};

const COOKIE: &str = "_iron_blog_session";
const NEW_PASSWORD: &str = "new-long-password-123";

fn csrf_token(html: &str) -> String {
    let marker = "name=\"authenticity_token\" value=\"";
    let start = html.find(marker).expect("page contains a CSRF token") + marker.len();
    let rest = &html[start..];
    let end = rest.find('"').expect("token is quoted");
    rest[..end].to_string()
}

fn reset_token(text: &str) -> String {
    let rest = text
        .split_once("token=")
        .expect("the reset mail contains a token link")
        .1;
    rest.split_whitespace()
        .next()
        .expect("the token is followed by whitespace")
        .to_string()
}

#[tokio::test]
async fn password_reset_sends_text_and_html_through_iron_mail() {
    let bridge = Arc::new(AuthMailer::new(
        TestTransport::new(),
        "Blog <blog@example.com>",
    ));
    let app = build_in_memory_with_mailer(Environment::Test, auth_config(), bridge.clone())
        .expect("app builds with auth mail");
    prepare(&app).await.expect("migrations and seed");

    let forgot_page = app.call(Request::get("/auth/password/forgot")).await;
    assert_eq!(forgot_page.status, Status::OK);
    let anonymous = forgot_page
        .cookie(COOKIE)
        .expect("forgot page starts a session");
    let forgot_html = forgot_page.body_string();
    let csrf = csrf_token(&forgot_html);
    let sent = app
        .call(
            Request::post("/auth/password/forgot")
                .header("cookie", format!("{COOKIE}={anonymous}"))
                .form(format!(
                    "authenticity_token={csrf}&email=admin%40example.com"
                )),
        )
        .await;
    assert_eq!(
        sent.status,
        Status::OK,
        "POST forgot returned {}",
        sent.status
    );

    let deliveries = bridge.transport().deliveries();
    assert_eq!(deliveries.len(), 1, "one reset message is sent");
    let reset = &deliveries[0];
    assert_eq!(reset.to(), &["admin@example.com".to_string()]);
    assert_eq!(reset.subject(), "Reset your password");
    let text = reset.text().expect("reset mail has a text part");
    assert!(text.contains("/auth/password/reset?token="));
    let token = reset_token(text);
    let html = reset.html().expect("reset mail has an HTML part");
    assert!(
        html.contains("<a href=\""),
        "the HTML part has a link:\n{html}"
    );
    assert!(
        html.contains(&format!("/auth/password/reset?token={token}")),
        "the HTML link carries the reset token:\n{html}"
    );
    let message = reset.to_message().expect("reset mail becomes MIME");
    assert!(message.contains("Content-Type: multipart/alternative"));
    assert!(message.contains("Content-Type: text/plain"));
    assert!(message.contains("Content-Type: text/html"));

    let reset_response = app
        .call(
            Request::post("/auth/password/reset")
                .header("cookie", format!("{COOKIE}={anonymous}"))
                .form(format!(
                    "authenticity_token={csrf}&token={token}&password={NEW_PASSWORD}&password_confirmation={NEW_PASSWORD}"
                )),
        )
        .await;
    assert_eq!(
        reset_response.status,
        Status::SEE_OTHER,
        "POST reset returned {}: {}",
        reset_response.status,
        reset_response.body_string()
    );

    let deliveries = bridge.transport().deliveries();
    assert_eq!(deliveries.len(), 2, "the reset sends a security notice");
    let notice = &deliveries[1];
    assert_eq!(notice.to(), &["admin@example.com".to_string()]);
    assert_eq!(notice.subject(), "Your password was reset");
    assert!(notice
        .text()
        .expect("notice has a text part")
        .contains("The password for your blog account was reset."));
    assert!(notice
        .html()
        .expect("notice has an HTML part")
        .contains("Your password was reset"));

    let sign_in_page = app.call(Request::get("/auth/login")).await;
    assert_eq!(sign_in_page.status, Status::OK);
    let anonymous = sign_in_page
        .cookie(COOKIE)
        .expect("login page starts a session");
    let csrf = csrf_token(&sign_in_page.body_string());
    let signed_in = app
        .call(
            Request::post("/auth/login")
                .header("cookie", format!("{COOKIE}={anonymous}"))
                .form(format!(
                    "authenticity_token={csrf}&email=admin%40example.com&password={NEW_PASSWORD}"
                )),
        )
        .await;
    assert_eq!(
        signed_in.status,
        Status::SEE_OTHER,
        "login with the new password returned {}: {}",
        signed_in.status,
        signed_in.body_string()
    );
    let signed_in_cookie = signed_in.cookie(COOKIE).expect("login sets a session");
    let session = app
        .call(
            Request::get("/auth/session")
                .header("cookie", format!("{COOKIE}={signed_in_cookie}"))
                .header("accept", "application/json"),
        )
        .await;
    assert_eq!(session.status, Status::OK);
    assert!(
        session.body_string().contains("admin@example.com"),
        "the new session is signed in as the administrator"
    );
}
