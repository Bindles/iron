//! End-to-end tests for the API proof app. Every request goes through iron's
//! real router, auth facade over `iron-auth-core`, throttle, search index,
//! notification fan-out, mail/cable adapters and trace middleware.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use api::services::{runtime_for, FROM_ADDRESS};
use api::{build_app_with_config, prepare, APP_NAME, SCOPE_READ, SCOPE_WRITE};
use iron::prelude::*;
use iron_trace::{Phase, Trace, SCHEMA_VERSION};
use serde_json::{json, Value};

const PASSWORD: &str = "correct horse battery staple";

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn unique_email(label: &str) -> String {
    format!(
        "{label}-{}-{}@example.com",
        std::process::id(),
        NEXT_ID.fetch_add(1, Ordering::SeqCst)
    )
}

async fn test_app() -> Application {
    let mut config = Config::new(APP_NAME)
        .with_environment(Environment::Development)
        .without_csrf();
    config.log_requests = false;
    let app = build_app_with_config(config).expect("the API app builds");
    prepare(&app).await.expect("migrations run");
    app
}

struct TestAccount {
    user_id: i64,
    email: String,
    token: String,
    token_id: i64,
    digest: String,
}

async fn account(app: &Application, label: &str, scopes: &[&str]) -> TestAccount {
    let auth = app.auth().expect("install_auth ran");
    let email = unique_email(label);
    let user = auth
        .register(&email, PASSWORD, PASSWORD)
        .await
        .expect("registration succeeds");
    let scopes: Vec<String> = scopes.iter().map(|scope| scope.to_string()).collect();
    let issued = auth
        .issue_api_token_with_scopes(user.id, "test token", Duration::from_secs(3_600), &scopes)
        .await
        .expect("a token is issued");
    TestAccount {
        user_id: user.id,
        email,
        token: issued.raw,
        token_id: issued.token.id.expect("the stored token has an id"),
        digest: issued.token.digest,
    }
}

fn request(method: &str, path: &str, token: Option<&str>, body: Option<Value>) -> Request {
    let mut request = match method {
        "GET" => Request::get(path),
        "POST" => Request::post(path),
        "PUT" => Request::put(path),
        "PATCH" => Request::patch(path),
        "DELETE" => Request::delete(path),
        other => panic!("unsupported method {other}"),
    };
    request = request.header("accept", "application/json");
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    if let Some(body) = body {
        request = request
            .header("content-type", "application/json")
            .body(body.to_string());
    }
    request
}

async fn call_json(app: &Application, request: Request) -> (Status, Value) {
    let response = app.call(request).await;
    let text = response.body_string();
    let body = serde_json::from_str(&text).unwrap_or(Value::Null);
    (response.status, body)
}

async fn create_document(
    app: &Application,
    account: &TestAccount,
    title: &str,
    body: &str,
    visibility: Option<&str>,
) -> (Status, Value) {
    let mut payload = json!({ "title": title, "body": body });
    if let Some(visibility) = visibility {
        payload["visibility"] = json!(visibility);
    }
    call_json(
        app,
        request("POST", "/documents", Some(&account.token), Some(payload)),
    )
    .await
}

#[tokio::test]
async fn tokens_authenticate_scope_and_revocation() {
    let app = test_app().await;
    let full = account(&app, "tokens-full", &[SCOPE_READ, SCOPE_WRITE]).await;
    let read_only = account(&app, "tokens-read", &[SCOPE_READ]).await;
    let write_only = account(&app, "tokens-write", &[SCOPE_WRITE]).await;

    let (status, health) = call_json(&app, request("GET", "/health", None, None)).await;
    assert_eq!(status, Status::OK);
    assert_eq!(health["status"], "ok");

    let (status, _) = call_json(&app, request("GET", "/documents", None, None)).await;
    assert_eq!(status, Status::UNAUTHORIZED);

    let malformed = app
        .call(
            Request::get("/documents")
                .header("accept", "application/json")
                .header("authorization", "Basic abc"),
        )
        .await;
    assert_eq!(malformed.status, Status::UNAUTHORIZED);

    let invalid = app
        .call(request("GET", "/documents", Some("not-a-real-token"), None))
        .await;
    assert_eq!(invalid.status, Status::UNAUTHORIZED);

    let (status, me) = call_json(&app, request("GET", "/me", Some(&full.token), None)).await;
    assert_eq!(status, Status::OK);
    assert_eq!(me["user"]["email"], full.email);

    // A valid token without the route's scope is 403, not 401.
    let (status, _) = call_json(
        &app,
        request("GET", "/documents", Some(&write_only.token), None),
    )
    .await;
    assert_eq!(status, Status::FORBIDDEN);

    let (status, _) = create_document(
        &app,
        &read_only,
        "Read only",
        "This token cannot create documents.",
        None,
    )
    .await;
    assert_eq!(status, Status::FORBIDDEN);

    let (status, _) = create_document(
        &app,
        &write_only,
        "Write only",
        "This token has the write scope.",
        None,
    )
    .await;
    assert_eq!(status, Status::CREATED);

    // The store keeps only a digest, never the raw bearer value.
    let tokens = app
        .auth()
        .expect("auth installed")
        .list_api_tokens(read_only.user_id)
        .await
        .expect("tokens list");
    let stored = tokens
        .iter()
        .find(|token| token.id == Some(read_only.token_id))
        .expect("the issued token is listed");
    assert_eq!(stored.digest, read_only.digest);
    assert_eq!(stored.digest.len(), 64);
    assert_ne!(stored.digest, read_only.token);
    let serialized = serde_json::to_string(&tokens).expect("tokens serialize");
    assert!(!serialized.contains(&read_only.token));
    assert!(!serialized.contains(&write_only.token));

    assert!(app
        .auth()
        .expect("auth installed")
        .revoke_api_token(read_only.user_id, read_only.token_id)
        .await
        .expect("revoke succeeds"));
    let revoked = app
        .call(request("GET", "/me", Some(&read_only.token), None))
        .await;
    assert_eq!(revoked.status, Status::UNAUTHORIZED);
}

#[tokio::test]
async fn throttle_is_per_token_and_per_route() {
    let app = test_app().await;
    let first = account(&app, "throttle-first", &[SCOPE_READ, SCOPE_WRITE]).await;
    let second = account(&app, "throttle-second", &[SCOPE_READ, SCOPE_WRITE]).await;

    for attempt in 1..=2 {
        let response = app
            .call(request(
                "POST",
                "/documents",
                Some(&first.token),
                Some(json!({
                    "title": format!("Document {attempt}"),
                    "body": format!("Body for throttle attempt {attempt}."),
                })),
            ))
            .await;
        assert_eq!(response.status, Status::CREATED);
        assert_eq!(response.headers.get("x-ratelimit-limit"), Some("2"));
    }

    let refused = app
        .call(request(
            "POST",
            "/documents",
            Some(&first.token),
            Some(json!({
                "title": "Document 3",
                "body": "This request should be throttled.",
            })),
        ))
        .await;
    assert_eq!(refused.status, Status::TOO_MANY_REQUESTS);
    assert_eq!(refused.headers.get("x-ratelimit-limit"), Some("2"));
    assert_eq!(refused.headers.get("x-ratelimit-remaining"), Some("0"));
    let retry_after: u64 = refused
        .headers
        .get("retry-after")
        .expect("a refused request carries Retry-After")
        .parse()
        .expect("Retry-After is whole seconds");
    assert!((1..=60).contains(&retry_after));
    let body: Value = serde_json::from_str(&refused.body_string()).expect("JSON error body");
    assert_eq!(body["error"], "too_many_requests");
    assert_eq!(body["limit"], 2);
    assert_eq!(body["retry_after"], retry_after);

    // Another token on the same route has its own counter.
    let (status, _) = create_document(
        &app,
        &second,
        "Second token",
        "The other token is not throttled by the first token's window.",
        None,
    )
    .await;
    assert_eq!(status, Status::CREATED);

    // Reads are not in the write route's bucket.
    let (status, listing) =
        call_json(&app, request("GET", "/documents", Some(&first.token), None)).await;
    assert_eq!(status, Status::OK);
    assert_eq!(listing["documents"].as_array().unwrap().len(), 2);

    let (status, other_listing) = call_json(
        &app,
        request("GET", "/documents", Some(&second.token), None),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(other_listing["documents"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn documents_search_inbox_mail_and_realtime_flow() {
    let app = test_app().await;
    let runtime = runtime_for(&app);
    let owner = account(&app, "flow-owner", &[SCOPE_READ, SCOPE_WRITE]).await;
    let other = account(&app, "flow-other", &[SCOPE_READ, SCOPE_WRITE]).await;

    let (status, created) = create_document(
        &app,
        &owner,
        "Rust ownership guide",
        "Borrow checker rules for safe memory.",
        None,
    )
    .await;
    assert_eq!(status, Status::CREATED);
    let document = &created["document"];
    let doc1_id = document["id"].as_i64().expect("document id");
    assert_eq!(document["title"], "Rust ownership guide");
    assert_eq!(document["visibility"], "private");
    assert_eq!(created["search_id"], format!("document-{doc1_id}"));

    let notification = &created["notification"];
    assert_eq!(notification["delivered"], true);
    assert_eq!(
        notification["channels"],
        json!(["in_app", "mail", "realtime"])
    );
    assert_eq!(notification["failures"], json!([]));
    let notification_id = notification["id"]
        .as_str()
        .expect("notification id")
        .to_string();

    // Mail went through iron-mail's MemoryTransport to the owner.
    let mail = runtime
        .mail_deliveries()
        .into_iter()
        .find(|mail| mail.to().iter().any(|to| to == &owner.email))
        .expect("the owner received a captured mail");
    assert_eq!(mail.from(), FROM_ADDRESS);
    assert!(mail.subject().contains("Rust ownership guide"));
    assert!(mail
        .text()
        .unwrap_or_default()
        .contains("Rust ownership guide"));

    // Realtime went through CableRealtime -> iron_cable::Server -> Bus.
    let stream = format!("notifications:{}", owner.email);
    let broadcast = runtime
        .cable_messages()
        .into_iter()
        .find(|record| record.stream == stream)
        .expect("the owner's stream received a cable broadcast");
    assert_eq!(broadcast.message["payload"]["id"], notification_id);
    assert_eq!(broadcast.message["payload"]["recipient"], owner.email);
    assert!(broadcast.message["payload"]["title"]
        .as_str()
        .unwrap_or_default()
        .contains("Rust ownership guide"));

    // In-app inbox and read receipts, isolated by account.
    let (status, inbox) = call_json(&app, request("GET", "/inbox", Some(&owner.token), None)).await;
    assert_eq!(status, Status::OK);
    assert_eq!(inbox["unread"], 1);
    let items = inbox["notifications"]
        .as_array()
        .expect("notifications array");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["id"], notification_id);
    assert_eq!(items[0]["is_read"], false);

    let (status, other_inbox) =
        call_json(&app, request("GET", "/inbox", Some(&other.token), None)).await;
    assert_eq!(status, Status::OK);
    assert_eq!(other_inbox["unread"], 0);
    assert!(other_inbox["notifications"].as_array().unwrap().is_empty());

    let read_path = format!("/inbox/{notification_id}/read");
    let (status, first_read) =
        call_json(&app, request("POST", &read_path, Some(&owner.token), None)).await;
    assert_eq!(status, Status::OK);
    let read_at = first_read["notification"]["read_at"]
        .as_i64()
        .expect("read timestamp");
    assert!(read_at > 0);

    let (status, second_read) =
        call_json(&app, request("POST", &read_path, Some(&owner.token), None)).await;
    assert_eq!(status, Status::OK);
    assert_eq!(
        second_read["notification"]["read_at"].as_i64(),
        Some(read_at)
    );

    let (_, inbox) = call_json(&app, request("GET", "/inbox", Some(&owner.token), None)).await;
    assert_eq!(inbox["unread"], 0);
    assert_eq!(inbox["notifications"][0]["read_at"].as_i64(), Some(read_at));

    let (status, _) = call_json(&app, request("POST", &read_path, Some(&other.token), None)).await;
    assert_eq!(status, Status::NOT_FOUND);

    // A second document and a partial update reindex the search entry.
    let (status, created2) = create_document(
        &app,
        &owner,
        "Async Rust tasks",
        "Tokio task scheduler and futures.",
        Some("public"),
    )
    .await;
    assert_eq!(status, Status::CREATED);
    let doc2_id = created2["document"]["id"]
        .as_i64()
        .expect("second document id");
    let (status, updated) = call_json(
        &app,
        request(
            "PATCH",
            &format!("/documents/{doc2_id}"),
            Some(&owner.token),
            Some(json!({ "title": "Async Rust tasks updated" })),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(updated["document"]["title"], "Async Rust tasks updated");
    assert_eq!(updated["document"]["visibility"], "public");

    // Search: highlights, visibility filter and per-account isolation.
    let (status, borrow) = call_json(
        &app,
        request("GET", "/search?q=borrow", Some(&owner.token), None),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(borrow["total"], 1, "unexpected borrow search: {borrow}");
    assert_eq!(borrow["hits"][0]["id"], format!("document-{doc1_id}"));
    let highlights = borrow["hits"][0]["highlights"]["body"]
        .as_array()
        .expect("body highlights");
    assert!(!highlights.is_empty());
    assert!(highlights[0]
        .as_str()
        .unwrap_or_default()
        .to_lowercase()
        .contains("borrow"));

    let (status, public) = call_json(
        &app,
        request(
            "GET",
            "/search?q=rust&visibility=public",
            Some(&owner.token),
            None,
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(public["total"], 1);
    assert_eq!(public["hits"][0]["id"], format!("document-{doc2_id}"));

    let (_, all_rust) = call_json(
        &app,
        request("GET", "/search?q=rust", Some(&owner.token), None),
    )
    .await;
    assert_eq!(all_rust["total"], 2);
    let ids: Vec<&str> = all_rust["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hit| hit["id"].as_str().unwrap())
        .collect();
    assert!(ids.contains(&format!("document-{doc1_id}").as_str()));
    assert!(ids.contains(&format!("document-{doc2_id}").as_str()));

    let (status, other_search) = call_json(
        &app,
        request("GET", "/search?q=rust", Some(&other.token), None),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(other_search["total"], 0);

    let (status, other_created) = create_document(
        &app,
        &other,
        "Rust for another account",
        "Private borrow notes for the second account.",
        None,
    )
    .await;
    assert_eq!(status, Status::CREATED);
    let other_doc_id = other_created["document"]["id"]
        .as_i64()
        .expect("other document id");

    let (_, other_search) = call_json(
        &app,
        request("GET", "/search?q=rust", Some(&other.token), None),
    )
    .await;
    assert_eq!(other_search["total"], 1);
    assert_eq!(
        other_search["hits"][0]["id"],
        format!("document-{other_doc_id}")
    );

    let (_, owner_search) = call_json(
        &app,
        request("GET", "/search?q=rust", Some(&owner.token), None),
    )
    .await;
    assert_eq!(owner_search["total"], 2);
    for hit in owner_search["hits"].as_array().unwrap() {
        assert_ne!(hit["id"], format!("document-{other_doc_id}"));
    }

    // Cross-account reads and deletes look like missing rows.
    let (status, _) = call_json(
        &app,
        request(
            "GET",
            &format!("/documents/{doc1_id}"),
            Some(&other.token),
            None,
        ),
    )
    .await;
    assert_eq!(status, Status::NOT_FOUND);
    let (status, _) = call_json(
        &app,
        request(
            "DELETE",
            &format!("/documents/{doc1_id}"),
            Some(&other.token),
            None,
        ),
    )
    .await;
    assert_eq!(status, Status::NOT_FOUND);

    // Deleting removes both the row and its search entry.
    let (status, _) = call_json(
        &app,
        request(
            "DELETE",
            &format!("/documents/{doc1_id}"),
            Some(&owner.token),
            None,
        ),
    )
    .await;
    assert_eq!(status, Status::NO_CONTENT);
    let (_, borrow) = call_json(
        &app,
        request("GET", "/search?q=borrow", Some(&owner.token), None),
    )
    .await;
    assert_eq!(borrow["total"], 0);

    let (_, owner_docs) =
        call_json(&app, request("GET", "/documents", Some(&owner.token), None)).await;
    let owner_docs = owner_docs["documents"].as_array().unwrap();
    assert_eq!(owner_docs.len(), 1);
    assert_eq!(owner_docs[0]["id"], doc2_id);

    let (_, other_docs) =
        call_json(&app, request("GET", "/documents", Some(&other.token), None)).await;
    let other_docs = other_docs["documents"].as_array().unwrap();
    assert_eq!(other_docs.len(), 1);
    assert_eq!(other_docs[0]["id"], other_doc_id);
}

#[tokio::test]
async fn trace_middleware_captures_requests_without_secrets() {
    let app = test_app().await;
    let account = account(&app, "trace", &[SCOPE_READ, SCOPE_WRITE]).await;
    let request_id = format!("trace-api-{}", unique_email("id").replace('@', "-"));

    let response = app
        .call(
            Request::get("/documents")
                .header("accept", "application/json")
                .header("x-request-id", &request_id)
                .header("authorization", format!("Bearer {}", account.token)),
        )
        .await;
    assert_eq!(response.status, Status::OK);

    let trace = app.last_trace().expect("development mode collects traces");
    assert_eq!(trace.request_id, request_id);
    assert_eq!(trace.method, "GET");
    assert_eq!(trace.path, "/documents");
    assert_eq!(trace.route.as_deref(), Some("/documents"));
    assert_eq!(trace.status, 200);
    assert_eq!(trace.schema, SCHEMA_VERSION);
    assert!(trace.count(Phase::Route) >= 1, "route event");
    assert!(trace.count(Phase::Controller) >= 1, "controller event");
    assert!(trace.count(Phase::Query) >= 1, "ORM query event");
    assert!(trace.count(Phase::Response) >= 1, "response event");
    trace
        .validate()
        .expect("the captured trace is valid schema 1");

    let json = trace.to_json().expect("trace serializes");
    assert!(
        !json.contains(&account.token),
        "a raw bearer token must never appear in a trace"
    );
    let parsed = Trace::from_json(&json).expect("trace round-trips");
    assert_eq!(parsed.schema, trace.schema);
    assert_eq!(parsed.request_id, trace.request_id);
    assert_eq!(parsed.method, trace.method);
    assert_eq!(parsed.path, trace.path);
    assert_eq!(parsed.route, trace.route);
    assert_eq!(parsed.status, trace.status);
    assert_eq!(parsed.events.len(), trace.events.len());
    assert!(parsed
        .events
        .iter()
        .zip(trace.events.iter())
        .all(|(left, right)| left.id == right.id
            && left.phase == right.phase
            && left.name == right.name));
    assert!(parsed.validate().is_ok());
    assert!(parsed.to_json().is_ok());
    assert_eq!(
        app.trace_buffer()
            .by_request_id(&request_id)
            .expect("the trace buffer keeps the request"),
        trace
    );
}

#[tokio::test]
async fn validation_errors_leave_no_side_effects() {
    let app = test_app().await;
    let runtime = runtime_for(&app);
    let first = account(&app, "validation", &[SCOPE_READ, SCOPE_WRITE]).await;

    // Framework JSON parsing rejects malformed JSON before the controller.
    let (status, _) = call_json(
        &app,
        Request::post("/documents")
            .header("accept", "application/json")
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {}", first.token))
            .body("{not json"),
    )
    .await;
    assert_eq!(status, Status::BAD_REQUEST);

    let (status, _) = call_json(
        &app,
        request(
            "POST",
            "/documents",
            Some(&first.token),
            Some(json!({ "title": "Missing body" })),
        ),
    )
    .await;
    assert_eq!(status, Status::UNPROCESSABLE_ENTITY);

    let (status, _) = call_json(
        &app,
        request(
            "POST",
            "/documents",
            Some(&first.token),
            Some(json!({ "title": "   ", "body": "Valid body." })),
        ),
    )
    .await;
    assert_eq!(status, Status::UNPROCESSABLE_ENTITY);

    // The first two invalid create attempts used the token's throttle budget;
    // a fresh token checks the visibility rule itself.
    let second = account(&app, "validation-2", &[SCOPE_READ, SCOPE_WRITE]).await;
    let (status, _) = create_document(
        &app,
        &second,
        "Secret document",
        "Valid body.",
        Some("secret"),
    )
    .await;
    assert_eq!(status, Status::UNPROCESSABLE_ENTITY);

    let (status, docs) =
        call_json(&app, request("GET", "/documents", Some(&first.token), None)).await;
    assert_eq!(status, Status::OK);
    assert!(docs["documents"].as_array().unwrap().is_empty());

    let (_, search) = call_json(
        &app,
        request("GET", "/search?q=rust", Some(&first.token), None),
    )
    .await;
    assert_eq!(search["total"], 0);

    let (_, inbox) = call_json(&app, request("GET", "/inbox", Some(&first.token), None)).await;
    assert_eq!(inbox["unread"], 0);
    assert!(inbox["notifications"].as_array().unwrap().is_empty());

    assert!(
        !runtime
            .mail_deliveries()
            .iter()
            .any(|mail| mail.to().iter().any(|to| to == &first.email)),
        "no mail for a rejected request"
    );
    let stream = format!("notifications:{}", first.email);
    assert!(
        !runtime
            .cable_messages()
            .iter()
            .any(|record| record.stream == stream),
        "no cable broadcast for a rejected request"
    );

    let (status, _) = call_json(
        &app,
        request("GET", "/documents/not-a-number", Some(&first.token), None),
    )
    .await;
    assert_eq!(status, Status::BAD_REQUEST);
    let (status, _) = call_json(
        &app,
        request("GET", "/documents/424242", Some(&first.token), None),
    )
    .await;
    assert_eq!(status, Status::NOT_FOUND);
}

#[tokio::test]
async fn each_app_owns_its_runtime_services() {
    let app_a = test_app().await;
    let app_b = test_app().await;
    let runtime_a = runtime_for(&app_a);
    let runtime_b = runtime_for(&app_b);
    assert!(!Arc::ptr_eq(&runtime_a, &runtime_b));

    let owner = account(&app_a, "isolated", &[SCOPE_READ, SCOPE_WRITE]).await;
    let (status, _) = create_document(
        &app_a,
        &owner,
        "Only in app A",
        "This notification must not reach app B.",
        None,
    )
    .await;
    assert_eq!(status, Status::CREATED);
    assert!(runtime_a
        .mail_deliveries()
        .iter()
        .any(|mail| mail.to().iter().any(|to| to == &owner.email)));
    assert!(runtime_b.mail_deliveries().is_empty());
    assert!(runtime_b.inbox().is_empty());
    assert!(runtime_b.cable_messages().is_empty());
}
