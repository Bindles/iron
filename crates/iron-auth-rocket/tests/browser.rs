//! End-to-end browser-route tests for the native Rocket adapter.

mod support;

use std::collections::BTreeMap;

use iron_auth_core::MAX_REQUEST_BODY;
use serde_json::Value;
use support::*;

type Jar = BTreeMap<String, String>;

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

fn form(token: &str) -> String {
    format!(
        "email=ada%40example.com&password={}&password_confirmation={}&authenticity_token={token}",
        PASSWORD.replace(' ', "+"),
        PASSWORD.replace(' ', "+")
    )
}

#[tokio::test]
async fn login_page_has_csrf_security_headers_and_a_session_cookie() {
    let client = rocket_client().await;
    let mut jar = Jar::new();

    let response = rocket_send(
        &client,
        &mut jar,
        "GET",
        "/auth/login",
        &[("accept", "text/html")],
        "",
    )
    .await;
    assert_eq!(response.status, 200);
    assert_eq!(
        response.header("content-type").as_deref(),
        Some("text/html; charset=utf-8")
    );
    assert_security_headers(&response);
    let html = response.text();
    assert!(html.contains("Welcome back"), "{html}");
    assert!(!csrf(&html).is_empty());
    let flags = cookie_flags(COOKIE, &response).expect("a session cookie");
    assert_eq!(flags.get("path").map(String::as_str), Some("/"));
    assert!(flags.contains_key("httponly"));
    assert_eq!(flags.get("samesite").map(String::as_str), Some("lax"));
    assert!(!flags.contains_key("secure"));
}

#[tokio::test]
async fn route_redirects_unknown_and_wrong_method_use_core_responses() {
    let client = rocket_client().await;
    let mut jar = Jar::new();

    let root = rocket_send(
        &client,
        &mut jar,
        "GET",
        "/auth",
        &[("accept", "text/html")],
        "",
    )
    .await;
    assert_eq!(root.status, 303);
    assert_eq!(root.header("location").as_deref(), Some("/auth/login"));
    assert_security_headers(&root);

    let account = rocket_send(
        &client,
        &mut jar,
        "GET",
        "/auth/account",
        &[("accept", "text/html")],
        "",
    )
    .await;
    assert_eq!(account.status, 303);
    assert_eq!(account.header("location").as_deref(), Some("/auth/login"));

    let missing = rocket_send(&client, &mut jar, "GET", "/auth/nope", &[], "").await;
    assert_eq!(missing.status, 404);
    assert_security_headers(&missing);

    let wrong_method = rocket_send(&client, &mut jar, "GET", "/auth/logout", &[], "").await;
    assert_eq!(wrong_method.status, 405);

    let outside = rocket_send(&client, &mut jar, "GET", "/authx", &[], "").await;
    assert_eq!(outside.status, 404);
}

#[tokio::test]
async fn token_links_read_the_query_string() {
    let client = rocket_client().await;
    let mut jar = Jar::new();

    let reset = rocket_send(
        &client,
        &mut jar,
        "GET",
        "/auth/password/reset?token=abc123",
        &[],
        "",
    )
    .await;
    assert_eq!(reset.status, 200);
    assert!(reset.text().contains("name=\"token\" value=\"abc123\""));

    for (path, page) in [
        ("/auth/confirmation", "Resend confirmation"),
        ("/auth/unlock", "Unlock your account"),
        ("/auth/magic", "Sign in without a password"),
    ] {
        let without = rocket_send(&client, &mut jar, "GET", path, &[], "").await;
        assert_eq!(without.status, 200, "{path} without a token");
        assert!(without.text().contains(page), "{path} page heading");

        let uri = format!("{path}?token=abc123");
        let with = rocket_send(&client, &mut jar, "GET", &uri, &[], "").await;
        assert_eq!(with.status, 422, "{path} with a bad token");
        assert!(
            with.text().contains("That link is invalid or has expired."),
            "{path} did not read the query token"
        );
        assert_security_headers(&with);
    }
}

#[tokio::test]
async fn full_register_login_session_logout_flow() {
    let client = rocket_client().await;
    let mut jar = Jar::new();

    let login_page = rocket_send(
        &client,
        &mut jar,
        "GET",
        "/auth/login",
        &[("accept", "text/html")],
        "",
    )
    .await;
    let login_csrf = csrf(&login_page.text());

    // A POST without the CSRF token is refused before the core runs.
    let mut no_csrf = jar.clone();
    let missing = rocket_send(
        &client,
        &mut no_csrf,
        "POST",
        "/auth/login",
        &[],
        &format!(
            "email=ada%40example.com&password={}",
            PASSWORD.replace(' ', "+")
        ),
    )
    .await;
    assert_eq!(missing.status, 403);
    assert_security_headers(&missing);

    let register = rocket_send(
        &client,
        &mut jar,
        "POST",
        "/auth/register",
        &[],
        &form(&login_csrf),
    )
    .await;
    assert_eq!(register.status, 303);
    assert_eq!(register.header("location").as_deref(), Some("/"));
    assert!(cookie(COOKIE, &register).is_some());

    let mut fresh = Jar::new();
    let login_page = rocket_send(
        &client,
        &mut fresh,
        "GET",
        "/auth/login",
        &[("accept", "text/html")],
        "",
    )
    .await;
    let login_csrf = csrf(&login_page.text());
    let login = rocket_send(
        &client,
        &mut fresh,
        "POST",
        "/auth/login",
        &[],
        &format!(
            "email=ada%40example.com&password={}&remember_me=1&authenticity_token={login_csrf}",
            PASSWORD.replace(' ', "+")
        ),
    )
    .await;
    assert_eq!(login.status, 303);
    assert_eq!(login.header("location").as_deref(), Some("/"));
    assert!(cookie(COOKIE, &login).is_some());
    let remember = cookie(REMEMBER_COOKIE, &login).expect("a remember cookie");
    assert!(remember.to_ascii_lowercase().contains("max-age="));
    assert!(remember_max_age(&login).unwrap() > 0);

    let session = rocket_send(
        &client,
        &mut fresh,
        "GET",
        "/auth/session",
        &[("accept", "application/json")],
        "",
    )
    .await;
    assert_eq!(session.status, 200);
    let json: Value = serde_json::from_slice(&session.body).unwrap();
    assert_eq!(json["user"]["email"], "ada@example.com");
    assert_eq!(json["user"]["sign_in_count"], 2);
    let token = json["csrf_token"].as_str().unwrap().to_string();

    let account = rocket_send(
        &client,
        &mut fresh,
        "GET",
        "/auth/account",
        &[("accept", "text/html")],
        "",
    )
    .await;
    assert_eq!(account.status, 200);
    assert!(account.text().contains("ada@example.com"));

    let mut resumed = Jar::new();
    resumed.insert(REMEMBER_COOKIE.to_string(), fresh[REMEMBER_COOKIE].clone());
    let session = rocket_send(
        &client,
        &mut resumed,
        "GET",
        "/auth/session",
        &[("accept", "application/json")],
        "",
    )
    .await;
    assert_eq!(session.status, 200);
    let resumed_json: Value = serde_json::from_slice(&session.body).unwrap();
    assert_eq!(resumed_json["user"]["email"], "ada@example.com");

    let logout = rocket_send(
        &client,
        &mut fresh,
        "POST",
        "/auth/logout",
        &[],
        &format!("authenticity_token={token}"),
    )
    .await;
    assert_eq!(logout.status, 303);
    assert_eq!(logout.header("location").as_deref(), Some("/auth/login"));
    let cleared = cookie(REMEMBER_COOKIE, &logout).expect("a cleared remember cookie");
    assert!(cleared.to_ascii_lowercase().contains("max-age=0"));

    let after = rocket_send(
        &client,
        &mut fresh,
        "GET",
        "/auth/session",
        &[("accept", "application/json")],
        "",
    )
    .await;
    assert_eq!(after.status, 200);
    let json: Value = serde_json::from_slice(&after.body).unwrap();
    assert!(json["user"].is_null());
}

#[tokio::test]
async fn json_registration_and_login_flow() {
    let client = rocket_client().await;
    let mut jar = Jar::new();
    let login_page = rocket_send(
        &client,
        &mut jar,
        "GET",
        "/auth/login",
        &[("accept", "text/html")],
        "",
    )
    .await;
    let token = csrf(&login_page.text());

    let registration = format!(
        r#"{{"email":"grace@example.com","password":"{PASSWORD}","password_confirmation":"{PASSWORD}"}}"#
    );
    let registered = rocket_send(
        &client,
        &mut jar,
        "POST",
        "/auth/register",
        &[
            ("content-type", "application/json"),
            ("x-csrf-token", &token),
        ],
        &registration,
    )
    .await;
    assert_eq!(registered.status, 201);
    let json: Value = serde_json::from_slice(&registered.body).unwrap();
    assert_eq!(json["user"]["email"], "grace@example.com");

    let session = rocket_send(
        &client,
        &mut jar,
        "GET",
        "/auth/session",
        &[("accept", "application/json")],
        "",
    )
    .await;
    let json: Value = serde_json::from_slice(&session.body).unwrap();
    let token = json["csrf_token"].as_str().unwrap().to_string();

    let duplicate = rocket_send(
        &client,
        &mut jar,
        "POST",
        "/auth/register",
        &[
            ("content-type", "application/json"),
            ("x-csrf-token", &token),
        ],
        &registration,
    )
    .await;
    assert_eq!(duplicate.status, 422);

    let login = format!(r#"{{"email":"grace@example.com","password":"{PASSWORD}"}}"#);
    let signed_in = rocket_send(
        &client,
        &mut jar,
        "POST",
        "/auth/login",
        &[
            ("content-type", "application/json"),
            ("x-csrf-token", &token),
        ],
        &login,
    )
    .await;
    assert_eq!(signed_in.status, 200);
    let json: Value = serde_json::from_slice(&signed_in.body).unwrap();
    assert_eq!(json["user"]["email"], "grace@example.com");
    assert_eq!(json["remember"].as_bool(), Some(false));

    let mut wrong_jar = Jar::new();
    let page = rocket_send(
        &client,
        &mut wrong_jar,
        "GET",
        "/auth/login",
        &[("accept", "text/html")],
        "",
    )
    .await;
    let token = csrf(&page.text());
    let wrong = rocket_send(
        &client,
        &mut wrong_jar,
        "POST",
        "/auth/login",
        &[
            ("content-type", "application/json"),
            ("x-csrf-token", &token),
        ],
        r#"{"email":"grace@example.com","password":"wrong-password"}"#,
    )
    .await;
    assert_eq!(wrong.status, 401);
    let json: Value = serde_json::from_slice(&wrong.body).unwrap();
    assert_eq!(json["error"]["message"], "Invalid email or password.");
}

#[tokio::test]
async fn oversized_body_is_413_and_head_strips_the_body() {
    let client = rocket_client().await;
    let mut jar = Jar::new();

    let get = rocket_send(
        &client,
        &mut jar,
        "GET",
        "/auth/login",
        &[("accept", "text/html")],
        "",
    )
    .await;
    let mut head_jar = jar.clone();
    let head = rocket_send(
        &client,
        &mut head_jar,
        "HEAD",
        "/auth/login",
        &[("accept", "text/html")],
        "",
    )
    .await;
    assert_eq!(head.status, 200);
    assert!(head.body.is_empty());
    assert_eq!(head.header("content-type"), get.header("content-type"));
    assert_eq!(
        head.header("content-length"),
        Some(get.body.len().to_string())
    );
    assert_security_headers(&head);

    let mut fresh = jar.clone();
    let page = rocket_send(
        &client,
        &mut fresh,
        "GET",
        "/auth/login",
        &[("accept", "text/html")],
        "",
    )
    .await;
    let token = csrf(&page.text());
    let oversized_body = format!(
        "email=ada%40example.com&authenticity_token={token}&password={}",
        "x".repeat(MAX_REQUEST_BODY)
    );
    assert!(oversized_body.len() > MAX_REQUEST_BODY);
    let response = rocket_send(
        &client,
        &mut fresh,
        "POST",
        "/auth/login",
        &[],
        &oversized_body,
    )
    .await;
    assert_eq!(response.status, 413);
    assert_eq!(
        response.header("content-type").as_deref(),
        Some("text/plain; charset=utf-8")
    );
    assert_eq!(response.text(), "Request body is too large.");
    assert_security_headers(&response);
}

#[tokio::test]
async fn malformed_json_is_a_400() {
    let client = rocket_client().await;
    let mut jar = Jar::new();
    let page = rocket_send(
        &client,
        &mut jar,
        "GET",
        "/auth/login",
        &[("accept", "text/html")],
        "",
    )
    .await;
    let token = csrf(&page.text());
    let response = rocket_send(
        &client,
        &mut jar,
        "POST",
        "/auth/register",
        &[
            ("content-type", "application/json"),
            ("x-csrf-token", &token),
        ],
        "{not json",
    )
    .await;
    assert_eq!(response.status, 400);
    assert_security_headers(&response);
}

#[tokio::test]
async fn current_user_extractor_reads_the_host_session() {
    let client = rocket_app_with_routes().await;
    let mut jar = Jar::new();

    let home = rocket_send(&client, &mut jar, "GET", "/", &[], "").await;
    assert_eq!(home.status, 200);
    assert_eq!(home.text(), "home");

    let anonymous = rocket_send(&client, &mut jar, "GET", "/whoami", &[], "").await;
    assert_eq!(anonymous.status, 200);
    assert_eq!(anonymous.text(), "anonymous");

    let register_page = rocket_send(
        &client,
        &mut jar,
        "GET",
        "/auth/register",
        &[("accept", "text/html")],
        "",
    )
    .await;
    let token = csrf(&register_page.text());
    let registered = rocket_send(
        &client,
        &mut jar,
        "POST",
        "/auth/register",
        &[],
        &form(&token),
    )
    .await;
    assert_eq!(registered.status, 303);

    let signed_in = rocket_send(&client, &mut jar, "GET", "/whoami", &[], "").await;
    assert_eq!(signed_in.status, 200);
    assert_eq!(signed_in.text(), "ada@example.com");

    let helper = rocket_send(&client, &mut jar, "GET", "/whoami-helper", &[], "").await;
    assert_eq!(helper.status, 200);
    assert_eq!(helper.text(), "ada@example.com");
}

#[tokio::test]
async fn bridge_preserves_non_auth_session_data() {
    let client = rocket_app_with_routes().await;
    let mut jar = Jar::new();

    let seeded = rocket_send(&client, &mut jar, "GET", "/seed", &[], "").await;
    assert_eq!(seeded.status, 200);
    assert!(cookie(COOKIE, &seeded).is_some());

    let page = rocket_send(
        &client,
        &mut jar,
        "GET",
        "/auth/register",
        &[("accept", "text/html")],
        "",
    )
    .await;
    let token = csrf(&page.text());
    let registered = rocket_send(
        &client,
        &mut jar,
        "POST",
        "/auth/register",
        &[],
        &form(&token),
    )
    .await;
    assert_eq!(registered.status, 303);
    assert!(cookie(COOKIE, &registered).is_some());

    let note = rocket_send(&client, &mut jar, "GET", "/note", &[], "").await;
    assert_eq!(note.status, 200);
    assert_eq!(note.text(), "kept");
}

#[tokio::test]
async fn a_missing_session_layer_never_signs_in() {
    let client = rocket_app_without_session().await;
    let mut jar = Jar::new();

    let page = rocket_send(
        &client,
        &mut jar,
        "GET",
        "/auth/login",
        &[("accept", "text/html")],
        "",
    )
    .await;
    assert_eq!(page.status, 200);
    assert!(
        cookie(COOKIE, &page).is_none(),
        "no session cookie without middleware"
    );

    let token = csrf(&page.text());
    let registered = rocket_send(
        &client,
        &mut jar,
        "POST",
        "/auth/register",
        &[],
        &form(&token),
    )
    .await;
    assert_eq!(
        registered.status, 403,
        "the detached session has no CSRF token"
    );

    let session = rocket_send(
        &client,
        &mut jar,
        "GET",
        "/auth/session",
        &[("accept", "application/json")],
        "",
    )
    .await;
    let json: Value = serde_json::from_slice(&session.body).unwrap();
    assert!(json["user"].is_null());
}
