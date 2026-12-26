//! Jobs and scheduler adapter behavior tests: queue, reopen, next, tick and reset.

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
        "DELETE" => Request::delete(path),
        _ => Request::get(path),
    };
    request
        .header("content-type", "application/json")
        .header("accept", "application/json")
        .body(value.to_string())
}

#[tokio::test]
async fn jobs_adapter_queues_runs_schedules_and_resets() {
    let app = build_app(true).unwrap();

    let (status, empty) = json_call(&app, Request::get("/jobs/queue")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(empty, json!({ "jobs": [] }));

    let (status, created) = json_call(
        &app,
        json_request("POST", "/jobs/queue/enqueue", json!({ "kind": "work" })),
    )
    .await;
    assert_eq!(status, Status::CREATED);
    assert_eq!(
        created,
        json!({
            "job": {
                "id": 1,
                "queue": "default",
                "kind": "work",
                "payload": {
                    "fail_times": 0,
                    "max_attempts": 1,
                    "discard": false,
                    "message": "job failed"
                },
                "attempts": 0
            }
        })
    );

    let (status, created) = json_call(
        &app,
        json_request(
            "POST",
            "/jobs/queue/enqueue",
            json!({ "kind": "echo", "payload": { "hello": "world" } }),
        ),
    )
    .await;
    assert_eq!(status, Status::CREATED);
    assert_eq!(created["job"]["id"], 2);

    let (status, invalid) = json_call(
        &app,
        json_request(
            "POST",
            "/jobs/queue/enqueue",
            json!({ "kind": "work", "payload": { "discard": "yes" } }),
        ),
    )
    .await;
    assert_eq!(status, Status::BAD_REQUEST);
    assert_eq!(invalid["error"], "`discard` must be a boolean");

    let (status, first_run) = json_call(
        &app,
        json_request("POST", "/jobs/queue/run", json!({ "limit": 1 })),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(
        first_run,
        json!({
            "outcomes": [
                { "status": "succeeded", "queue": "default", "attempts": 1, "error": null }
            ],
            "remaining": 1
        })
    );

    let (status, reopened) =
        json_call(&app, json_request("POST", "/jobs/queue/reopen", json!({}))).await;
    assert_eq!(status, Status::OK);
    assert_eq!(reopened, json!({ "reopened": true }));

    let (status, pending) = json_call(&app, Request::get("/jobs/queue")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(pending["jobs"][0]["id"], 2);
    assert_eq!(pending["jobs"][0]["kind"], "echo");

    let (status, rest) = json_call(&app, json_request("POST", "/jobs/queue/run", json!({}))).await;
    assert_eq!(status, Status::OK);
    assert_eq!(rest["remaining"], 0);
    assert_eq!(rest["outcomes"][0]["queue"], "default");

    let (status, next) = json_call(
        &app,
        json_request(
            "POST",
            "/scheduler/next",
            json!({ "cron": "0 * * * *", "after": 1_767_225_600, "count": 3 }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(
        next,
        json!({ "occurrences": [1_767_229_200u64, 1_767_232_800u64, 1_767_236_400u64] })
    );

    let (status, added) = json_call(
        &app,
        json_request(
            "POST",
            "/scheduler/jobs",
            json!({
                "name": "hourly",
                "cron": "0 * * * *",
                "missed_run": "skip",
                "hook": "queue"
            }),
        ),
    )
    .await;
    assert_eq!(status, Status::CREATED);
    assert_eq!(added["job"]["name"], "hourly");
    assert_eq!(
        added["job"]["timezone"],
        json!({ "name": "UTC", "standard_offset_seconds": 0 })
    );
    assert_eq!(added["job"]["state"], Value::Null);

    let (status, leader) = json_call(
        &app,
        json_request(
            "PUT",
            "/scheduler/leader",
            json!({ "owner": "scheduler", "ttl_seconds": 3600 }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(
        leader,
        json!({ "leader": { "owner": "scheduler", "ttl_seconds": 3600 } })
    );

    let (status, tick) = json_call(
        &app,
        json_request(
            "POST",
            "/scheduler/tick",
            json!({ "now": 1_767_229_200u64 }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(
        tick["leadership"],
        json!({
            "leader": { "owner": "scheduler", "fencing_token": 1, "expires_at": 1_767_232_800u64 }
        })
    );
    assert_eq!(tick["jobs"][0]["job"], "hourly");
    assert_eq!(tick["jobs"][0]["policy"], "skip");
    assert_eq!(tick["jobs"][0]["due"], json!([1_767_229_200u64]));
    assert_eq!(
        tick["jobs"][0]["runs"][0],
        json!({
            "scheduled_for": 1_767_229_200u64,
            "ran_at": 1_767_229_200u64,
            "outcome": "succeeded",
            "error": null
        })
    );
    assert_eq!(tick["jobs"][0]["skipped"], json!([]));
    assert_eq!(tick["jobs"][0]["coalesced"], json!([]));
    assert_eq!(tick["jobs"][0]["next_run"], 1_767_232_800u64);

    let (status, queued) = json_call(&app, Request::get("/jobs/queue")).await;
    assert_eq!(status, Status::OK);
    let scheduled = &queued["jobs"][0];
    assert_eq!(scheduled["kind"], "scheduled");
    assert_eq!(scheduled["payload"]["job"], "hourly");
    assert_eq!(scheduled["payload"]["timezone"], "UTC");
    assert_eq!(scheduled["payload"]["scheduled_for"], 1_767_229_200u64);
    assert_eq!(scheduled["payload"]["coalesced"], json!([]));

    let (status, removed) = json_call(&app, Request::delete("/scheduler/leader")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(removed, json!({ "leader": null }));

    let (status, _) = json_call(
        &app,
        json_request("POST", "/__conformance/reset", json!({})),
    )
    .await;
    assert_eq!(status, Status::OK);
    let (_, empty_queue) = json_call(&app, Request::get("/jobs/queue")).await;
    assert_eq!(empty_queue, json!({ "jobs": [] }));
    let (_, empty_jobs) = json_call(&app, Request::get("/scheduler/jobs")).await;
    assert_eq!(empty_jobs, json!({ "jobs": [] }));
}
