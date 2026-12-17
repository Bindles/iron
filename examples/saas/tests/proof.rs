//! End-to-end proof tests for the SaaS app.
//!
//! Every test drives the real iron pipeline with `SaasApp::call`, mounts the
//! real batteries and uses temporary data directories for the durable queue,
//! scheduler state and job logs.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use iron::prelude::*;
use iron_jobs::{FileAdapter, JobCodec, Queue};
use iron_schedule::{CivilDateTime, Leadership, MissedRun};
use saas::jobs::ProvisionProjectJob;
use saas::SaasApp;
use serde_json::{json, Value};

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> TempDir {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let unique = NEXT_DIR.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "iron-saas-{tag}-{}-{nanos}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        TempDir { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

const ACME: &str = "acme.saas.test";
const GLOBEX: &str = "globex.saas.test";
const CLOSED: &str = "closed.saas.test";
const ALICE_ADMIN: (&str, &str) = ("alice", "admin");
const BOB_MEMBER: (&str, &str) = ("bob", "member");
const CAROL_MEMBER: (&str, &str) = ("carol", "member");
const GINA_ADMIN: (&str, &str) = ("gina", "admin");

fn with_headers(mut request: Request, host: Option<&str>, actor: Option<(&str, &str)>) -> Request {
    if let Some(host) = host {
        request = request.header("host", host);
    }
    if let Some((user, role)) = actor {
        request = request.header("x-user", user).header("x-role", role);
    }
    request
}

fn get(path: &str, host: Option<&str>, actor: Option<(&str, &str)>) -> Request {
    with_headers(Request::get(path), host, actor)
}

fn method(verb: Method, path: &str, host: Option<&str>, actor: Option<(&str, &str)>) -> Request {
    with_headers(Request::with(verb, path), host, actor)
}

fn post_json(path: &str, host: Option<&str>, actor: Option<(&str, &str)>, body: Value) -> Request {
    with_headers(Request::post(path).json(body.to_string()), host, actor)
}

fn patch_json(path: &str, host: &str, actor: (&str, &str), body: Value) -> Request {
    with_headers(
        Request::patch(path).json(body.to_string()),
        Some(host),
        Some(actor),
    )
}

fn put_json(path: &str, host: &str, actor: (&str, &str), body: Value) -> Request {
    with_headers(
        Request::put(path).json(body.to_string()),
        Some(host),
        Some(actor),
    )
}

fn internal_post(path: &str, token: Option<&str>, body: Value) -> Request {
    let mut request = Request::post(path).json(body.to_string());
    if let Some(token) = token {
        request = request.header("x-internal-token", token);
    }
    request
}

fn internal_get(path: &str, token: Option<&str>) -> Request {
    let mut request = Request::get(path);
    if let Some(token) = token {
        request = request.header("x-internal-token", token);
    }
    request
}

fn webhook_post(host: &str, event_id: &str, signature: &str, body: &str) -> Request {
    Request::post("/webhooks/receive")
        .header("host", host)
        .header("x-webhook-event-id", event_id)
        .header("x-webhook-signature", signature)
        .body(body.as_bytes().to_vec())
}

async fn call_json(saas: &SaasApp, request: Request) -> (Status, Value) {
    let response = saas.call(request).await;
    let status = response.status;
    let text = response.body_string();
    let value = if text.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&text).unwrap_or_else(|_| json!({ "raw": text }))
    };
    (status, value)
}

fn epoch_seconds(year: i32, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> i64 {
    CivilDateTime::new(year, month, day, hour, minute, second)
        .unwrap()
        .to_epoch_seconds()
}

#[tokio::test]
async fn tenants_fail_closed_and_context_probe_sees_the_same_store() {
    let dir = TempDir::new("tenants");
    let saas = SaasApp::build(dir.path()).unwrap();

    let (status, _) = call_json(&saas, get("/projects", None, Some(ALICE_ADMIN))).await;
    assert_eq!(status, Status::NOT_FOUND, "missing host has no tenant");
    let (status, _) = call_json(
        &saas,
        get("/projects", Some("saas.test"), Some(ALICE_ADMIN)),
    )
    .await;
    assert_eq!(status, Status::NOT_FOUND, "base domain has no tenant");
    let (status, _) = call_json(
        &saas,
        get("/projects", Some("unknown.saas.test"), Some(ALICE_ADMIN)),
    )
    .await;
    assert_eq!(status, Status::NOT_FOUND);
    let (status, body) = call_json(&saas, get("/projects", Some(CLOSED), Some(ALICE_ADMIN))).await;
    assert_eq!(status, Status::FORBIDDEN);
    assert!(body["error"].as_str().unwrap().contains("disabled"));

    let (status, _) = call_json(&saas, get("/projects", Some(ACME), None)).await;
    assert_eq!(status, Status::UNAUTHORIZED);
    let (status, body) = call_json(&saas, get("/projects", Some(ACME), Some(ALICE_ADMIN))).await;
    assert_eq!(status, Status::OK);
    assert_eq!(body["tenant"], "acme");
    assert_eq!(body["projects"].as_array().unwrap().len(), 0);

    // The iron controller uses Context::require_tenant() and must resolve the
    // same tenant store and resolver as the mounted proof routes.
    let (status, body) = call_json(&saas, get("/tenant/probe", Some(ACME), None)).await;
    assert_eq!(status, Status::OK);
    assert_eq!(body["tenant"], "acme");
    assert_eq!(body["name"], "Acme Inc");
    let (status, _) = call_json(&saas, get("/tenant/probe", None, None)).await;
    assert_eq!(status, Status::NOT_FOUND);
    let (status, _) = call_json(&saas, get("/tenant/probe", Some(CLOSED), None)).await;
    assert_eq!(status, Status::FORBIDDEN);

    let (status, body) = call_json(&saas, get("/health", None, None)).await;
    assert_eq!(status, Status::OK);
    assert_eq!(body["status"], "ok");
    assert!(body["tenants"]
        .as_array()
        .unwrap()
        .iter()
        .any(|tenant| tenant == "acme"));
}

#[tokio::test]
async fn policy_allows_members_their_own_projects_and_admins_more() {
    let dir = TempDir::new("policy");
    let saas = SaasApp::build(dir.path()).unwrap();

    // A member creates a project; the policy allows Create and the queue gets
    // one provisioning job.
    let (status, body) = call_json(
        &saas,
        post_json(
            "/projects",
            Some(ACME),
            Some(BOB_MEMBER),
            json!({"name": "Apollo"}),
        ),
    )
    .await;
    assert_eq!(status, Status::CREATED, "{body}");
    let bob_project = body["project"]["id"].as_i64().unwrap();
    assert_eq!(body["project"]["owner"], "bob");
    assert_eq!(body["project"]["tenant"], "acme");
    assert_eq!(body["project"]["status"], "provisioning");
    assert_eq!(saas.state().queue_len("default"), 1);

    let (status, body) = call_json(
        &saas,
        post_json(
            "/projects",
            Some(ACME),
            Some(ALICE_ADMIN),
            json!({"name": "Voyager"}),
        ),
    )
    .await;
    assert_eq!(status, Status::CREATED, "{body}");
    let alice_project = body["project"]["id"].as_i64().unwrap();

    // A different member sees the tenant's projects and can view them, but
    // cannot update another owner's project or destroy any project.
    let (status, body) = call_json(&saas, get("/projects", Some(ACME), Some(CAROL_MEMBER))).await;
    assert_eq!(status, Status::OK);
    assert_eq!(body["projects"].as_array().unwrap().len(), 2);
    let (status, _) = call_json(
        &saas,
        get(
            &format!("/projects/{bob_project}"),
            Some(ACME),
            Some(CAROL_MEMBER),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);

    let (status, body) = call_json(
        &saas,
        patch_json(
            &format!("/projects/{bob_project}"),
            ACME,
            CAROL_MEMBER,
            json!({"name": "Stolen"}),
        ),
    )
    .await;
    assert_eq!(status, Status::FORBIDDEN);
    assert!(body["error"].as_str().unwrap().contains("not authorized"));

    let (status, body) = call_json(
        &saas,
        patch_json(
            &format!("/projects/{bob_project}"),
            ACME,
            BOB_MEMBER,
            json!({"name": "Apollo II"}),
        ),
    )
    .await;
    assert_eq!(status, Status::OK, "{body}");
    assert_eq!(body["project"]["name"], "Apollo II");

    let (status, _) = call_json(
        &saas,
        patch_json(
            &format!("/projects/{alice_project}"),
            ACME,
            BOB_MEMBER,
            json!({"name": "No"}),
        ),
    )
    .await;
    assert_eq!(
        status,
        Status::FORBIDDEN,
        "a member cannot edit an admin's project"
    );

    let (status, _) = call_json(
        &saas,
        method(
            Method::Delete,
            &format!("/projects/{bob_project}"),
            Some(ACME),
            Some(BOB_MEMBER),
        ),
    )
    .await;
    assert_eq!(
        status,
        Status::FORBIDDEN,
        "a member cannot destroy a project"
    );

    // Admins can destroy. Tenant isolation returns 404 before policy, so a
    // globex admin cannot see or change acme's rows.
    let (status, _) = call_json(
        &saas,
        method(
            Method::Delete,
            &format!("/projects/{bob_project}"),
            Some(ACME),
            Some(ALICE_ADMIN),
        ),
    )
    .await;
    assert_eq!(status, Status::NO_CONTENT);
    let (status, _) = call_json(
        &saas,
        get(
            &format!("/projects/{bob_project}"),
            Some(ACME),
            Some(ALICE_ADMIN),
        ),
    )
    .await;
    assert_eq!(status, Status::NOT_FOUND);

    let (status, body) = call_json(&saas, get("/projects", Some(GLOBEX), Some(GINA_ADMIN))).await;
    assert_eq!(status, Status::OK);
    assert_eq!(body["projects"].as_array().unwrap().len(), 0);
    let (status, _) = call_json(
        &saas,
        get(
            &format!("/projects/{alice_project}"),
            Some(GLOBEX),
            Some(GINA_ADMIN),
        ),
    )
    .await;
    assert_eq!(status, Status::NOT_FOUND);
    let (status, _) = call_json(
        &saas,
        patch_json(
            &format!("/projects/{alice_project}"),
            GLOBEX,
            GINA_ADMIN,
            json!({"name": "Leaked"}),
        ),
    )
    .await;
    assert_eq!(status, Status::NOT_FOUND);
    let (status, _) = call_json(
        &saas,
        method(
            Method::Delete,
            &format!("/projects/{alice_project}"),
            Some(GLOBEX),
            Some(GINA_ADMIN),
        ),
    )
    .await;
    assert_eq!(status, Status::NOT_FOUND);

    // Malformed identities, inputs and ids are rejected without panics.
    let (status, _) = call_json(
        &saas,
        post_json(
            "/projects",
            Some(ACME),
            Some(("bob", "owner")),
            json!({"name": "X"}),
        ),
    )
    .await;
    assert_eq!(status, Status::BAD_REQUEST);
    let (status, _) = call_json(
        &saas,
        post_json(
            "/projects",
            Some(ACME),
            Some(BOB_MEMBER),
            json!({"name": "  "}),
        ),
    )
    .await;
    assert_eq!(status, Status::BAD_REQUEST);
    let (status, _) = call_json(
        &saas,
        post_json(
            "/projects",
            Some(ACME),
            Some(BOB_MEMBER),
            json!({"name": "X", "tenant": "globex"}),
        ),
    )
    .await;
    assert_eq!(status, Status::BAD_REQUEST);
    let (status, _) = call_json(
        &saas,
        with_headers(
            Request::post("/projects").body(b"not json".to_vec()),
            Some(ACME),
            Some(BOB_MEMBER),
        ),
    )
    .await;
    assert_eq!(status, Status::BAD_REQUEST);
    let (status, _) = call_json(
        &saas,
        get("/projects/not-a-number", Some(ACME), Some(ALICE_ADMIN)),
    )
    .await;
    assert_eq!(status, Status::BAD_REQUEST);
    let (status, _) = call_json(&saas, get("/projects/999", Some(ACME), Some(ALICE_ADMIN))).await;
    assert_eq!(status, Status::NOT_FOUND);
}

#[tokio::test]
async fn a_queued_job_survives_a_restart_and_failures_are_observable() {
    let dir = TempDir::new("jobs");
    let project_id;
    {
        let saas = SaasApp::build(dir.path()).unwrap();
        let (status, body) = call_json(
            &saas,
            post_json(
                "/projects",
                Some(ACME),
                Some(ALICE_ADMIN),
                json!({"name": "Apollo"}),
            ),
        )
        .await;
        assert_eq!(status, Status::CREATED, "{body}");
        project_id = body["project"]["id"].as_i64().unwrap();
        assert_eq!(saas.state().queue_len("default"), 1);
        assert!(
            dir.path().join("jobs.json").exists(),
            "the queue was written to disk"
        );
        // Dropping the app closes the first process's queue and scheduler.
    }

    let saas = SaasApp::build(dir.path()).unwrap();
    assert_eq!(
        saas.state().queue_len("default"),
        1,
        "the queued job survived the reopen"
    );
    let token = saas.state().internal_token().to_string();
    assert!(!token.trim().is_empty());
    if std::env::var("SAAS_INTERNAL_TOKEN").map_or(true, |value| value.trim().is_empty()) {
        assert_ne!(token, "saas-proof-internal");
    }

    // Internal worker routes reject missing or wrong tokens.
    let (status, _) = call_json(
        &saas,
        internal_post("/internal/jobs/drain", None, json!({})),
    )
    .await;
    assert_eq!(status, Status::UNAUTHORIZED);
    let (status, _) = call_json(
        &saas,
        internal_post("/internal/jobs/drain", Some("wrong"), json!({})),
    )
    .await;
    assert_eq!(status, Status::UNAUTHORIZED);

    let (status, report) = call_json(
        &saas,
        internal_post("/internal/jobs/drain", Some(&token), json!({})),
    )
    .await;
    assert_eq!(status, Status::OK, "{report}");
    assert_eq!(report["performed"], 1);
    assert_eq!(report["succeeded"], 1);
    assert_eq!(report["failed"], 0);
    assert_eq!(report["outcomes"][0]["queue"], "default");
    assert_eq!(report["outcomes"][0]["success"], true);
    assert_eq!(saas.state().queue_len("default"), 0);

    let runs = saas.state().job_runs().unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0]["kind"], "provision_project");
    assert_eq!(runs[0]["tenant"], "acme");
    assert_eq!(runs[0]["project_id"], project_id);
    assert_eq!(runs[0]["name"], "Apollo");

    let (status, body) = call_json(&saas, internal_get("/internal/job-runs", Some(&token))).await;
    assert_eq!(status, Status::OK);
    assert_eq!(body["runs"].as_array().unwrap().len(), 1);
    let (status, _) = call_json(&saas, internal_get("/internal/job-runs", None)).await;
    assert_eq!(status, Status::UNAUTHORIZED);

    // A failing durable job is retried up to its attempt limit and reported
    // with its final error instead of disappearing.
    let directory_log = dir.path().join("a-directory-not-a-file");
    fs::create_dir_all(&directory_log).unwrap();
    let adapter = FileAdapter::open(dir.path().join("failing-jobs.json")).unwrap();
    adapter.register::<ProvisionProjectJob>();
    let queue = Queue::new(adapter);
    let job = ProvisionProjectJob {
        tenant: "acme".to_string(),
        project_id: 99,
        name: "Broken".to_string(),
        log_path: directory_log.display().to_string(),
    };
    // Ensure the payload round-trips through the codec before enqueueing.
    assert_eq!(ProvisionProjectJob::kind(), "provision_project");
    assert_eq!(
        ProvisionProjectJob::decode(&job.encode())
            .unwrap()
            .project_id,
        99
    );
    queue.enqueue_serialized(job).unwrap();
    let outcome = queue.perform_one("default").await.unwrap();
    assert!(outcome.is_failure());
    assert_eq!(outcome.attempts(), 2, "max_attempts is 2");
    assert!(outcome.error().is_some());
    assert!(queue.is_empty("default"));
}

#[tokio::test]
async fn missed_schedule_runs_are_explicit_and_cursors_survive_a_restart() {
    let dir = TempDir::new("schedule");
    let t0 = epoch_seconds(2026, 1, 1, 12, 34, 0);
    let t1 = epoch_seconds(2026, 1, 3, 3, 15, 0);
    {
        let saas = SaasApp::build(dir.path()).unwrap();
        let first = saas.state().tick_schedules(t0).unwrap();
        assert!(first.is_empty(), "the first tick seeds without backlog");
        assert!(dir.path().join("schedule.json").exists());
    }

    let saas = SaasApp::build(dir.path()).unwrap();
    assert_eq!(saas.state().queue_len("maintenance"), 0);
    let report = saas.state().tick_schedules(t1).unwrap();
    assert!(matches!(report.leadership, Some(Leadership::Leader { .. })));
    assert_eq!(report.now, t1);

    let cleanup = report
        .jobs
        .iter()
        .find(|job| job.job == "cleanup:acme")
        .expect("cleanup:acme is due");
    assert_eq!(cleanup.policy, MissedRun::RunOnce);
    assert_eq!(cleanup.due.len(), 2, "two daily cleanups were missed");
    assert_eq!(cleanup.coalesced.len(), 1);
    assert_eq!(cleanup.coalesced, vec![epoch_seconds(2026, 1, 2, 2, 0, 0)]);
    assert_eq!(cleanup.runs.len(), 1);
    assert_eq!(
        cleanup.runs[0].scheduled_for,
        epoch_seconds(2026, 1, 3, 2, 0, 0)
    );
    assert!(cleanup.runs[0].is_success());
    assert!(cleanup.skipped.is_empty());

    let audit = report
        .jobs
        .iter()
        .find(|job| job.job == "audit:acme")
        .expect("audit:acme is due");
    assert_eq!(audit.policy, MissedRun::Skip);
    assert!(!audit.due.is_empty());
    assert_eq!(audit.skipped, audit.due);
    assert!(audit.runs.is_empty(), "skip queues no hook run");

    assert_eq!(
        saas.state().queue_len("maintenance"),
        2,
        "cleanup runs for acme and globex were queued"
    );
    let drain = saas.state().drain_jobs().await;
    assert_eq!(drain.performed, 2);
    assert_eq!(drain.succeeded, 2);

    let runs = saas.state().schedule_runs().unwrap();
    assert_eq!(runs.len(), 2);
    let acme_run = runs
        .iter()
        .find(|run| run["job"] == "cleanup:acme")
        .expect("acme cleanup ran");
    assert_eq!(acme_run["tenant"], "acme");
    assert_eq!(
        acme_run["scheduled_for"],
        epoch_seconds(2026, 1, 3, 2, 0, 0)
    );
    assert_eq!(acme_run["ran_at"], t1);
    assert_eq!(
        acme_run["coalesced"],
        json!([epoch_seconds(2026, 1, 2, 2, 0, 0)])
    );
    assert!(runs.iter().all(|run| run["job"] != "audit:acme"));
    assert!(runs.iter().any(|run| run["job"] == "cleanup:globex"));

    // A second tick at the same instant does not replay handled occurrences.
    let again = saas.state().tick_schedules(t1).unwrap();
    assert!(again.is_empty());
    assert_eq!(saas.state().queue_len("maintenance"), 0);
}

#[tokio::test]
async fn webhooks_sign_verify_reject_replays_and_isolate_tenants() {
    let dir = TempDir::new("webhooks");
    let saas = SaasApp::build(dir.path()).unwrap();
    let now_ms = 1_767_225_600_000_u64;
    saas.state().set_clock_ms(now_ms);

    // Only an admin can register an endpoint.
    let (status, _) = call_json(
        &saas,
        put_json(
            "/webhooks/endpoint",
            ACME,
            BOB_MEMBER,
            json!({"url": "https://acme.example.test/hook", "secret": "whsec_acme_1234567890"}),
        ),
    )
    .await;
    assert_eq!(status, Status::FORBIDDEN);
    let (status, _) = call_json(
        &saas,
        put_json(
            "/webhooks/endpoint",
            ACME,
            ALICE_ADMIN,
            json!({"url": "not-a-url", "secret": "whsec_acme_1234567890"}),
        ),
    )
    .await;
    assert_eq!(status, Status::BAD_REQUEST);
    let (status, _) = call_json(
        &saas,
        put_json(
            "/webhooks/endpoint",
            ACME,
            ALICE_ADMIN,
            json!({"url": "https://acme.example.test/hook", "secret": ""}),
        ),
    )
    .await;
    assert_eq!(status, Status::BAD_REQUEST);

    let (status, body) = call_json(
        &saas,
        put_json(
            "/webhooks/endpoint",
            ACME,
            ALICE_ADMIN,
            json!({"url": "https://acme.example.test/hook", "secret": "whsec_acme_1234567890"}),
        ),
    )
    .await;
    assert_eq!(status, Status::OK, "{body}");
    assert_eq!(body["endpoint"]["id"], "ep_acme");
    assert_eq!(body["endpoint"]["url"], "https://acme.example.test/hook");

    let (status, body) = call_json(
        &saas,
        put_json(
            "/webhooks/endpoint",
            GLOBEX,
            GINA_ADMIN,
            json!({"url": "https://globex.example.test/hook", "secret": "whsec_globex_0987654321"}),
        ),
    )
    .await;
    assert_eq!(status, Status::OK, "{body}");
    assert_eq!(body["endpoint"]["id"], "ep_globex");

    // Creating an acme project signs and queues one project.created delivery.
    let (status, body) = call_json(
        &saas,
        post_json(
            "/projects",
            Some(ACME),
            Some(ALICE_ADMIN),
            json!({"name": "Apollo"}),
        ),
    )
    .await;
    assert_eq!(status, Status::CREATED, "{body}");
    let project_id = body["project"]["id"].as_i64().unwrap();

    let (status, body) = call_json(
        &saas,
        get("/webhooks/deliveries", Some(ACME), Some(ALICE_ADMIN)),
    )
    .await;
    assert_eq!(status, Status::OK, "{body}");
    let deliveries = body["deliveries"].as_array().unwrap();
    assert_eq!(deliveries.len(), 1);
    let delivery = &deliveries[0];
    assert_eq!(delivery["state"], "queued");
    assert_eq!(delivery["endpoint_id"], "ep_acme");
    assert_eq!(delivery["event_id"], "evt_1");
    let delivery_id = delivery["id"].as_str().unwrap().to_string();

    let (status, body) = call_json(
        &saas,
        get("/webhooks/deliveries", Some(GLOBEX), Some(GINA_ADMIN)),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(body["deliveries"].as_array().unwrap().len(), 0);

    let (status, body) = call_json(
        &saas,
        get("/webhooks/events/latest", Some(ACME), Some(ALICE_ADMIN)),
    )
    .await;
    assert_eq!(status, Status::OK, "{body}");
    let signed = &body["event"];
    assert_eq!(signed["event_id"], "evt_1");
    assert_eq!(signed["topic"], "project.created");
    assert_eq!(signed["created_at_ms"], now_ms);
    let signed_body = signed["body"].as_str().unwrap().to_string();
    let signed_header = signed["header"].as_str().unwrap().to_string();
    let signed_payload: Value = serde_json::from_str(&signed_body).unwrap();
    assert_eq!(signed_payload["tenant"], "acme");
    assert_eq!(signed_payload["data"]["id"], project_id);

    // Valid signature is accepted once; a replay is rejected.
    let (status, body) = call_json(
        &saas,
        webhook_post(ACME, "evt_1", &signed_header, &signed_body),
    )
    .await;
    assert_eq!(status, Status::OK, "{body}");
    assert_eq!(body["accepted"], true);
    assert_eq!(body["tenant"], "acme");
    assert_eq!(body["topic"], "project.created");
    let (status, body) = call_json(
        &saas,
        webhook_post(ACME, "evt_1", &signed_header, &signed_body),
    )
    .await;
    assert_eq!(status, Status::CONFLICT);
    assert!(body["error"].as_str().unwrap().contains("already received"));

    // A tampered body with the original signature fails authentication.
    let tampered = signed_body.replace("Apollo", "Tampered");
    let (status, body) = call_json(
        &saas,
        webhook_post(ACME, "evt_1", &signed_header, &tampered),
    )
    .await;
    assert_eq!(status, Status::UNAUTHORIZED);
    assert!(body["error"].as_str().unwrap().contains("signature"));

    // The acme signature is not valid for globex's endpoint secret.
    let (status, _) = call_json(
        &saas,
        webhook_post(GLOBEX, "evt_1", &signed_header, &signed_body),
    )
    .await;
    assert_eq!(status, Status::UNAUTHORIZED);

    // Missing headers and payload mismatch are rejected.
    let (status, _) = call_json(
        &saas,
        Request::post("/webhooks/receive")
            .header("host", ACME)
            .body(signed_body.as_bytes().to_vec()),
    )
    .await;
    assert_eq!(status, Status::BAD_REQUEST);

    // Deliveries carry tenant-scoped retry state. A 5xx schedules a retry.
    let (status, body) = call_json(
        &saas,
        post_json(
            &format!("/webhooks/deliveries/{delivery_id}/attempt"),
            Some(ACME),
            Some(ALICE_ADMIN),
            json!({"status": 500}),
        ),
    )
    .await;
    assert_eq!(status, Status::OK, "{body}");
    let failed = &body["delivery"];
    assert_eq!(failed["state"], "failed");
    assert_eq!(failed["attempts"].as_array().unwrap().len(), 1);
    assert_eq!(failed["next_attempt_at_ms"], now_ms + 1_000);

    // Another tenant cannot touch acme's delivery.
    let (status, _) = call_json(
        &saas,
        post_json(
            &format!("/webhooks/deliveries/{delivery_id}/attempt"),
            Some(GLOBEX),
            Some(GINA_ADMIN),
            json!({"status": 200}),
        ),
    )
    .await;
    assert_eq!(status, Status::NOT_FOUND);

    let (status, body) = call_json(
        &saas,
        post_json(
            &format!("/webhooks/deliveries/{delivery_id}/attempt"),
            Some(ACME),
            Some(ALICE_ADMIN),
            json!({"status": 200}),
        ),
    )
    .await;
    assert_eq!(status, Status::OK, "{body}");
    assert_eq!(body["delivery"]["state"], "delivered");
    assert_eq!(body["delivery"]["attempts"].as_array().unwrap().len(), 2);
    assert!(body["delivery"]["next_attempt_at_ms"].is_null());

    // A terminal delivery refuses further attempts (409).
    let (status, _) = call_json(
        &saas,
        post_json(
            &format!("/webhooks/deliveries/{delivery_id}/attempt"),
            Some(ACME),
            Some(ALICE_ADMIN),
            json!({"status": 200}),
        ),
    )
    .await;
    assert_eq!(status, Status::CONFLICT);

    // Three failures exhaust the retry policy and dead-letter a delivery.
    let (status, body) = call_json(
        &saas,
        post_json(
            "/projects",
            Some(ACME),
            Some(ALICE_ADMIN),
            json!({"name": "Dead Letter"}),
        ),
    )
    .await;
    assert_eq!(status, Status::CREATED, "{body}");
    let (_, body) = call_json(
        &saas,
        get("/webhooks/deliveries", Some(ACME), Some(ALICE_ADMIN)),
    )
    .await;
    let second = body["deliveries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|delivery| delivery["event_id"] == "evt_2")
        .expect("second event delivery");
    let second_id = second["id"].as_str().unwrap().to_string();
    let mut dead = Value::Null;
    for attempt in 0..3 {
        let (status, body) = call_json(
            &saas,
            post_json(
                &format!("/webhooks/deliveries/{second_id}/attempt"),
                Some(ACME),
                Some(ALICE_ADMIN),
                json!({"status": 502, "now_ms": now_ms + (attempt + 1) * 1_000}),
            ),
        )
        .await;
        assert_eq!(status, Status::OK, "{body}");
        dead = body["delivery"].clone();
    }
    assert_eq!(dead["state"], "dead_letter");
    assert_eq!(dead["attempts"].as_array().unwrap().len(), 3);
    assert!(dead["next_attempt_at_ms"].is_null());

    // No endpoint registered on a tenant returns 404 for inbound webhooks.
    let (status, _) = call_json(
        &saas,
        get("/webhooks/events/latest", Some(GLOBEX), Some(GINA_ADMIN)),
    )
    .await;
    assert_eq!(status, Status::NOT_FOUND);
    let (status, _) = call_json(
        &saas,
        get("/webhooks/deliveries", Some(CLOSED), Some(ALICE_ADMIN)),
    )
    .await;
    assert_eq!(status, Status::FORBIDDEN);
}

#[tokio::test]
async fn one_tenant_scenario_ties_all_five_batteries_together() {
    let dir = TempDir::new("end-to-end");
    let saas = SaasApp::build(dir.path()).unwrap();
    let token = saas.state().internal_token().to_string();
    let now_ms = 1_767_225_600_000_u64;
    saas.state().set_clock_ms(now_ms);
    let seed_time = epoch_seconds(2026, 1, 1, 12, 34, 0);
    let missed_time = epoch_seconds(2026, 1, 3, 3, 15, 0);

    // 1. Tenancy: closed tenant fails closed; acme admin registers a webhook.
    let (status, _) = call_json(&saas, get("/projects", Some(CLOSED), Some(ALICE_ADMIN))).await;
    assert_eq!(status, Status::FORBIDDEN);
    let (status, _) = call_json(
        &saas,
        put_json(
            "/webhooks/endpoint",
            ACME,
            ALICE_ADMIN,
            json!({"url": "https://acme.example.test/hooks/saas", "secret": "whsec_e2e_1234567890"}),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);

    // 2. Policy + jobs: member bob creates a project; carol is denied; admin
    //    sees it; the provisioning job waits in the durable queue.
    let (status, body) = call_json(
        &saas,
        post_json(
            "/projects",
            Some(ACME),
            Some(BOB_MEMBER),
            json!({"name": "Apollo"}),
        ),
    )
    .await;
    assert_eq!(status, Status::CREATED, "{body}");
    let project_id = body["project"]["id"].as_i64().unwrap();
    assert_eq!(saas.state().queue_len("default"), 1);
    let (status, _) = call_json(
        &saas,
        patch_json(
            &format!("/projects/{project_id}"),
            ACME,
            CAROL_MEMBER,
            json!({"name": "Not Bob"}),
        ),
    )
    .await;
    assert_eq!(status, Status::FORBIDDEN);
    let (status, _) = call_json(
        &saas,
        post_json(
            "/projects",
            Some(GLOBEX),
            Some(GINA_ADMIN),
            json!({"name": "Other"}),
        ),
    )
    .await;
    assert_eq!(status, Status::CREATED);
    let (status, _) = call_json(
        &saas,
        get(
            &format!("/projects/{project_id}"),
            Some(GLOBEX),
            Some(GINA_ADMIN),
        ),
    )
    .await;
    assert_eq!(
        status,
        Status::NOT_FOUND,
        "tenant B cannot read tenant A's row"
    );

    // 3. Webhooks: the create event is signed; the receiver accepts it once.
    let (status, body) = call_json(
        &saas,
        get("/webhooks/events/latest", Some(ACME), Some(ALICE_ADMIN)),
    )
    .await;
    assert_eq!(status, Status::OK, "{body}");
    let event = &body["event"];
    let event_id = event["event_id"].as_str().unwrap().to_string();
    let event_body = event["body"].as_str().unwrap().to_string();
    let event_header = event["header"].as_str().unwrap().to_string();
    let (status, body) = call_json(
        &saas,
        webhook_post(ACME, &event_id, &event_header, &event_body),
    )
    .await;
    assert_eq!(status, Status::OK, "{body}");
    assert_eq!(body["topic"], "project.created");
    let (status, _) = call_json(
        &saas,
        webhook_post(ACME, &event_id, &event_header, &event_body),
    )
    .await;
    assert_eq!(status, Status::CONFLICT);

    // 4. Jobs: the internal worker drains the durable queue and logs the work.
    let (status, report) = call_json(
        &saas,
        internal_post("/internal/jobs/drain", Some(&token), json!({})),
    )
    .await;
    assert_eq!(status, Status::OK, "{report}");
    assert!(report["performed"].as_u64().unwrap() >= 1);
    assert_eq!(report["failed"], 0);
    let runs = saas.state().job_runs().unwrap();
    assert!(runs
        .iter()
        .any(|run| run["project_id"] == project_id && run["tenant"] == "acme"));

    // 5. Schedule: seed, then a late internal tick reports the missed cleanup
    //    explicitly, queues it, and the worker logs the occurrence.
    let (status, first) = call_json(
        &saas,
        internal_post(
            "/internal/schedule/tick",
            Some(&token),
            json!({"now": seed_time}),
        ),
    )
    .await;
    assert_eq!(status, Status::OK, "{first}");
    assert_eq!(first["jobs"].as_array().unwrap().len(), 0);
    let (status, late) = call_json(
        &saas,
        internal_post(
            "/internal/schedule/tick",
            Some(&token),
            json!({"now": missed_time}),
        ),
    )
    .await;
    assert_eq!(status, Status::OK, "{late}");
    let cleanup = late["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|job| job["job"] == "cleanup:acme")
        .expect("cleanup:acme report");
    assert_eq!(cleanup["policy"], "run_once");
    assert_eq!(cleanup["due"].as_array().unwrap().len(), 2);
    assert_eq!(cleanup["coalesced"].as_array().unwrap().len(), 1);
    assert_eq!(cleanup["runs"].as_array().unwrap().len(), 1);
    let (status, _) = call_json(
        &saas,
        internal_post("/internal/schedule/tick", None, json!({"now": missed_time})),
    )
    .await;
    assert_eq!(status, Status::UNAUTHORIZED);
    let (status, drain) = call_json(
        &saas,
        internal_post("/internal/jobs/drain", Some(&token), json!({})),
    )
    .await;
    assert_eq!(status, Status::OK, "{drain}");
    assert!(drain["outcomes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|outcome| { outcome["queue"] == "maintenance" && outcome["success"] == true }));
    let schedule_runs = saas.state().schedule_runs().unwrap();
    assert!(schedule_runs.iter().any(|run| {
        run["job"] == "cleanup:acme" && run["scheduled_for"] == epoch_seconds(2026, 1, 3, 2, 0, 0)
    }));
    let (status, body) =
        call_json(&saas, internal_get("/internal/schedule-runs", Some(&token))).await;
    assert_eq!(status, Status::OK);
    assert!(!body["runs"].as_array().unwrap().is_empty());
    let (status, _) = call_json(&saas, internal_get("/internal/schedule-runs", None)).await;
    assert_eq!(status, Status::UNAUTHORIZED);
}
