//! Full fixture behavior tests: model endpoint, `/posts` pipeline, seed,
//! given, clock, files, jobs, mail, trace, audit, flags and the auth router.

use conformance_fixture::{build_app, build_app_with_base_url};
use iron::flags::{Flag, FlagProvider};
use iron::{Application, Request, Status};
use iron_trace::Trace;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

async fn json_call(app: &Application, request: Request) -> (Status, Value) {
    let response = app.call(request).await;
    let body = serde_json::from_str(&response.body_string()).unwrap_or(Value::Null);
    (response.status, body)
}

fn json_request(method: &str, path: &str, value: Value) -> Request {
    let request = match method {
        "POST" => Request::post(path),
        "PUT" => Request::put(path),
        "PATCH" => Request::patch(path),
        "DELETE" => Request::delete(path),
        _ => Request::get(path),
    };
    request
        .header("content-type", "application/json")
        .header("accept", "application/json")
        .body(value.to_string())
}

fn csrf_from_html(body: &str) -> String {
    body.rsplit_once("name=\"authenticity_token\" value=\"")
        .expect("a CSRF field")
        .1
        .split('"')
        .next()
        .expect("a CSRF value")
        .to_string()
}

#[tokio::test]
async fn seed_http_posts_files_trace_and_reset_work_end_to_end() {
    let app = build_app(true).unwrap();

    let (status, posts) = json_call(&app, Request::get("/posts")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(posts["posts"].as_array().unwrap().len(), 3);

    let (status, created) = json_call(
        &app,
        json_request(
            "POST",
            "/posts",
            json!({
                "user_id": 3,
                "title": "HTTP pipe",
                "body": "Through the route.",
                "published": true
            }),
        ),
    )
    .await;
    assert_eq!(status, Status::CREATED);
    assert_eq!(created["post"]["id"], 13);
    assert_eq!(created["post"]["created_at"], "2026-01-01T00:00:00Z");
    assert_eq!(created["post"]["updated_at"], "2026-01-01T00:00:00Z");
    assert_eq!(created["post"]["published"], true);

    let (status, read) = json_call(&app, Request::get("/posts/13")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(read["post"]["title"], "HTTP pipe");

    let (status, invalid) = json_call(
        &app,
        json_request("POST", "/posts", json!({ "user_id": 999, "title": "" })),
    )
    .await;
    assert_eq!(status, Status::UNPROCESSABLE_ENTITY);
    assert_eq!(invalid["errors"]["title"], json!(["can't be blank"]));
    assert_eq!(invalid["errors"]["user_id"], json!(["must exist"]));

    let (status, unknown) =
        json_call(&app, json_request("PATCH", "/posts/13", json!({ "id": 1 }))).await;
    assert_eq!(status, Status::BAD_REQUEST);
    assert_eq!(unknown["error"], "unknown field");

    // Trace documents recorded for feature requests are schema-1 valid.
    let (status, traces) = json_call(&app, Request::get("/__conformance/trace")).await;
    assert_eq!(status, Status::OK);
    let traces = traces.as_array().expect("trace array");
    assert!(traces.len() >= 4, "expected traces, got {traces:?}");
    let mut saw_create = false;
    for value in traces {
        let trace = Trace::from_json(&value.to_string()).expect("schema 1 trace");
        trace.validate().expect("valid trace");
        if trace.method == "POST" && trace.path == "/posts" && trace.status == 201 {
            saw_create = true;
            assert_eq!(trace.route.as_deref(), Some("/posts"));
            for phase in ["route", "controller", "query", "render", "response"] {
                assert!(
                    trace
                        .events
                        .iter()
                        .any(|event| event.phase.as_str() == phase),
                    "trace is missing phase {phase}: {trace:?}"
                );
            }
            let response_event = trace
                .events
                .iter()
                .find(|event| event.phase.as_str() == "response")
                .expect("response event");
            assert!(
                response_event.data["bytes"].as_u64().unwrap_or(0) > 0,
                "response bytes should be recorded: {response_event:?}"
            );
        }
    }
    assert!(saw_create, "trace buffer should include POST /posts");

    let (status, webhook) = json_call(&app, Request::post("/webhooks/test").body("ignored")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(webhook, json!({ "received": true }));

    let upload = Request::post("/files")
        .header("content-type", "text/plain")
        .body("hello");
    let response = app.call(upload).await;
    assert_eq!(response.status, Status::CREATED);
    let uploaded: Value = serde_json::from_str(&response.body_string()).unwrap();
    let digest = Sha256::digest(b"hello");
    let expected_id: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    assert_eq!(uploaded["file"]["id"], expected_id);
    assert_eq!(uploaded["file"]["size"], 5);
    assert_eq!(uploaded["file"]["content_type"], "text/plain");

    let download = app
        .call(Request::get(format!("/files/{expected_id}")))
        .await;
    assert_eq!(download.status, Status::OK);
    assert_eq!(download.body_string(), "hello");
    assert_eq!(download.headers.get("content-type"), Some("text/plain"));

    let missing = app.call(Request::get("/files/nope")).await;
    assert_eq!(missing.status, Status::NOT_FOUND);
    let missing_json: Value = serde_json::from_str(&missing.body_string()).unwrap();
    assert_eq!(missing_json["error"], "not found");

    let (status, _) = json_call(&app, Request::post("/__conformance/reset")).await;
    assert_eq!(status, Status::OK);
    let (status, traces) = json_call(&app, Request::get("/__conformance/trace")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(traces, json!([]));
    let (status, mail) = json_call(&app, Request::get("/__conformance/mail")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(mail, json!([]));
    let (status, jobs) = json_call(&app, Request::get("/__conformance/jobs")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(jobs, json!({ "enqueued": [], "performed": [] }));
    let (status, posts) = json_call(&app, Request::get("/posts")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(posts["posts"].as_array().unwrap().len(), 3);
    let gone = app.call(Request::get("/posts/13")).await;
    assert_eq!(gone.status, Status::NOT_FOUND);
}

#[tokio::test]
async fn given_clock_model_jobs_and_mail_follow_the_contract() {
    let app = build_app(true).unwrap();

    let (status, clock) = json_call(
        &app,
        json_request(
            "POST",
            "/__conformance/clock",
            json!({ "at": "2026-02-01T09:30:00Z" }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(clock["now"], "2026-02-01T09:30:00Z");

    let (status, invalid_clock) = json_call(
        &app,
        json_request("POST", "/__conformance/clock", json!({ "advance": -1 })),
    )
    .await;
    assert_eq!(status, Status::BAD_REQUEST);
    assert!(invalid_clock["error"].is_string());

    let (status, given) = json_call(
        &app,
        json_request(
            "POST",
            "/__conformance/given",
            json!({
                "records": {
                    "posts": [{
                        "id": 20,
                        "user_id": 3,
                        "title": "Given post"
                    }],
                    "jobs": [{
                        "id": 1,
                        "kind": "ResetCache"
                    }],
                    "mails": [{
                        "id": 1,
                        "from_address": "noreply@example.com",
                        "to_address": "ada@example.com",
                        "subject": "Hello",
                        "body": "token=abc123"
                    }]
                }
            }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK, "{given}");
    assert_eq!(given["inserted"], 3);

    let (status, found) = json_call(
        &app,
        json_request(
            "POST",
            "/__conformance/model",
            json!({ "kind": "model", "op": "find", "model": "Post", "id": 20 }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(found["row"]["body"], "");
    assert_eq!(found["row"]["published"], false);
    assert_eq!(found["row"]["created_at"], "2026-02-01T09:30:00Z");
    assert_eq!(found["row"]["updated_at"], "2026-02-01T09:30:00Z");

    let (status, saved) = json_call(
        &app,
        json_request(
            "POST",
            "/__conformance/model",
            json!({
                "kind": "model",
                "op": "save",
                "model": "Post",
                "attributes": { "user_id": 1, "title": "Saved model post" }
            }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(saved["row"]["id"], 21);
    assert_eq!(saved["row"]["created_at"], "2026-02-01T09:30:00Z");
    assert_eq!(saved["errors"], json!({}));

    let (status, invalid_update) = json_call(
        &app,
        json_request(
            "POST",
            "/__conformance/model",
            json!({
                "kind": "model",
                "op": "update",
                "model": "Post",
                "id": 21,
                "attributes": { "title": "  " }
            }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(invalid_update["row"], Value::Null);
    assert_eq!(invalid_update["errors"]["title"], json!(["can't be blank"]));

    let (status, tags) = json_call(
        &app,
        json_request(
            "POST",
            "/__conformance/model",
            json!({
                "kind": "model",
                "op": "association",
                "model": "Post",
                "id": 10,
                "name": "tags",
                "order": "name"
            }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(tags["rows"].as_array().unwrap().len(), 2);
    assert_eq!(tags["rows"][0]["name"], "news");

    let (status, destroyed) = json_call(
        &app,
        json_request(
            "POST",
            "/__conformance/model",
            json!({ "kind": "model", "op": "destroy", "model": "Post", "id": 10 }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(destroyed["count"], 1);
    let (status, comment) = json_call(
        &app,
        json_request(
            "POST",
            "/__conformance/model",
            json!({ "kind": "model", "op": "find", "model": "Comment", "id": 100 }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(comment["row"], Value::Null);

    let (status, sql) = json_call(
        &app,
        json_request(
            "POST",
            "/__conformance/model",
            json!({
                "kind": "model",
                "op": "sql",
                "statement": "SELECT id, title FROM posts WHERE id >= ? ORDER BY id",
                "binds": [11]
            }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(sql["rows"][0]["id"], 11);
    assert_eq!(sql["rows"][1]["id"], 12);
    assert_eq!(sql["rows"][2]["id"], 20);

    let (status, unknown) = json_call(
        &app,
        json_request(
            "POST",
            "/__conformance/model",
            json!({ "kind": "model", "op": "find", "model": "Nope", "id": 1 }),
        ),
    )
    .await;
    assert_eq!(status, Status::BAD_REQUEST);
    assert!(unknown["error"].is_string());

    let (status, jobs) = json_call(&app, Request::get("/__conformance/jobs")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(jobs["enqueued"].as_array().unwrap().len(), 1);
    assert_eq!(jobs["enqueued"][0]["queue"], "default");
    assert_eq!(jobs["enqueued"][0]["payload"], "{}");
    assert_eq!(jobs["enqueued"][0]["status"], "queued");

    let (status, ran) = json_call(&app, Request::post("/jobs/run")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(ran["performed"], 1);
    let (status, jobs) = json_call(&app, Request::get("/__conformance/jobs")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(jobs["enqueued"], json!([]));
    assert_eq!(jobs["performed"][0]["status"], "performed");
    assert_eq!(jobs["performed"][0]["attempts"], 1);
    assert_eq!(jobs["performed"][0]["updated_at"], "2026-02-01T09:30:00Z");

    let (status, mail) = json_call(&app, Request::get("/__conformance/mail")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(mail[0]["to_address"], "ada@example.com");
    assert_eq!(mail[0]["body"], "token=abc123");
    let (status, cleared) = json_call(&app, Request::post("/__conformance/mail/clear")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(cleared["cleared"], 1);
    let (status, mail) = json_call(&app, Request::get("/__conformance/mail")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(mail, json!([]));

    // Replacing posts clears the table and restarts its automatic ids.
    let (status, given) = json_call(
        &app,
        json_request(
            "POST",
            "/__conformance/given",
            json!({ "replace": ["posts"], "records": { "posts": [] } }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK, "{given}");
    let (status, saved) = json_call(
        &app,
        json_request(
            "POST",
            "/__conformance/model",
            json!({
                "kind": "model",
                "op": "save",
                "model": "Post",
                "attributes": { "user_id": 1, "title": "Fresh table" }
            }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(saved["row"]["id"], 1);
}

#[tokio::test]
async fn audit_adapter_records_lists_restores_replays_and_resets() {
    let app = build_app(true).unwrap();

    let (status, events) = json_call(&app, Request::get("/__conformance/audit")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(events, json!([]));

    let (status, created) = json_call(
        &app,
        json_request(
            "POST",
            "/audit",
            json!({
                "actor": "user:7",
                "action": "update",
                "subject": "post:3",
                "before": { "title": "Old", "drop": 1, "gap": null },
                "after": { "title": "New", "add": true }
            }),
        )
        .header("x-request-id", "req-42"),
    )
    .await;
    assert_eq!(status, Status::CREATED, "{created}");
    let event = &created["event"];
    assert_eq!(event["id"], 1);
    assert_eq!(event["actor"], "user:7");
    assert_eq!(event["action"], "update");
    assert_eq!(event["subject"], "post:3");
    assert_eq!(event["request_id"], "req-42");
    assert_eq!(event["timestamp_ms"], 1_767_225_600_000u64);
    assert_eq!(
        event["changes"],
        json!([
            { "field": "add", "before": null, "after": true },
            { "field": "drop", "before": 1, "after": null },
            { "field": "gap", "before": null, "after": null },
            { "field": "title", "before": "Old", "after": "New" }
        ])
    );

    let stored = app.audit().events().unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(serde_json::to_value(&stored[0]).unwrap(), *event);

    let (status, invalid) = json_call(
        &app,
        json_request(
            "POST",
            "/audit",
            json!({ "actor": "", "action": "update", "subject": "post:3" }),
        ),
    )
    .await;
    assert_eq!(status, Status::BAD_REQUEST);
    assert!(invalid["error"].is_string());
    assert_eq!(app.audit().events().unwrap().len(), 1);

    let (status, _) = json_call(
        &app,
        json_request(
            "POST",
            "/audit",
            json!({ "actor": "system", "action": "touch", "subject": "post:4" }),
        ),
    )
    .await;
    assert_eq!(status, Status::CREATED);
    let (status, listed) = json_call(&app, Request::get("/audit")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(listed["events"].as_array().unwrap().len(), 2);
    let (status, filtered) = json_call(&app, Request::get("/audit?subject=post:3")).await;
    assert_eq!(status, Status::OK);
    let filtered_events = filtered["events"].as_array().unwrap();
    assert_eq!(filtered_events.len(), 1);
    assert_eq!(filtered_events[0]["id"], 1);
    let (status, unknown_query) = json_call(&app, Request::get("/audit?bogus=1")).await;
    assert_eq!(status, Status::BAD_REQUEST);
    assert!(unknown_query["error"].is_string());

    let (status, restored) = json_call(
        &app,
        json_request(
            "POST",
            "/audit/1/restore",
            json!({ "target": { "title": "New", "add": true } }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK, "{restored}");
    assert_eq!(
        restored["target"],
        json!({ "title": "Old", "drop": 1, "gap": null })
    );
    let (status, replayed) = json_call(
        &app,
        json_request(
            "POST",
            "/audit/1/replay",
            json!({ "target": { "title": "Old", "drop": 1, "gap": null } }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK, "{replayed}");
    assert_eq!(replayed["target"], json!({ "title": "New", "add": true }));
    let (status, missing) = json_call(
        &app,
        json_request("POST", "/audit/99/restore", json!({ "target": {} })),
    )
    .await;
    assert_eq!(status, Status::NOT_FOUND);
    assert_eq!(missing["error"], "not found");
    let (status, bad_target) = json_call(
        &app,
        json_request("POST", "/audit/1/restore", json!({ "target": [] })),
    )
    .await;
    assert_eq!(status, Status::BAD_REQUEST);
    assert!(bad_target["error"].is_string());

    let (status, cleared) = json_call(&app, Request::post("/__conformance/audit/clear")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(cleared["cleared"], 2);
    let (status, _) = json_call(
        &app,
        json_request(
            "POST",
            "/audit",
            json!({ "actor": "system", "action": "touch", "subject": "post:4" }),
        ),
    )
    .await;
    assert_eq!(status, Status::CREATED);
    let (status, events) = json_call(&app, Request::get("/__conformance/audit")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(events[0]["id"], 1, "ids restart after clear: {events}");

    let (status, _) = json_call(&app, Request::post("/__conformance/reset")).await;
    assert_eq!(status, Status::OK);
    let (status, events) = json_call(&app, Request::get("/__conformance/audit")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(events, json!([]));
    assert!(app.audit().events().unwrap().is_empty());
}

#[tokio::test]
async fn flags_adapter_upserts_lists_evaluates_kills_and_resets() {
    let app = build_app(true).unwrap();

    let (status, flags) = json_call(&app, Request::get("/__conformance/flags")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(flags, json!([]));

    let (status, created) = json_call(
        &app,
        json_request(
            "PUT",
            "/flags/checkout",
            json!({
                "enabled": true,
                "percentage": 40,
                "allow": ["user-1"],
                "deny": ["user-2"]
            }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK, "{created}");
    assert_eq!(
        created["flag"],
        json!({
            "name": "checkout",
            "enabled": true,
            "percentage": 40,
            "allow": ["user-1"],
            "deny": ["user-2"],
            "kill_switch": false
        })
    );
    let stored = app
        .flags()
        .read()
        .unwrap()
        .get("checkout")
        .expect("flag is in the host store");
    assert_eq!(stored.percentage(), 40);
    assert!(app
        .flags()
        .read()
        .unwrap()
        .evaluate("checkout", "user-1")
        .enabled());

    let (status, listed) = json_call(&app, Request::get("/flags")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(listed["flags"].as_array().unwrap().len(), 1);
    assert_eq!(listed["flags"][0]["name"], "checkout");

    let (status, allowed) = json_call(
        &app,
        Request::get("/flags/checkout/evaluate?subject=user-1"),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(
        allowed["evaluation"],
        json!({ "enabled": true, "reason": "allow_list", "bucket": null })
    );
    let (status, denied) = json_call(
        &app,
        Request::get("/flags/checkout/evaluate?subject=user-2"),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(
        denied["evaluation"],
        json!({ "enabled": false, "reason": "deny_list", "bucket": null })
    );
    let (status, bucketed) = json_call(
        &app,
        Request::get("/flags/checkout/evaluate?subject=user-3"),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(
        bucketed["evaluation"],
        json!({ "enabled": true, "reason": "percentage", "bucket": 25 })
    );
    let (status, missing) =
        json_call(&app, Request::get("/flags/nope/evaluate?subject=user-3")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(
        missing["evaluation"],
        json!({ "enabled": false, "reason": "not_found", "bucket": null })
    );

    let (status, killed) = json_call(
        &app,
        json_request(
            "PUT",
            "/flags/checkout",
            json!({
                "enabled": true,
                "percentage": 40,
                "allow": ["user-1"],
                "deny": ["user-2"],
                "kill_switch": true
            }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK, "{killed}");
    assert_eq!(killed["flag"]["kill_switch"], true);
    let (status, killed_eval) = json_call(
        &app,
        Request::get("/flags/checkout/evaluate?subject=user-1"),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(
        killed_eval["evaluation"],
        json!({ "enabled": false, "reason": "kill_switch", "bucket": null })
    );
    assert_eq!(
        app.flags()
            .read()
            .unwrap()
            .evaluate("checkout", "user-1")
            .reason(),
        iron::flags::Reason::KillSwitch
    );

    let (status, bad_percentage) = json_call(
        &app,
        json_request("PUT", "/flags/checkout", json!({ "percentage": 101 })),
    )
    .await;
    assert_eq!(status, Status::BAD_REQUEST);
    assert!(bad_percentage["error"].is_string());
    let (status, bad_name) =
        json_call(&app, json_request("PUT", "/flags/has%20space", json!({}))).await;
    assert_eq!(status, Status::BAD_REQUEST);
    assert!(bad_name["error"].is_string());
    let (status, bad_query) = json_call(
        &app,
        Request::get("/flags/checkout/evaluate?subject=user-1&bogus=1"),
    )
    .await;
    assert_eq!(status, Status::BAD_REQUEST);
    assert!(bad_query["error"].is_string());

    let (status, cleared) = json_call(&app, Request::post("/__conformance/flags/clear")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(cleared["cleared"], 1);
    assert!(app.flags().read().unwrap().is_empty());

    let (status, _) = json_call(
        &app,
        json_request("PUT", "/flags/again", json!({ "enabled": true })),
    )
    .await;
    assert_eq!(status, Status::OK);
    app.flags()
        .write()
        .unwrap()
        .insert(Flag::new("direct").unwrap().with_enabled(true));
    let (status, _) = json_call(&app, Request::post("/__conformance/reset")).await;
    assert_eq!(status, Status::OK);
    let (status, flags) = json_call(&app, Request::get("/__conformance/flags")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(flags, json!([]));
    assert!(app.flags().read().unwrap().is_empty());
}

#[tokio::test]
async fn auth_router_is_mounted_at_auth_and_seed_users_sign_in() {
    let app = build_app(true).unwrap();

    let page = app
        .call(Request::get("/auth/login").header("accept", "text/html"))
        .await;
    assert_eq!(page.status, Status::OK, "body: {}", page.body_string());
    let body = page.body_string();
    assert!(body.contains("Welcome back"), "body: {body}");
    assert_eq!(page.headers.get("cache-control"), Some("no-store"));
    assert_eq!(page.headers.get("x-content-type-options"), Some("nosniff"));
    let cookie_name = "conformance_session";
    let anonymous = page.cookie(cookie_name).expect("anonymous session cookie");
    let csrf = csrf_from_html(&body);

    let login = app
        .call(
            Request::post("/auth/login")
                .header("cookie", format!("{cookie_name}={anonymous}"))
                .header("accept", "application/json")
                .header("content-type", "application/json")
                .header("x-csrf-token", &csrf)
                .body(r#"{"email":"ada@example.com","password":"correct horse battery staple"}"#),
        )
        .await;
    assert_eq!(
        login.status,
        Status::OK,
        "login body: {}",
        login.body_string()
    );
    let login_body = login.body_string();
    assert!(login_body.contains("ada@example.com"), "{login_body}");
    let signed_in_cookie = login.cookie(cookie_name).expect("signed-in cookie");

    let session = app
        .call(
            Request::get("/auth/session")
                .header("cookie", format!("{cookie_name}={signed_in_cookie}"))
                .header("accept", "application/json"),
        )
        .await;
    assert_eq!(session.status, Status::OK);
    let session_body = session.body_string();
    assert!(session_body.contains("ada@example.com"), "{session_body}");
    let session_json: Value = serde_json::from_str(&session_body).unwrap();
    assert_eq!(session_json["user"]["id"], 1);
    assert_eq!(session_json["user"]["created_at"], "2026-01-01 00:00:00");
    let session_csrf = session_json["csrf_token"].as_str().expect("session csrf");

    let logout = app
        .call(
            Request::post("/auth/logout")
                .header("cookie", format!("{cookie_name}={signed_in_cookie}"))
                .header("accept", "application/json")
                .header("x-csrf-token", session_csrf),
        )
        .await;
    assert_eq!(
        logout.status,
        Status::OK,
        "logout: {}",
        logout.body_string()
    );
    let logout_json: Value = serde_json::from_str(&logout.body_string()).unwrap();
    assert_eq!(logout_json["signed_out"], true);

    let no_csrf = app
        .call(
            Request::post("/auth/login")
                .header("accept", "application/json")
                .header("content-type", "application/json")
                .body(r#"{"email":"nobody@example.com","password":"wrong-password"}"#),
        )
        .await;
    assert_eq!(no_csrf.status, Status::FORBIDDEN);
    let no_csrf_body: Value = serde_json::from_str(&no_csrf.body_string()).unwrap();
    assert_eq!(
        no_csrf_body["error"]["message"],
        "Can't verify CSRF token authenticity."
    );

    // AUTH-01: the admin scope is exposed on its own mount with its own
    // session cookie and the same seeded account.
    let admin_page = app
        .call(Request::get("/admin/auth/login").header("accept", "text/html"))
        .await;
    assert_eq!(
        admin_page.status,
        Status::OK,
        "admin login body: {}",
        admin_page.body_string()
    );
    let admin_body = admin_page.body_string();
    assert!(admin_body.contains("Welcome back"), "{admin_body}");
    let admin_cookie = "_iron_auth_admin_session";
    let admin_anon = admin_page
        .cookie(admin_cookie)
        .expect("admin anonymous cookie");
    assert!(admin_page.cookie("conformance_session").is_none());
    let admin_csrf = csrf_from_html(&admin_body);
    let admin_login = app
        .call(
            Request::post("/admin/auth/login")
                .header("cookie", format!("{admin_cookie}={admin_anon}"))
                .header("accept", "application/json")
                .header("content-type", "application/json")
                .header("x-csrf-token", &admin_csrf)
                .body(r#"{"email":"ada@example.com","password":"correct horse battery staple"}"#),
        )
        .await;
    assert_eq!(
        admin_login.status,
        Status::OK,
        "admin login body: {}",
        admin_login.body_string()
    );
    assert!(admin_login.body_string().contains("ada@example.com"));

    let root = app.call(Request::get("/auth/")).await;
    assert_eq!(
        root.status,
        Status::SEE_OTHER,
        "root: {}",
        root.body_string()
    );
}

#[tokio::test]
async fn auth_seed_bearer_given_users_and_fk_given_follow_the_spec() {
    let app = build_app_with_base_url(true, "http://127.0.0.1:4567").unwrap();

    // The seed bearer token authenticates through the fixture api_tokens row.
    let bearer = app
        .call(
            Request::get("/auth/session")
                .header("authorization", "Bearer iron_api_conformance_seed")
                .header("accept", "application/json"),
        )
        .await;
    assert_eq!(bearer.status, Status::OK, "{}", bearer.body_string());
    let bearer_json: Value = serde_json::from_str(&bearer.body_string()).unwrap();
    assert_eq!(bearer_json["user"]["id"], 1);
    assert_eq!(bearer_json["user"]["email"], "ada@example.com");
    assert_eq!(bearer_json["user"]["created_at"], "2026-01-01 00:00:00");

    // A token whose row expires before the test clock does not authenticate.
    let (status, _) = json_call(
        &app,
        json_request(
            "POST",
            "/__conformance/clock",
            json!({ "at": "2027-01-02T00:00:00Z" }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    let expired = app
        .call(
            Request::get("/auth/session")
                .header("authorization", "Bearer iron_api_conformance_seed")
                .header("accept", "application/json"),
        )
        .await;
    assert_eq!(expired.status, Status::OK);
    let expired_json: Value = serde_json::from_str(&expired.body_string()).unwrap();
    assert_eq!(expired_json["user"], Value::Null);

    let (status, _) = json_call(&app, Request::post("/__conformance/reset")).await;
    assert_eq!(status, Status::OK);

    // Cross-table foreign keys work with records inserted in sorted table-name
    // order, and fractional timestamps normalize to whole seconds.
    let seed_hash = "$argon2id$v=19$m=19456,t=2,p=1$Y29uZm9ybWFuY2Utc2FsdA$9W1CsDdhPDrExG2qeFXrJDMhX8cMzS+DuxzNqiRo+PY";
    let (status, given) = json_call(
        &app,
        json_request(
            "POST",
            "/__conformance/given",
            json!({
                "records": {
                    "users": [{
                        "id": 20,
                        "email": "new@example.com",
                        "name": "New User",
                        "encrypted_password": seed_hash,
                        "created_at": "2026-01-05T00:00:00Z",
                        "updated_at": "2026-01-05T00:00:00Z"
                    }],
                    "posts": [{
                        "id": 30,
                        "user_id": 20,
                        "title": "Given with user",
                        "created_at": "2026-01-02T00:00:00.900Z"
                    }]
                }
            }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK, "{given}");
    assert_eq!(given["inserted"], 2);
    let (status, post) = json_call(
        &app,
        json_request(
            "POST",
            "/__conformance/model",
            json!({ "kind": "model", "op": "find", "model": "Post", "id": 30 }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(post["row"]["user_id"], 20);
    assert_eq!(post["row"]["created_at"], "2026-01-02T00:00:00Z");

    // A user inserted by `given` signs in with the seed password hash.
    let page = app
        .call(Request::get("/auth/login").header("accept", "text/html"))
        .await;
    assert_eq!(page.status, Status::OK);
    let body = page.body_string();
    let anonymous = page
        .cookie("conformance_session")
        .expect("anonymous session cookie");
    let csrf = csrf_from_html(&body);
    let login = app
        .call(
            Request::post("/auth/login")
                .header("cookie", format!("conformance_session={anonymous}"))
                .header("accept", "application/json")
                .header("content-type", "application/json")
                .header("x-csrf-token", &csrf)
                .body(r#"{"email":"new@example.com","password":"correct horse battery staple"}"#),
        )
        .await;
    assert_eq!(login.status, Status::OK, "login: {}", login.body_string());
    let login_json: Value = serde_json::from_str(&login.body_string()).unwrap();
    assert_eq!(login_json["user"]["email"], "new@example.com");
    assert_eq!(login_json["user"]["created_at"], "2026-01-05 00:00:00");

    // Order validation is checked even when the association source is missing.
    let (status, bad_order) = json_call(
        &app,
        json_request(
            "POST",
            "/__conformance/model",
            json!({
                "kind": "model",
                "op": "association",
                "model": "Post",
                "id": 999,
                "name": "tags",
                "order": "bogus"
            }),
        ),
    )
    .await;
    assert_eq!(status, Status::BAD_REQUEST);
    assert!(
        bad_order["error"]
            .as_str()
            .unwrap_or_default()
            .contains("bogus"),
        "{bad_order}"
    );
}

#[tokio::test]
async fn auth_confirmable_toggle_validates_and_resets() {
    let app = build_app(true).unwrap();

    let (status, body) = json_call(
        &app,
        json_request(
            "POST",
            "/__conformance/auth/confirmable",
            json!({ "confirmable": true }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(body, json!({ "ok": true, "confirmable": true }));

    for value in [
        json!({}),
        json!({ "confirmable": true, "extra": 1 }),
        json!({ "confirmable": "yes" }),
        json!([]),
    ] {
        let (status, _) = json_call(
            &app,
            json_request("POST", "/__conformance/auth/confirmable", value),
        )
        .await;
        assert_eq!(status, Status::BAD_REQUEST);
    }
    let malformed = app
        .call(
            Request::post("/__conformance/auth/confirmable")
                .header("content-type", "application/json")
                .body("{"),
        )
        .await;
    assert_eq!(malformed.status, Status::BAD_REQUEST);

    let (status, body) = json_call(
        &app,
        json_request(
            "POST",
            "/__conformance/auth/confirmable",
            json!({ "confirmable": false }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(body["confirmable"], false);

    // Enable confirmation, then reset: the spec default is off, so a new
    // registration is immediately confirmed and signed in.
    let (status, _) = json_call(
        &app,
        json_request(
            "POST",
            "/__conformance/auth/confirmable",
            json!({ "confirmable": true }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    let (mail_status, mails) = json_call(&app, Request::get("/__conformance/mail")).await;
    assert_eq!(mail_status, Status::OK);
    assert_eq!(mails, json!([]));
    let seeded_page = app
        .call(Request::get("/auth/login").header("accept", "text/html"))
        .await;
    let seeded_body = seeded_page.body_string();
    let seeded_cookie = seeded_page
        .cookie("conformance_session")
        .expect("anonymous session");
    let seeded_csrf = csrf_from_html(&seeded_body);
    let seeded_login = app
        .call(
            Request::post("/auth/login")
                .header("cookie", format!("conformance_session={seeded_cookie}"))
                .header("accept", "application/json")
                .header("content-type", "application/json")
                .header("x-csrf-token", &seeded_csrf)
                .body(r#"{"email":"ada@example.com","password":"correct horse battery staple"}"#),
        )
        .await;
    assert_eq!(
        seeded_login.status,
        Status::OK,
        "seeded login body: {}",
        seeded_login.body_string()
    );

    // The admin scope follows the same confirmation mode and keeps seeded
    // accounts confirmed.
    let admin_page = app
        .call(Request::get("/admin/auth/login").header("accept", "text/html"))
        .await;
    let admin_body = admin_page.body_string();
    let admin_cookie = admin_page
        .cookie("_iron_auth_admin_session")
        .expect("admin anonymous session");
    let admin_csrf = csrf_from_html(&admin_body);
    let admin_login = app
        .call(
            Request::post("/admin/auth/login")
                .header("cookie", format!("_iron_auth_admin_session={admin_cookie}"))
                .header("accept", "application/json")
                .header("content-type", "application/json")
                .header("x-csrf-token", &admin_csrf)
                .body(r#"{"email":"ada@example.com","password":"correct horse battery staple"}"#),
        )
        .await;
    assert_eq!(
        admin_login.status,
        Status::OK,
        "admin seeded login body: {}",
        admin_login.body_string()
    );
    let admin_register_page = app
        .call(Request::get("/admin/auth/login").header("accept", "text/html"))
        .await;
    let admin_register_body = admin_register_page.body_string();
    let admin_register_cookie = admin_register_page
        .cookie("_iron_auth_admin_session")
        .expect("admin anonymous session");
    let admin_register_csrf = csrf_from_html(&admin_register_body);
    let admin_register = app
        .call(
            Request::post("/admin/auth/register")
                .header(
                    "cookie",
                    format!("_iron_auth_admin_session={admin_register_cookie}"),
                )
                .header("accept", "application/json")
                .header("content-type", "application/json")
                .header("x-csrf-token", &admin_register_csrf)
                .body(
                    r#"{"email":"admin-confirm-me@example.com","password":"correct horse battery staple","password_confirmation":"correct horse battery staple"}"#,
                ),
        )
        .await;
    assert_eq!(
        admin_register.status,
        Status::CREATED,
        "admin register body: {}",
        admin_register.body_string()
    );
    let admin_register_json: Value = serde_json::from_str(&admin_register.body_string()).unwrap();
    assert_eq!(admin_register_json["user"]["confirmed"], false);
    assert_eq!(admin_register_json["confirmation_required"], true);
    let (mail_status, mails) = json_call(&app, Request::get("/__conformance/mail")).await;
    assert_eq!(mail_status, Status::OK);
    let mails = mails.as_array().expect("mail array");
    assert_eq!(mails.len(), 1);
    assert_eq!(mails[0]["to_address"], "admin-confirm-me@example.com");
    assert_eq!(mails[0]["subject"], "Confirm your email");

    let (status, _) = json_call(
        &app,
        json_request("POST", "/__conformance/reset", json!({})),
    )
    .await;
    assert_eq!(status, Status::OK);

    let page = app
        .call(Request::get("/auth/login").header("accept", "text/html"))
        .await;
    let body = page.body_string();
    let cookie = page
        .cookie("conformance_session")
        .expect("anonymous session");
    let csrf = csrf_from_html(&body);
    let register = app
        .call(
            Request::post("/auth/register")
                .header("cookie", format!("conformance_session={cookie}"))
                .header("accept", "application/json")
                .header("content-type", "application/json")
                .header("x-csrf-token", &csrf)
                .body(
                    r#"{"email":"reset-check@example.com","password":"correct horse battery staple","password_confirmation":"correct horse battery staple"}"#,
                ),
        )
        .await;
    assert_eq!(
        register.status,
        Status::CREATED,
        "register body: {}",
        register.body_string()
    );
    let register_body: Value = serde_json::from_str(&register.body_string()).unwrap();
    assert_eq!(register_body["user"]["confirmed"], true);
    assert!(register_body.get("confirmation_required").is_none());
}

#[tokio::test]
async fn auth_mail_uses_the_fixture_base_url_and_test_clock() {
    let app = build_app_with_base_url(true, "http://127.0.0.1:4567").unwrap();
    let (status, _) = json_call(
        &app,
        json_request(
            "POST",
            "/__conformance/clock",
            json!({ "at": "2026-03-04T05:06:07Z" }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);

    let page = app
        .call(Request::get("/auth/password/forgot").header("accept", "text/html"))
        .await;
    assert_eq!(page.status, Status::OK, "{}", page.body_string());
    let body = page.body_string();
    let anonymous = page
        .cookie("conformance_session")
        .expect("anonymous session cookie");
    let csrf = csrf_from_html(&body);
    let forgot = app
        .call(
            Request::post("/auth/password/forgot")
                .header("cookie", format!("conformance_session={anonymous}"))
                .header("accept", "application/json")
                .header("content-type", "application/json")
                .header("x-csrf-token", &csrf)
                .body(r#"{"email":"ada@example.com"}"#),
        )
        .await;
    assert_eq!(
        forgot.status,
        Status::OK,
        "forgot: {}",
        forgot.body_string()
    );
    let (status, mail) = json_call(&app, Request::get("/__conformance/mail")).await;
    assert_eq!(status, Status::OK);
    let mail = mail.as_array().expect("mail array");
    assert_eq!(mail.len(), 1, "mail: {mail:?}");
    assert_eq!(mail[0]["to_address"], "ada@example.com");
    assert_eq!(mail[0]["created_at"], "2026-03-04T05:06:07Z");
    let body = mail[0]["body"].as_str().unwrap_or_default();
    assert!(
        body.contains("http://127.0.0.1:4567/auth/password/reset"),
        "mail body should link to the bound base URL: {body}"
    );
}

#[tokio::test]
async fn auth_routes_match_the_shared_route_table() {
    let app = build_app(true).unwrap();
    let table: Value =
        serde_json::from_str(include_str!("../../../conformance/routes.json")).unwrap();
    let routes = table["routes"].as_array().expect("routes array");
    let mut checked = 0;
    for route in routes {
        let method = route["method"].as_str().expect("route method");
        let path = route["path"].as_str().expect("route path");
        let full_path = format!("/auth{path}");
        let request = if method == "POST" {
            Request::post(&full_path)
        } else {
            Request::get(&full_path)
        };
        let response = app.call(request).await;
        let allowed: Vec<u16> = route["expect"]
            .as_array()
            .expect("route expect")
            .iter()
            .filter_map(Value::as_u64)
            .map(|code| code as u16)
            .collect();
        let code = response.status.code();
        assert!(
            allowed.contains(&code),
            "{method} {full_path} answered {code}, allowed {allowed:?}"
        );
        checked += 1;
    }
    assert_eq!(checked, 17);
}

#[tokio::test]
async fn auth_roots_redirect_and_bare_trailing_slash_returns_404() {
    use tower::ServiceExt;

    let app = build_app(true).unwrap();
    let router = app.build_router();
    for (path, location) in [
        ("/auth", "/auth/login"),
        ("/admin/auth", "/admin/auth/login"),
    ] {
        let request = axum::http::Request::builder()
            .uri(path)
            .body(axum::body::Body::empty())
            .unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        assert_eq!(
            response.status(),
            axum::http::StatusCode::SEE_OTHER,
            "{path}"
        );
        assert_eq!(
            response
                .headers()
                .get("location")
                .and_then(|value| value.to_str().ok()),
            Some(location),
            "{path}"
        );
    }
    for path in ["/auth/", "/admin/auth/"] {
        let request = axum::http::Request::builder()
            .uri(path)
            .body(axum::body::Body::empty())
            .unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        assert_eq!(
            response.status(),
            axum::http::StatusCode::NOT_FOUND,
            "{path}"
        );
        assert_eq!(
            response
                .headers()
                .get("content-type")
                .and_then(|value| value.to_str().ok()),
            Some("application/json; charset=utf-8"),
            "{path}"
        );
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(body.as_ref(), br#"{"error":"not found"}"#, "{path}");
    }
}

#[tokio::test]
async fn host_http_semantics_and_trace_failures_are_recorded() {
    let app = build_app(true).unwrap();
    let reset = app
        .call(json_request("POST", "/__conformance/reset", json!({})))
        .await;
    assert_eq!(reset.status, Status::OK);

    let get = app
        .call(
            Request::get("/posts")
                .header("accept", "application/json")
                .header("x-request-id", "host-test-1"),
        )
        .await;
    assert_eq!(get.status, Status::OK);
    assert_eq!(
        get.headers.get("content-type"),
        Some("application/json; charset=utf-8")
    );
    assert_eq!(get.headers.get("x-request-id"), Some("host-test-1"));
    let get_length = get.body_string().len() as u64;
    let get_json: Value = serde_json::from_str(&get.body_string()).unwrap();
    assert_eq!(get_json["posts"].as_array().unwrap().len(), 3);

    let head = app
        .call(
            Request::head("/posts")
                .header("accept", "application/json")
                .header("x-request-id", "host-test-2"),
        )
        .await;
    assert_eq!(head.status, Status::OK);
    assert_eq!(head.headers.get("x-request-id"), Some("host-test-2"));
    assert_eq!(
        head.headers.get("content-type"),
        Some("application/json; charset=utf-8")
    );

    let put = app
        .call(
            Request::put("/posts")
                .header("accept", "application/json")
                .header("x-request-id", "host-test-3"),
        )
        .await;
    assert_eq!(put.status, Status::METHOD_NOT_ALLOWED);
    assert_eq!(put.headers.get("allow"), Some("GET,HEAD,POST"));
    assert_eq!(put.headers.get("x-request-id"), Some("host-test-3"));
    assert_eq!(
        put.headers.get("content-type"),
        Some("application/json; charset=utf-8")
    );
    assert_eq!(
        serde_json::from_str::<Value>(&put.body_string()).unwrap(),
        json!({ "error": "method not allowed" })
    );

    let missing_post = app
        .call(
            Request::get("/posts/999999")
                .header("accept", "application/json")
                .header("x-request-id", "host-test-4"),
        )
        .await;
    assert_eq!(missing_post.status, Status::NOT_FOUND);
    assert_eq!(
        serde_json::from_str::<Value>(&missing_post.body_string()).unwrap(),
        json!({ "error": "not found" })
    );

    let missing = app
        .call(
            Request::get("/missing")
                .header("accept", "application/json")
                .header("x-request-id", "host-test-5"),
        )
        .await;
    assert_eq!(missing.status, Status::NOT_FOUND);
    assert_eq!(missing.headers.get("x-request-id"), Some("host-test-5"));
    assert_eq!(
        missing.headers.get("content-type"),
        Some("application/json; charset=utf-8")
    );
    assert_eq!(
        serde_json::from_str::<Value>(&missing.body_string()).unwrap(),
        json!({ "error": "not found" })
    );

    let generated = app
        .call(Request::get("/posts").header("accept", "application/json"))
        .await;
    assert_eq!(generated.status, Status::OK);
    assert_eq!(generated.headers.get("x-request-id"), Some("req-6"));

    let trace_response = app
        .call(Request::get("/__conformance/trace").header("x-request-id", "conformance-ignored"))
        .await;
    assert_eq!(trace_response.status, Status::OK);
    assert!(
        trace_response.headers.get("x-request-id").is_none(),
        "conformance paths skip the trace middleware"
    );
    let trace_json: Value = serde_json::from_str(&trace_response.body_string()).unwrap();
    let traces = trace_json.as_array().expect("trace array");
    assert_eq!(traces.len(), 6, "six feature requests, one trace each");
    let mut saw_put = false;
    let mut saw_missing_post = false;
    let mut saw_missing = false;
    let mut saw_head = false;
    for value in traces {
        let trace = Trace::from_json(&value.to_string()).expect("schema 1 trace");
        trace.validate().expect("valid trace");
        let has_error = trace
            .events
            .iter()
            .any(|event| event.phase.as_str() == "controller" && event.name == "error");
        match (trace.request_id.as_str(), trace.path.as_str()) {
            ("host-test-2", "/posts") => {
                saw_head = true;
                assert_eq!(trace.method, "HEAD");
                assert_eq!(trace.route.as_deref(), Some("/posts"));
                assert!(trace.events.iter().any(|event| {
                    event.phase.as_str() == "controller" && event.name == "PostsController#index"
                }));
                let response = trace
                    .events
                    .iter()
                    .find(|event| event.phase.as_str() == "response")
                    .expect("response event");
                assert_eq!(response.data["bytes"].as_u64(), Some(get_length));
                assert!(!has_error);
            }
            ("host-test-3", "/posts") => {
                saw_put = true;
                assert_eq!(trace.status, 405);
                assert_eq!(trace.route.as_deref(), Some("/posts"));
                assert!(has_error);
            }
            ("host-test-4", "/posts/999999") => {
                saw_missing_post = true;
                assert_eq!(trace.status, 404);
                assert_eq!(trace.route.as_deref(), Some("/posts/:id"));
                assert!(has_error);
            }
            ("host-test-5", "/missing") => {
                saw_missing = true;
                assert_eq!(trace.status, 404);
                assert_eq!(trace.route, None);
                assert!(has_error);
            }
            ("req-6", "/posts") => {
                assert_eq!(trace.status, 200);
                assert_eq!(trace.route.as_deref(), Some("/posts"));
                assert!(!has_error);
            }
            ("host-test-1", "/posts") => {
                assert_eq!(trace.status, 200);
                assert!(!has_error);
            }
            other => panic!("unexpected trace {other:?}: {trace:?}"),
        }
    }
    assert!(saw_head && saw_put && saw_missing_post && saw_missing);

    let reset = app
        .call(json_request("POST", "/__conformance/reset", json!({})))
        .await;
    assert_eq!(reset.status, Status::OK);
    let after_reset = app.call(Request::get("/flags")).await;
    assert_eq!(after_reset.headers.get("x-request-id"), Some("req-1"));
    let trace_response = app.call(Request::get("/__conformance/trace")).await;
    let trace_json: Value = serde_json::from_str(&trace_response.body_string()).unwrap();
    let traces = trace_json.as_array().expect("trace array");
    assert_eq!(traces.len(), 1);
    assert_eq!(traces[0]["request_id"], "req-1");
}

#[tokio::test]
async fn allow_order_and_wildcard_segments_follow_the_shared_route_contract() {
    let app = build_app(true).unwrap();
    let put = app.call(Request::put("/posts/13")).await;
    assert_eq!(put.status, Status::METHOD_NOT_ALLOWED);
    assert_eq!(put.headers.get("allow"), Some("GET,HEAD,PATCH,DELETE"));
    assert_eq!(
        serde_json::from_str::<Value>(&put.body_string()).unwrap(),
        json!({ "error": "method not allowed" })
    );

    let patch = app.call(Request::patch("/storage/blobs/k")).await;
    assert_eq!(patch.status, Status::METHOD_NOT_ALLOWED);
    assert_eq!(patch.headers.get("allow"), Some("PUT,GET,HEAD,DELETE"));

    let bare = app.call(Request::post("/storage/blobs")).await;
    assert_eq!(bare.status, Status::NOT_FOUND);
    assert_eq!(
        serde_json::from_str::<Value>(&bare.body_string()).unwrap(),
        json!({ "error": "not found" })
    );
}
