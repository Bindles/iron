//! Axum/Rocket HTTP parity for the browser auth routes.
//!
//! Both sides run the same core service over `MemoryStore`. Axum uses the
//! `tower-sessions` bridge, Rocket uses the adapter session store. Statuses,
//! redirects, HTML, JSON, CSRF, cookies and the security headers must agree.

mod support;

use serde_json::Value;
use support::*;

fn normalize_html(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let bytes = html.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        let rest = &html[index..];
        let token = rest
            .as_bytes()
            .windows(32)
            .position(|window| window.iter().all(|byte| byte.is_ascii_hexdigit()))
            .filter(|start| *start == 0);
        if token.is_some() && (rest.len() == 32 || !rest.as_bytes()[32].is_ascii_alphanumeric()) {
            out.push_str("<csrf>");
            index += 32;
            continue;
        }
        if rest.len() >= 19
            && rest.as_bytes()[4] == b'-'
            && rest.as_bytes()[7] == b'-'
            && rest.as_bytes()[10] == b' '
            && rest.as_bytes()[13] == b':'
            && rest.as_bytes()[16] == b':'
            && rest.as_bytes()[..4].iter().all(u8::is_ascii_digit)
        {
            out.push_str("<time>");
            index += 19;
            continue;
        }
        let ch = rest.chars().next().unwrap();
        out.push(ch);
        index += ch.len_utf8();
    }
    out
}

fn normalize_json(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, item) in map.iter_mut() {
                if key == "csrf_token" {
                    *item = Value::String("<csrf>".to_string());
                } else if key.ends_with("_at") && item.is_string() {
                    *item = Value::String("<time>".to_string());
                } else {
                    normalize_json(item);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                normalize_json(item);
            }
        }
        _ => {}
    }
}

fn normalized_json(captured: &Captured) -> Value {
    let mut value: Value = serde_json::from_slice(&captured.body).expect("a JSON response");
    if let Some(created) = value["user"]["created_at"].as_str() {
        assert_eq!(created.len(), 19, "created_at keeps the canonical shape");
    }
    normalize_json(&mut value);
    value
}

fn assert_header_parity(left: &Captured, right: &Captured) {
    for name in [
        "content-type",
        "cache-control",
        "x-content-type-options",
        "x-frame-options",
        "referrer-policy",
        "location",
    ] {
        assert_eq!(
            left.header(name),
            right.header(name),
            "header `{name}` differs\nleft: {}\nright: {}",
            left.text(),
            right.text()
        );
    }
}

fn assert_security_headers(captured: &Captured) {
    assert_eq!(
        captured.header("cache-control").as_deref(),
        Some("no-store")
    );
    assert_eq!(
        captured.header("x-content-type-options").as_deref(),
        Some("nosniff")
    );
    assert_eq!(captured.header("x-frame-options").as_deref(), Some("DENY"));
    assert_eq!(
        captured.header("referrer-policy").as_deref(),
        Some("same-origin")
    );
}

fn assert_cookie_parity(left: &Captured, right: &Captured) {
    for name in [COOKIE, REMEMBER_COOKIE] {
        assert_eq!(
            cookie_flags(name, left),
            cookie_flags(name, right),
            "cookie `{name}` flags differ"
        );
    }
}

fn assert_body_parity(left: &Captured, right: &Captured, context: &str) {
    let left_html = normalize_html(&left.text());
    let right_html = normalize_html(&right.text());
    assert_eq!(left_html, right_html, "{context}: body differs");
}

fn form(csrf: &str) -> String {
    format!(
        "email=ada%40example.com&password={}&password_confirmation={}&authenticity_token={csrf}",
        PASSWORD.replace(' ', "+"),
        PASSWORD.replace(' ', "+")
    )
}

#[tokio::test]
async fn axum_and_rocket_agree_on_the_html_browser_flow() {
    let axum = axum_app();
    let rocket = rocket_client().await;
    let mut axum_jar = std::collections::BTreeMap::new();
    let mut rocket_jar = std::collections::BTreeMap::new();

    let left = axum_send(
        &axum,
        &mut axum_jar,
        "GET",
        "/auth",
        &[("accept", "text/html")],
        "",
    )
    .await;
    let right = rocket_send(
        &rocket,
        &mut rocket_jar,
        "GET",
        "/auth",
        &[("accept", "text/html")],
        "",
    )
    .await;
    assert_eq!(left.status, 303);
    assert_eq!(left.status, right.status);
    assert_eq!(left.header("location").as_deref(), Some("/auth/login"));
    assert_header_parity(&left, &right);

    let left = axum_send(
        &axum,
        &mut axum_jar,
        "GET",
        "/auth/account",
        &[("accept", "text/html")],
        "",
    )
    .await;
    let right = rocket_send(
        &rocket,
        &mut rocket_jar,
        "GET",
        "/auth/account",
        &[("accept", "text/html")],
        "",
    )
    .await;
    assert_eq!(left.status, 303);
    assert_eq!(left.status, right.status);
    assert_header_parity(&left, &right);

    let left = axum_send(
        &axum,
        &mut axum_jar,
        "GET",
        "/auth/password/reset?token=abc123",
        &[("accept", "text/html")],
        "",
    )
    .await;
    let right = rocket_send(
        &rocket,
        &mut rocket_jar,
        "GET",
        "/auth/password/reset?token=abc123",
        &[("accept", "text/html")],
        "",
    )
    .await;
    assert_eq!(left.status, 200);
    assert_eq!(left.status, right.status);
    assert!(left.text().contains("name=\"token\" value=\"abc123\""));
    assert!(right.text().contains("name=\"token\" value=\"abc123\""));
    assert_header_parity(&left, &right);
    assert_body_parity(&left, &right, "reset page");

    let left = axum_send(
        &axum,
        &mut axum_jar,
        "GET",
        "/auth/register",
        &[("accept", "text/html")],
        "",
    )
    .await;
    let right = rocket_send(
        &rocket,
        &mut rocket_jar,
        "GET",
        "/auth/register",
        &[("accept", "text/html")],
        "",
    )
    .await;
    assert_eq!(left.status, 200);
    assert_eq!(left.status, right.status);
    assert_header_parity(&left, &right);
    assert_cookie_parity(&left, &right);
    assert_security_headers(&left);
    assert_body_parity(&left, &right, "register page");

    let left = axum_send(
        &axum,
        &mut axum_jar,
        "HEAD",
        "/auth/login",
        &[("accept", "text/html")],
        "",
    )
    .await;
    let right = rocket_send(
        &rocket,
        &mut rocket_jar,
        "HEAD",
        "/auth/login",
        &[("accept", "text/html")],
        "",
    )
    .await;
    assert_eq!(left.status, 200);
    assert_eq!(left.status, right.status);
    assert!(left.body.is_empty());
    assert!(right.body.is_empty());
    assert_header_parity(&left, &right);
    assert_cookie_parity(&left, &right);
    assert_security_headers(&left);

    let left = axum_send(
        &axum,
        &mut axum_jar,
        "GET",
        "/auth/login",
        &[("accept", "text/html")],
        "",
    )
    .await;
    let right = rocket_send(
        &rocket,
        &mut rocket_jar,
        "GET",
        "/auth/login",
        &[("accept", "text/html")],
        "",
    )
    .await;
    assert_eq!(left.status, 200);
    assert_eq!(left.status, right.status);
    assert_header_parity(&left, &right);
    assert_cookie_parity(&left, &right);
    assert_body_parity(&left, &right, "login page");
    let axum_csrf = csrf(&left.text());
    let rocket_csrf = csrf(&right.text());

    let left = axum_send(
        &axum,
        &mut axum_jar,
        "POST",
        "/auth/register",
        &[],
        &form(&axum_csrf),
    )
    .await;
    let right = rocket_send(
        &rocket,
        &mut rocket_jar,
        "POST",
        "/auth/register",
        &[],
        &form(&rocket_csrf),
    )
    .await;
    assert_eq!(left.status, 303);
    assert_eq!(left.status, right.status);
    assert_eq!(left.header("location").as_deref(), Some("/"));
    assert_header_parity(&left, &right);
    assert_cookie_parity(&left, &right);
    assert!(cookie(COOKIE, &left).is_some());
    assert!(cookie(COOKIE, &right).is_some());

    let mut axum_login_jar = std::collections::BTreeMap::new();
    let mut rocket_login_jar = std::collections::BTreeMap::new();
    let left = axum_send(
        &axum,
        &mut axum_login_jar,
        "GET",
        "/auth/login",
        &[("accept", "text/html")],
        "",
    )
    .await;
    let right = rocket_send(
        &rocket,
        &mut rocket_login_jar,
        "GET",
        "/auth/login",
        &[("accept", "text/html")],
        "",
    )
    .await;
    let axum_csrf = csrf(&left.text());
    let rocket_csrf = csrf(&right.text());
    let axum_login = format!(
        "email=ada%40example.com&password={}&remember_me=1&authenticity_token={axum_csrf}",
        PASSWORD.replace(' ', "+")
    );
    let rocket_login = format!(
        "email=ada%40example.com&password={}&remember_me=1&authenticity_token={rocket_csrf}",
        PASSWORD.replace(' ', "+")
    );
    let left = axum_send(
        &axum,
        &mut axum_login_jar,
        "POST",
        "/auth/login",
        &[],
        &axum_login,
    )
    .await;
    let right = rocket_send(
        &rocket,
        &mut rocket_login_jar,
        "POST",
        "/auth/login",
        &[],
        &rocket_login,
    )
    .await;
    assert_eq!(left.status, 303);
    assert_eq!(left.status, right.status);
    assert_header_parity(&left, &right);
    assert_cookie_parity(&left, &right);
    assert!(cookie(REMEMBER_COOKIE, &left).is_some());
    assert!(cookie(REMEMBER_COOKIE, &right).is_some());
    let axum_max_age = remember_max_age(&left).expect("a remember Max-Age");
    assert!(axum_max_age > 0);
    assert_eq!(axum_max_age, remember_max_age(&right).unwrap());

    let left = axum_send(
        &axum,
        &mut axum_login_jar,
        "GET",
        "/auth/session",
        &[("accept", "application/json")],
        "",
    )
    .await;
    let right = rocket_send(
        &rocket,
        &mut rocket_login_jar,
        "GET",
        "/auth/session",
        &[("accept", "application/json")],
        "",
    )
    .await;
    assert_eq!(left.status, 200);
    assert_eq!(left.status, right.status);
    assert_header_parity(&left, &right);
    let axum_session = normalized_json(&left);
    assert_eq!(axum_session["user"]["email"], "ada@example.com");
    assert_eq!(axum_session["user"]["sign_in_count"], 2);
    assert_eq!(axum_session, normalized_json(&right));
    let axum_csrf = serde_json::from_slice::<Value>(&left.body).unwrap()["csrf_token"]
        .as_str()
        .unwrap()
        .to_string();
    let rocket_csrf = serde_json::from_slice::<Value>(&right.body).unwrap()["csrf_token"]
        .as_str()
        .unwrap()
        .to_string();

    let left = axum_send(
        &axum,
        &mut axum_login_jar,
        "GET",
        "/auth/account",
        &[("accept", "text/html")],
        "",
    )
    .await;
    let right = rocket_send(
        &rocket,
        &mut rocket_login_jar,
        "GET",
        "/auth/account",
        &[("accept", "text/html")],
        "",
    )
    .await;
    assert_eq!(left.status, 200);
    assert_eq!(left.status, right.status);
    assert_header_parity(&left, &right);
    assert_body_parity(&left, &right, "account page");

    let mut resumed_axum = std::collections::BTreeMap::new();
    resumed_axum.insert(
        REMEMBER_COOKIE.to_string(),
        axum_login_jar[REMEMBER_COOKIE].clone(),
    );
    let mut resumed_rocket = std::collections::BTreeMap::new();
    resumed_rocket.insert(
        REMEMBER_COOKIE.to_string(),
        rocket_login_jar[REMEMBER_COOKIE].clone(),
    );
    let left = axum_send(
        &axum,
        &mut resumed_axum,
        "GET",
        "/auth/session",
        &[("accept", "application/json")],
        "",
    )
    .await;
    let right = rocket_send(
        &rocket,
        &mut resumed_rocket,
        "GET",
        "/auth/session",
        &[("accept", "application/json")],
        "",
    )
    .await;
    assert_eq!(left.status, 200);
    assert_eq!(left.status, right.status);
    assert_header_parity(&left, &right);
    assert_cookie_parity(&left, &right);
    assert_eq!(normalized_json(&left)["user"]["email"], "ada@example.com");
    assert_eq!(normalized_json(&left), normalized_json(&right));

    let left = axum_send(
        &axum,
        &mut axum_login_jar,
        "POST",
        "/auth/logout",
        &[],
        &format!("authenticity_token={axum_csrf}"),
    )
    .await;
    let right = rocket_send(
        &rocket,
        &mut rocket_login_jar,
        "POST",
        "/auth/logout",
        &[],
        &format!("authenticity_token={rocket_csrf}"),
    )
    .await;
    assert_eq!(left.status, 303);
    assert_eq!(left.status, right.status);
    assert_header_parity(&left, &right);
    assert!(cookie(REMEMBER_COOKIE, &left)
        .unwrap()
        .to_ascii_lowercase()
        .contains("max-age=0"));
    assert!(cookie(REMEMBER_COOKIE, &right)
        .unwrap()
        .to_ascii_lowercase()
        .contains("max-age=0"));

    let left = axum_send(
        &axum,
        &mut axum_login_jar,
        "GET",
        "/auth/session",
        &[("accept", "application/json")],
        "",
    )
    .await;
    let right = rocket_send(
        &rocket,
        &mut rocket_login_jar,
        "GET",
        "/auth/session",
        &[("accept", "application/json")],
        "",
    )
    .await;
    assert!(normalized_json(&left)["user"].is_null());
    assert!(normalized_json(&right)["user"].is_null());

    let left = axum_send(&axum, &mut axum_login_jar, "GET", "/auth/nope", &[], "").await;
    let right = rocket_send(&rocket, &mut rocket_login_jar, "GET", "/auth/nope", &[], "").await;
    assert_eq!(left.status, 404);
    assert_eq!(left.status, right.status);
    assert_header_parity(&left, &right);
    assert_security_headers(&left);
    assert_body_parity(&left, &right, "404 page");

    let left = axum_send(&axum, &mut axum_login_jar, "GET", "/auth/logout", &[], "").await;
    let right = rocket_send(
        &rocket,
        &mut rocket_login_jar,
        "GET",
        "/auth/logout",
        &[],
        "",
    )
    .await;
    assert_eq!(left.status, 405);
    assert_eq!(left.status, right.status);
    assert_header_parity(&left, &right);

    let oversized = "a".repeat(70 * 1024);
    let mut fresh_axum = std::collections::BTreeMap::new();
    let mut fresh_rocket = std::collections::BTreeMap::new();
    let left = axum_send(
        &axum,
        &mut fresh_axum,
        "POST",
        "/auth/login",
        &[],
        &oversized,
    )
    .await;
    let right = rocket_send(
        &rocket,
        &mut fresh_rocket,
        "POST",
        "/auth/login",
        &[],
        &oversized,
    )
    .await;
    assert_eq!(left.status, 413);
    assert_eq!(left.status, right.status);
    assert_header_parity(&left, &right);
    assert_body_parity(&left, &right, "413 page");
    assert_security_headers(&left);
}

#[tokio::test]
async fn axum_and_rocket_agree_on_query_tokens_and_json() {
    let axum = axum_app();
    let rocket = rocket_client().await;
    let mut axum_jar = std::collections::BTreeMap::new();
    let mut rocket_jar = std::collections::BTreeMap::new();

    for (path, page) in [
        ("/auth/confirmation", "Resend confirmation"),
        ("/auth/unlock", "Unlock your account"),
        ("/auth/magic", "Sign in without a password"),
    ] {
        let left = axum_send(
            &axum,
            &mut axum_jar,
            "GET",
            path,
            &[("accept", "text/html")],
            "",
        )
        .await;
        let right = rocket_send(
            &rocket,
            &mut rocket_jar,
            "GET",
            path,
            &[("accept", "text/html")],
            "",
        )
        .await;
        assert_eq!(left.status, 200, "{path} without a token");
        assert_eq!(left.status, right.status);
        assert!(left.text().contains(page));
        assert!(right.text().contains(page));
        assert_header_parity(&left, &right);
        assert_body_parity(&left, &right, path);

        let uri = format!("{path}?token=abc123");
        let left = axum_send(
            &axum,
            &mut axum_jar,
            "GET",
            &uri,
            &[("accept", "text/html")],
            "",
        )
        .await;
        let right = rocket_send(
            &rocket,
            &mut rocket_jar,
            "GET",
            &uri,
            &[("accept", "text/html")],
            "",
        )
        .await;
        assert_eq!(left.status, 422, "{path} with a bad token");
        assert_eq!(left.status, right.status);
        assert!(left.text().contains("That link is invalid or has expired."));
        assert!(right
            .text()
            .contains("That link is invalid or has expired."));
        assert_header_parity(&left, &right);
        assert_body_parity(&left, &right, &uri);
    }

    let mut axum_jar = std::collections::BTreeMap::new();
    let mut rocket_jar = std::collections::BTreeMap::new();
    let left = axum_send(
        &axum,
        &mut axum_jar,
        "GET",
        "/auth/login",
        &[("accept", "text/html")],
        "",
    )
    .await;
    let right = rocket_send(
        &rocket,
        &mut rocket_jar,
        "GET",
        "/auth/login",
        &[("accept", "text/html")],
        "",
    )
    .await;
    let axum_csrf = csrf(&left.text());
    let rocket_csrf = csrf(&right.text());
    let registration = format!(
        r#"{{"email":"grace@example.com","password":"{PASSWORD}","password_confirmation":"{PASSWORD}"}}"#
    );
    let left = axum_send(
        &axum,
        &mut axum_jar,
        "POST",
        "/auth/register",
        &[
            ("content-type", "application/json"),
            ("x-csrf-token", &axum_csrf),
        ],
        &registration,
    )
    .await;
    let right = rocket_send(
        &rocket,
        &mut rocket_jar,
        "POST",
        "/auth/register",
        &[
            ("content-type", "application/json"),
            ("x-csrf-token", &rocket_csrf),
        ],
        &registration,
    )
    .await;
    assert_eq!(left.status, 201);
    assert_eq!(left.status, right.status);
    assert_header_parity(&left, &right);
    assert_eq!(normalized_json(&left)["user"]["email"], "grace@example.com");
    assert_eq!(normalized_json(&left), normalized_json(&right));

    let left = axum_send(
        &axum,
        &mut axum_jar,
        "GET",
        "/auth/session",
        &[("accept", "application/json")],
        "",
    )
    .await;
    let right = rocket_send(
        &rocket,
        &mut rocket_jar,
        "GET",
        "/auth/session",
        &[("accept", "application/json")],
        "",
    )
    .await;
    let axum_csrf = serde_json::from_slice::<Value>(&left.body).unwrap()["csrf_token"]
        .as_str()
        .unwrap()
        .to_string();
    let rocket_csrf = serde_json::from_slice::<Value>(&right.body).unwrap()["csrf_token"]
        .as_str()
        .unwrap()
        .to_string();
    let left = axum_send(
        &axum,
        &mut axum_jar,
        "POST",
        "/auth/register",
        &[
            ("content-type", "application/json"),
            ("x-csrf-token", &axum_csrf),
        ],
        &registration,
    )
    .await;
    let right = rocket_send(
        &rocket,
        &mut rocket_jar,
        "POST",
        "/auth/register",
        &[
            ("content-type", "application/json"),
            ("x-csrf-token", &rocket_csrf),
        ],
        &registration,
    )
    .await;
    assert_eq!(left.status, 422);
    assert_eq!(left.status, right.status);
    assert_eq!(normalized_json(&left), normalized_json(&right));

    let login = format!(r#"{{"email":"grace@example.com","password":"{PASSWORD}"}}"#);
    let left = axum_send(
        &axum,
        &mut axum_jar,
        "POST",
        "/auth/login",
        &[
            ("content-type", "application/json"),
            ("x-csrf-token", &axum_csrf),
        ],
        &login,
    )
    .await;
    let right = rocket_send(
        &rocket,
        &mut rocket_jar,
        "POST",
        "/auth/login",
        &[
            ("content-type", "application/json"),
            ("x-csrf-token", &rocket_csrf),
        ],
        &login,
    )
    .await;
    assert_eq!(left.status, 200);
    assert_eq!(left.status, right.status);
    assert_header_parity(&left, &right);
    assert_eq!(normalized_json(&left)["user"]["email"], "grace@example.com");
    assert_eq!(normalized_json(&left)["remember"].as_bool(), Some(false));
    assert_eq!(normalized_json(&left), normalized_json(&right));
}
