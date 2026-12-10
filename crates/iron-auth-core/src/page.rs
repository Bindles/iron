//! HTML pages the core returns through the neutral `Reply`.

use crate::config::AuthConfig;
use crate::model::PublicUser;

/// The sign-in page.
pub(crate) fn login(config: &AuthConfig, csrf: &str, email: &str, error: Option<&str>) -> String {
    let error = error_block(error);
    let body = format!(
        "<h1>Welcome back</h1><p class=\"muted\">Sign in to {}.</p>{error}\
         <form method=\"post\" action=\"{}\">{}\
         <label>Email<input type=\"email\" name=\"email\" value=\"{}\" autocomplete=\"email\" required autofocus></label>\
         <label>Password<input type=\"password\" name=\"password\" autocomplete=\"current-password\" required></label>\
         <label class=\"check\"><input type=\"checkbox\" name=\"remember_me\" value=\"1\"> Keep me signed in</label>\
         <button type=\"submit\">Sign in</button></form>\
         <p class=\"links\"><a href=\"{}\">Create an account</a></p>",
        escape_html(&config.app_name),
        escape_html(&config.path("/login")),
        csrf_field(csrf),
        escape_html(email),
        escape_html(&config.path("/register")),
    );
    layout(config, "Sign in", &body)
}

/// The registration page.
pub(crate) fn register(
    config: &AuthConfig,
    csrf: &str,
    email: &str,
    error: Option<&str>,
) -> String {
    let error = error_block(error);
    let min = config.minimum_password_length;
    let body = format!(
        "<h1>Create your account</h1><p class=\"muted\">One email, one password, no ceremony.</p>{error}\
         <form method=\"post\" action=\"{}\">{}\
         <label>Email<input type=\"email\" name=\"email\" value=\"{}\" autocomplete=\"email\" required autofocus></label>\
         <label>Password<input type=\"password\" name=\"password\" autocomplete=\"new-password\" minlength=\"{min}\" required></label>\
         <label>Confirm password<input type=\"password\" name=\"password_confirmation\" autocomplete=\"new-password\" minlength=\"{min}\" required></label>\
         <button type=\"submit\">Create account</button></form>\
         <p class=\"links\"><a href=\"{}\">Already registered? Sign in</a></p>",
        escape_html(&config.path("/register")),
        csrf_field(csrf),
        escape_html(email),
        escape_html(&config.path("/login")),
    );
    layout(config, "Create account", &body)
}

/// The signed-in account page.
pub(crate) fn account(config: &AuthConfig, user: &PublicUser, csrf: &str) -> String {
    let body = format!(
        "<h1>Your account</h1>\
         <p class=\"muted\">Signed in as <strong>{}</strong>.</p>\
         <dl><dt>Email</dt><dd>{}</dd><dt>Sign-ins</dt><dd>{}</dd></dl>\
         <form method=\"post\" action=\"{}\">{}\
         <button type=\"submit\" class=\"secondary\">Sign out</button></form>\
         <p class=\"links\"><a href=\"/\">Back to the app</a></p>",
        escape_html(&user.email),
        escape_html(&user.email),
        user.sign_in_count,
        escape_html(&config.path("/logout")),
        csrf_field(csrf),
    );
    layout(config, "Your account", &body)
}

/// A simple message page.
pub(crate) fn message(
    config: &AuthConfig,
    title: &str,
    body: &str,
    link: Option<(&str, &str)>,
) -> String {
    let link = link
        .map(|(href, label)| {
            format!(
                "<p class=\"links\"><a href=\"{}\">{}</a></p>",
                escape_html(href),
                escape_html(label)
            )
        })
        .unwrap_or_default();
    layout(
        config,
        title,
        &format!(
            "<h1>{}</h1><p class=\"muted\">{}</p>{link}",
            escape_html(title),
            escape_html(body)
        ),
    )
}

fn layout(config: &AuthConfig, title: &str, body: &str) -> String {
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>{} · {}</title>\
         <style>{}</style></head><body><main>{body}</main></body></html>",
        escape_html(title),
        escape_html(&config.app_name),
        CSS
    )
}

fn csrf_field(csrf: &str) -> String {
    format!(
        "<input type=\"hidden\" name=\"authenticity_token\" value=\"{}\">",
        escape_html(csrf)
    )
}

fn error_block(error: Option<&str>) -> String {
    error
        .map(|error| {
            format!(
                "<p class=\"error\" role=\"alert\">{}</p>",
                escape_html(error)
            )
        })
        .unwrap_or_default()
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
font:16px/1.5 system-ui,-apple-system,Segoe UI,sans-serif}\
main{width:min(420px,calc(100% - 32px));padding:32px;border:1px solid #2b3038;border-radius:14px;background:#12161b}\
h1{margin:0 0 8px;font-size:1.7rem;letter-spacing:-.02em}\
.muted{color:#9aa4b2}.error{padding:10px 12px;border-radius:8px;background:#3a1d22;color:#ffb4bc}\
label{display:block;margin:14px 0 0;font-size:.9rem;color:#c8ced8}\
input[type=email],input[type=password]{display:block;width:100%;margin-top:6px;padding:10px 12px;\
border:1px solid #39414d;border-radius:8px;background:#0b0f14;color:#fff;font:inherit}\
.check{display:flex;gap:8px;align-items:center}.check input{width:auto}\
button{width:100%;margin-top:18px;padding:11px 14px;border:0;border-radius:8px;\
background:#e8663d;color:#fff;font:inherit;font-weight:650;cursor:pointer}\
button.secondary{background:#2d3540}.links{margin:18px 0 0;font-size:.9rem}\
a{color:#ff9b78}dl{display:grid;grid-template-columns:auto 1fr;gap:6px 16px;margin:18px 0}\
dt{color:#9aa4b2}dd{margin:0}";
