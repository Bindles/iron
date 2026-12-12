//! HTTP-level tests for the API-token management routes.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use http::{Method, StatusCode};
use iron_auth_core::{
    totp_code, Auth, AuthConfig, AuthStore, Body, CookieConfig, MemorySession, MemoryStore, Params,
    Reply, RequestData, Session,
};

const PASSWORD: &str = "correct horse battery staple";

fn service() -> (Auth, Arc<MemoryStore>) {
    let store = Arc::new(MemoryStore::new());
    let auth = Auth::new(
        store.clone(),
        AuthConfig::default(),
        CookieConfig::default(),
    )
    .unwrap();
    (auth, store)
}

fn request(method: Method, path: &str) -> RequestData {
    RequestData::new(method, path)
}

fn params(pairs: &[(&str, &str)]) -> Params {
    let mut params = Params::new();
    for (key, value) in pairs {
        params.insert(*key, *value);
    }
    params
}

fn header<'a>(reply: &'a Reply, name: &str) -> Option<&'a str> {
    reply
        .headers
        .iter()
        .find(|(header, _)| header.as_str() == name)
        .and_then(|(_, value)| value.to_str().ok())
}

fn raw_from_html(html: &str) -> String {
    html.split("<p class=\"secret\"><code>")
        .nth(1)
        .expect("a raw token block")
        .split("</code>")
        .next()
        .unwrap()
        .to_string()
}

async fn signed_in(auth: &Auth, email: &str, password: &str) -> MemorySession {
    auth.register(email, password, password).await.unwrap();
    let mut session = MemorySession::new();
    auth.sign_in(email, password, false, None, &mut session)
        .await
        .unwrap();
    session
}

async fn issue(
    auth: &Auth,
    session: &mut MemorySession,
    json: bool,
    name: &str,
    days: &str,
) -> Reply {
    let mut post = request(Method::POST, "/api-tokens");
    post.params = params(&[("name", name), ("expires_in_days", days)]);
    post.wants_json = json;
    post.csrf_submitted = Some(session.csrf_token().to_string());
    auth.handle(post, session).await
}

#[tokio::test]
async fn scoped_tokens_require_an_exact_scope_and_legacy_tokens_stay_unrestricted() {
    let (auth, store) = service();
    let user = auth
        .register("scopes@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let issued = auth
        .issue_api_token_with_scopes(
            user.id,
            "cli",
            Duration::from_secs(3_600),
            &[
                "Posts:Write".to_string(),
                "posts:read".to_string(),
                "posts:read".to_string(),
            ],
        )
        .await
        .unwrap();
    assert_eq!(issued.token.scopes, ["posts:read", "posts:write"]);

    assert!(auth
        .authenticate_api_token_with_scope(&issued.raw, "posts:read")
        .await
        .unwrap()
        .is_some());
    assert!(auth
        .authenticate_api_token_with_scope(&issued.raw, "posts:delete")
        .await
        .unwrap()
        .is_none());
    assert!(auth
        .authenticate_api_token(&issued.raw)
        .await
        .unwrap()
        .is_some());

    let legacy = auth
        .issue_api_token(user.id, "legacy", Duration::from_secs(3_600))
        .await
        .unwrap();
    assert!(auth
        .authenticate_api_token_with_scope(&legacy.raw, "posts:delete")
        .await
        .unwrap()
        .is_some());

    let stored = store
        .find_api_token(&issued.token.digest)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.scopes, ["posts:read", "posts:write"]);
}

#[tokio::test]
async fn rotation_keeps_the_old_token_working_for_the_overlap() {
    let (auth, _) = service();
    let user = auth
        .register("rotate@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let old = auth
        .issue_api_token_with_scopes(
            user.id,
            "deploy",
            Duration::from_secs(3_600),
            &["posts:read".to_string()],
        )
        .await
        .unwrap();
    let old_id = old.token.id.unwrap();

    let new = auth
        .rotate_api_token(
            user.id,
            old_id,
            Duration::from_secs(7_200),
            Duration::from_secs(60),
        )
        .await
        .unwrap();
    assert_ne!(new.raw, old.raw);
    assert_eq!(new.token.name, "deploy");
    assert_eq!(new.token.scopes, ["posts:read"]);
    assert!(auth
        .authenticate_api_token_with_scope(&old.raw, "posts:read")
        .await
        .unwrap()
        .is_some());
    assert!(auth
        .authenticate_api_token_with_scope(&new.raw, "posts:read")
        .await
        .unwrap()
        .is_some());

    let tokens = auth.list_api_tokens(user.id).await.unwrap();
    assert_eq!(tokens.len(), 2);
    let old_row = tokens
        .iter()
        .find(|token| token.id == Some(old_id))
        .unwrap();
    assert_ne!(old_row.expires_at, old.token.expires_at);
    assert!(!old_row.expired());
}

#[tokio::test]
async fn rotation_overlap_cannot_extend_the_old_token() {
    let (auth, _) = service();
    let user = auth
        .register("rotate-cap@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let old = auth
        .issue_api_token(user.id, "short-lived", Duration::from_secs(3_600))
        .await
        .unwrap();
    let original_expiry = old.token.expires_at.clone();
    let old_id = old.token.id.unwrap();

    let _new = auth
        .rotate_api_token(
            user.id,
            old_id,
            Duration::from_secs(3_600),
            Duration::from_secs(30 * 24 * 60 * 60),
        )
        .await
        .unwrap();

    let tokens = auth.list_api_tokens(user.id).await.unwrap();
    let old_row = tokens
        .iter()
        .find(|token| token.id == Some(old_id))
        .unwrap();
    assert_eq!(old_row.expires_at, original_expiry);
}

#[tokio::test]
async fn api_token_last_used_is_sampled_once_a_minute() {
    let (auth, store) = service();
    let user = auth
        .register("sample@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let issued = auth
        .issue_api_token(user.id, "cli", std::time::Duration::from_secs(3_600))
        .await
        .unwrap();
    let id = issued.token.id.unwrap();

    // A future timestamp proves the write is skipped inside the window: the
    // old path would overwrite it with the current time on every request.
    store
        .touch_api_token(id, "2999-01-01 00:00:00")
        .await
        .unwrap();
    assert!(auth
        .authenticate_api_token(&issued.raw)
        .await
        .unwrap()
        .is_some());
    let sampled = store
        .find_api_token(&issued.token.digest)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(sampled.last_used_at.as_deref(), Some("2999-01-01 00:00:00"));

    // A stale timestamp is refreshed, so the column still tracks activity.
    store
        .touch_api_token(id, "2000-01-01 00:00:00")
        .await
        .unwrap();
    assert!(auth
        .authenticate_api_token(&issued.raw)
        .await
        .unwrap()
        .is_some());
    let refreshed = store
        .find_api_token(&issued.token.digest)
        .await
        .unwrap()
        .unwrap();
    assert_ne!(
        refreshed.last_used_at.as_deref(),
        Some("2000-01-01 00:00:00")
    );
}

#[tokio::test]
async fn api_token_auth_reports_real_totp_state() {
    let (auth, _) = service();
    let user = auth
        .register("totp-token@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let id = user.id;
    let (secret, _) = auth.begin_totp(id).await.unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let codes = auth
        .confirm_totp(id, &totp_code(&secret, now).unwrap())
        .await
        .unwrap();
    let issued = auth
        .issue_api_token(id, "cli", std::time::Duration::from_secs(3_600))
        .await
        .unwrap();

    let view = auth
        .authenticate_api_token(&issued.raw)
        .await
        .unwrap()
        .expect("the token authenticates");
    assert!(view.totp_enabled);
    assert_eq!(view.totp_recovery_codes, codes.len());
}

#[tokio::test]
async fn signed_out_token_routes_redirect_or_return_401() {
    let (auth, _) = service();
    let mut session = MemorySession::new();

    let page = auth
        .handle(request(Method::GET, "/api-tokens"), &mut session)
        .await;
    assert_eq!(page.status, StatusCode::SEE_OTHER);
    assert_eq!(header(&page, "location"), Some("/auth/login"));

    let mut list = request(Method::GET, "/api-tokens");
    list.wants_json = true;
    let list = auth.handle(list, &mut session).await;
    assert_eq!(list.status, StatusCode::UNAUTHORIZED);
    let Body::Json(body) = list.body else {
        panic!("signed-out JSON list returns JSON");
    };
    assert_eq!(body["error"]["message"], "Please sign in.");

    let issued = issue(&auth, &mut session, true, "cli", "30").await;
    assert_eq!(issued.status, StatusCode::UNAUTHORIZED);

    let mut revoke = request(Method::POST, "/api-tokens/1/revoke");
    revoke.wants_json = true;
    revoke.csrf_submitted = Some(session.csrf_token().to_string());
    let revoked = auth.handle(revoke, &mut session).await;
    assert_eq!(revoked.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn html_token_page_issues_raw_once_and_revokes() {
    let (auth, store) = service();
    let mut session = signed_in(&auth, "ada@example.com", PASSWORD).await;

    let page = auth
        .handle(request(Method::GET, "/api-tokens"), &mut session)
        .await;
    assert_eq!(page.status, StatusCode::OK);
    let Body::Html(page) = page.body else {
        panic!("token page is HTML");
    };
    assert!(page.contains("API tokens"));
    assert!(page.contains("Create a token"));
    assert!(page.contains("name=\"expires_in_days\""));
    assert!(page.contains("No API tokens yet."));

    let issued = issue(&auth, &mut session, false, "cli", "7").await;
    assert_eq!(issued.status, StatusCode::CREATED);
    let Body::Html(issued_page) = issued.body else {
        panic!("issued token page is HTML");
    };
    assert!(issued_page.contains("New token"));
    let raw = raw_from_html(&issued_page);
    assert!(raw.starts_with("iron_api_"));
    assert_eq!(issued_page.matches(&raw).count(), 1);
    assert!(issued_page.contains("cli"));

    let list = auth
        .handle(request(Method::GET, "/api-tokens"), &mut session)
        .await;
    assert_eq!(list.status, StatusCode::OK);
    let Body::Html(list_page) = list.body else {
        panic!("token list is HTML");
    };
    assert!(list_page.contains("cli"));
    assert!(!list_page.contains(&raw), "the raw token was shown twice");

    let account = auth
        .handle(request(Method::GET, "/account"), &mut session)
        .await;
    let Body::Html(account_page) = account.body else {
        panic!("account page is HTML");
    };
    assert!(account_page.contains("href=\"/auth/api-tokens\""));

    let id = store.list_api_tokens(1).await.unwrap()[0].id.unwrap();
    let mut revoke = request(Method::POST, &format!("/api-tokens/{id}/revoke"));
    revoke.csrf_submitted = Some(session.csrf_token().to_string());
    let revoked = auth.handle(revoke, &mut session).await;
    assert_eq!(revoked.status, StatusCode::SEE_OTHER);
    assert_eq!(
        header(&revoked, "location"),
        Some("/auth/api-tokens?revoked=1")
    );

    let list = auth
        .handle(request(Method::GET, "/api-tokens"), &mut session)
        .await;
    let Body::Html(list_page) = list.body else {
        panic!("token list is HTML");
    };
    assert!(list_page.contains("No API tokens yet."));
}

#[tokio::test]
async fn json_token_routes_issue_list_authenticate_and_revoke() {
    let (auth, _) = service();
    let mut session = signed_in(&auth, "ada@example.com", PASSWORD).await;

    let mut list_request = request(Method::GET, "/api-tokens");
    list_request.wants_json = true;
    let list = auth.handle(list_request, &mut session).await;
    assert_eq!(list.status, StatusCode::OK);
    let Body::Json(list) = list.body else {
        panic!("token list is JSON");
    };
    assert_eq!(list["tokens"], serde_json::json!([]));

    let issued = issue(&auth, &mut session, true, "mobile", "30").await;
    assert_eq!(issued.status, StatusCode::CREATED);
    let Body::Json(issued_body) = &issued.body else {
        panic!("issued token is JSON");
    };
    let raw = issued_body["raw"].as_str().unwrap().to_string();
    assert!(raw.starts_with("iron_api_"));
    let id = issued_body["token"]["id"].as_i64().unwrap();
    assert_eq!(issued_body["token"]["name"], "mobile");
    assert!(issued_body["token"].get("digest").is_none());
    assert!(issued_body["token"]["last_used_at"].is_null());

    let mut list_request = request(Method::GET, "/api-tokens");
    list_request.wants_json = true;
    let list = auth.handle(list_request, &mut session).await;
    let Body::Json(list) = list.body else {
        panic!("token list is JSON");
    };
    assert_eq!(list["tokens"].as_array().unwrap().len(), 1);
    assert_eq!(list["tokens"][0]["id"], id);
    assert_eq!(list["tokens"][0]["name"], "mobile");
    assert!(list["tokens"][0].get("digest").is_none());

    let user = auth.authenticate_api_token(&raw).await.unwrap();
    assert_eq!(user.unwrap().email, "ada@example.com");

    let mut list_request = request(Method::GET, "/api-tokens");
    list_request.wants_json = true;
    let list = auth.handle(list_request, &mut session).await;
    let Body::Json(list) = list.body else {
        panic!("token list is JSON");
    };
    assert!(list["tokens"][0]["last_used_at"].is_string());

    let mut revoke = request(Method::POST, &format!("/api-tokens/{id}/revoke"));
    revoke.wants_json = true;
    revoke.csrf_submitted = Some(session.csrf_token().to_string());
    let revoked = auth.handle(revoke, &mut session).await;
    assert_eq!(revoked.status, StatusCode::OK);
    let Body::Json(revoked) = revoked.body else {
        panic!("revoke is JSON");
    };
    assert_eq!(revoked, serde_json::json!({ "revoked": true }));

    let mut revoke_again = request(Method::POST, &format!("/api-tokens/{id}/revoke"));
    revoke_again.wants_json = true;
    revoke_again.csrf_submitted = Some(session.csrf_token().to_string());
    let missing = auth.handle(revoke_again, &mut session).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    let Body::Json(missing) = missing.body else {
        panic!("missing revoke is JSON");
    };
    assert_eq!(missing["error"]["message"], "API token not found.");
}

#[tokio::test]
async fn token_routes_validate_csrf_expiry_and_ownership() {
    let (auth, store) = service();
    let mut ada = signed_in(&auth, "ada@example.com", PASSWORD).await;

    let mut missing_csrf = request(Method::POST, "/api-tokens");
    missing_csrf.params = params(&[("name", "cli")]);
    missing_csrf.wants_json = true;
    let forbidden = auth.handle(missing_csrf, &mut ada).await;
    assert_eq!(forbidden.status, StatusCode::FORBIDDEN);

    for days in ["0", "3651", "many"] {
        let reply = issue(&auth, &mut ada, true, "cli", days).await;
        assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY, "{days}");
        let Body::Json(body) = reply.body else {
            panic!("validation error is JSON");
        };
        assert_eq!(
            body["error"]["fields"]["expires_in_days"],
            "must be between 1 and 3650 days"
        );
    }

    let mut grace = signed_in(&auth, "grace@example.com", PASSWORD).await;
    let grace_user_id = auth.current_user(&grace).await.unwrap().unwrap().id;
    let grace_token = auth
        .issue_api_token(
            grace_user_id,
            "grace-cli",
            std::time::Duration::from_secs(86_400),
        )
        .await
        .unwrap();
    let grace_id = grace_token.token.id.unwrap();

    let mut steal = request(Method::POST, &format!("/api-tokens/{grace_id}/revoke"));
    steal.wants_json = true;
    steal.csrf_submitted = Some(ada.csrf_token().to_string());
    let stolen = auth.handle(steal, &mut ada).await;
    assert_eq!(stolen.status, StatusCode::NOT_FOUND);
    assert_eq!(store.list_api_tokens(grace_user_id).await.unwrap().len(), 1);

    let mut own = request(Method::POST, "/api-tokens/999999/revoke");
    own.wants_json = true;
    own.csrf_submitted = Some(grace.csrf_token().to_string());
    let unknown = auth.handle(own, &mut grace).await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn store_lists_only_the_accounts_tokens_in_order() {
    let (auth, store) = service();
    let ada = auth
        .register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let grace = auth
        .register("grace@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let ttl = std::time::Duration::from_secs(86_400);
    auth.issue_api_token(ada.id, "first", ttl).await.unwrap();
    auth.issue_api_token(ada.id, "second", ttl).await.unwrap();
    auth.issue_api_token(grace.id, "other", ttl).await.unwrap();

    let ada_tokens = store.list_api_tokens(ada.id).await.unwrap();
    assert_eq!(ada_tokens.len(), 2);
    assert_eq!(ada_tokens[0].name, "first");
    assert_eq!(ada_tokens[1].name, "second");
    assert!(ada_tokens.iter().all(|token| token.user_id == ada.id));

    let grace_tokens = auth.list_api_tokens(grace.id).await.unwrap();
    assert_eq!(grace_tokens.len(), 1);
    assert_eq!(grace_tokens[0].name, "other");
}
