//! Webhooks adapter behavior tests: signing, verification, guard, retry,
//! delivery replay, capacity and reset.

use conformance_fixture::build_app;
use iron::{Application, Request, Status};
use serde_json::{json, Value};

async fn json_call(app: &Application, request: Request) -> (Status, Value) {
    let response = app.call(request).await;
    let body = serde_json::from_str(&response.body_string()).unwrap_or(Value::Null);
    (response.status, body)
}

fn json_request(method: &str, path: &str, value: Value) -> Request {
    let request = match method {
        "POST" => Request::post(path),
        "PUT" => Request::put(path),
        _ => Request::get(path),
    };
    request
        .header("content-type", "application/json")
        .header("accept", "application/json")
        .body(value.to_string())
}

#[tokio::test]
async fn webhooks_adapter_signs_verifies_retries_replays_and_resets() {
    let app = build_app(true).unwrap();

    let (status, endpoints) = json_call(&app, Request::get("/webhooks/endpoints")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(endpoints, json!({ "endpoints": [] }));

    let (status, invalid) = json_call(
        &app,
        json_request(
            "POST",
            "/webhooks/endpoints",
            json!({ "id": "ep_bad", "url": "ftp://example.test/hook", "secret": "s3cret" }),
        ),
    )
    .await;
    assert_eq!(status, Status::BAD_REQUEST);
    assert_eq!(
        invalid["error"],
        "a webhook endpoint must be an absolute http or https URL"
    );

    let (status, endpoint) = json_call(
        &app,
        json_request(
            "POST",
            "/webhooks/endpoints",
            json!({ "id": "ep_1", "url": "https://example.test/hook", "secret": "s3cret" }),
        ),
    )
    .await;
    assert_eq!(status, Status::CREATED);
    assert_eq!(
        endpoint,
        json!({ "endpoint": { "id": "ep_1", "url": "https://example.test/hook" } })
    );

    let (status, duplicate) = json_call(
        &app,
        json_request(
            "POST",
            "/webhooks/endpoints",
            json!({ "id": "ep_1", "url": "https://example.test/other", "secret": "s3cret" }),
        ),
    )
    .await;
    assert_eq!(status, Status::CONFLICT);
    assert_eq!(duplicate["error"], "endpoint `ep_1` already exists");

    let (status, event) = json_call(
        &app,
        json_request(
            "POST",
            "/webhooks/events",
            json!({ "id": "evt_1", "topic": "post.created", "payload": "{\"id\":1}" }),
        ),
    )
    .await;
    assert_eq!(status, Status::CREATED);
    assert_eq!(event["event"]["created_at_ms"], 1_767_225_600_000i64);

    let header =
        "t=1767225600000,v1=aa89362190bb46ef87a57e73ff8428c73cef02f959215712333099fc1159a163";
    let (status, signed) = json_call(
        &app,
        json_request(
            "POST",
            "/webhooks/sign",
            json!({ "endpoint_id": "ep_1", "event_id": "evt_1" }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(signed["header"], header);

    let (status, verified) = json_call(
        &app,
        json_request(
            "POST",
            "/webhooks/verify",
            json!({ "endpoint_id": "ep_1", "header": header, "body": "{\"id\":1}" }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(
        verified,
        json!({ "verified": true, "timestamp_ms": 1_767_225_600_000i64 })
    );

    let (status, wrong) = json_call(
        &app,
        json_request(
            "POST",
            "/webhooks/verify",
            json!({ "endpoint_id": "ep_1", "header": header, "body": "{\"id\":2}" }),
        ),
    )
    .await;
    assert_eq!(status, Status::BAD_REQUEST);
    assert_eq!(wrong["error"], "the webhook signature is invalid");

    let (status, guard) = json_call(
        &app,
        json_request(
            "PUT",
            "/webhooks/guard",
            json!({ "window_ms": 1000, "capacity": 1 }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(
        guard,
        json!({ "guard": { "window_ms": 1000, "capacity": 1, "len": 0 } })
    );
    let (status, accepted) = json_call(
        &app,
        json_request("POST", "/webhooks/guard/check", json!({ "key": "evt_1" })),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(accepted, json!({ "accepted": true, "len": 1 }));
    let (status, full) = json_call(
        &app,
        json_request("POST", "/webhooks/guard/check", json!({ "key": "evt_2" })),
    )
    .await;
    assert_eq!(status, Status::CONFLICT);
    assert_eq!(full["error"], "the webhook replay guard is full");
    let (status, _) = json_call(
        &app,
        json_request("POST", "/__conformance/clock", json!({ "advance": 2 })),
    )
    .await;
    assert_eq!(status, Status::OK);
    let (status, expired) = json_call(
        &app,
        json_request("POST", "/webhooks/guard/check", json!({ "key": "evt_1" })),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(expired, json!({ "accepted": true, "len": 1 }));

    let (status, log) = json_call(
        &app,
        json_request("PUT", "/webhooks/log", json!({ "capacity": 1 })),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(log, json!({ "log": { "capacity": 1, "len": 0 } }));

    let (status, delivery) = json_call(
        &app,
        json_request(
            "POST",
            "/webhooks/deliveries",
            json!({
                "event_id": "evt_1",
                "endpoint_id": "ep_1",
                "policy": { "max_attempts": 2, "base_delay_ms": 1000, "max_delay_ms": 4000 }
            }),
        ),
    )
    .await;
    assert_eq!(status, Status::CREATED);
    assert_eq!(delivery["delivery"]["state"], "queued");
    let id = delivery["delivery"]["id"].as_str().unwrap().to_string();
    assert_eq!(id, "5:evt_1:ep_1");

    let (status, in_flight) = json_call(
        &app,
        Request::post(format!("/webhooks/deliveries/{id}/in-flight"))
            .header("accept", "application/json"),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(in_flight["delivery"]["state"], "in_flight");

    let (status, failed) = json_call(
        &app,
        json_request(
            "POST",
            &format!("/webhooks/deliveries/{id}/attempts"),
            json!({ "number": 1, "status": 500 }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(failed["delivery"]["state"], "failed");
    assert_eq!(failed["delivery"]["attempts"][0]["status"], 500);

    let (status, out_of_order) = json_call(
        &app,
        json_request(
            "POST",
            &format!("/webhooks/deliveries/{id}/attempts"),
            json!({ "number": 3, "status": 200 }),
        ),
    )
    .await;
    assert_eq!(status, Status::CONFLICT);
    assert_eq!(
        out_of_order["error"],
        "the webhook delivery attempt is out of order"
    );

    let (status, dead) = json_call(
        &app,
        json_request(
            "POST",
            &format!("/webhooks/deliveries/{id}/attempts"),
            json!({ "number": 2, "status": 503 }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(dead["delivery"]["state"], "dead_letter");

    let (status, replayed) = json_call(
        &app,
        Request::post(format!("/webhooks/deliveries/{id}/replay"))
            .header("accept", "application/json"),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(replayed["delivery"]["state"], "queued");
    assert_eq!(replayed["delivery"]["replayed"], true);
    assert_eq!(
        replayed["delivery"]["attempts"].as_array().unwrap().len(),
        2
    );

    let (status, sink) = json_call(
        &app,
        json_request("POST", "/webhooks/test", json!({ "event": "ping" })),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(sink, json!({ "received": true }));

    let (status, _) = json_call(&app, Request::post("/__conformance/reset")).await;
    assert_eq!(status, Status::OK);
    let (status, endpoints) = json_call(&app, Request::get("/webhooks/endpoints")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(endpoints, json!({ "endpoints": [] }));
    let (status, events) = json_call(&app, Request::get("/webhooks/events")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(events, json!({ "events": [] }));
    let (status, deliveries) = json_call(&app, Request::get("/webhooks/deliveries")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(deliveries, json!({ "deliveries": [] }));
    let (status, guard) = json_call(&app, Request::get("/webhooks/guard")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(
        guard,
        json!({ "guard": { "window_ms": 300000, "capacity": 10000, "len": 0 } })
    );
    let (status, log) = json_call(&app, Request::get("/webhooks/log")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(log, json!({ "log": { "capacity": 10000, "len": 0 } }));
}
