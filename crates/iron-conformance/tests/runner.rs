use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use iron_conformance::{
    hash_cases, load_cases_dir, load_cases_from_values, run_cases_at, Case, CaseStatus, Given,
    Handshake, Host, HostError, LevelFilter, ModelOp, RunOptions, RunResult, SetupError, When,
    EXIT_FAILURE, EXIT_PASS, EXIT_SKIP,
};
use serde_json::{json, Value};

const STARTED: &str = "2026-12-15T12:00:00Z";

#[derive(Default)]
struct FakeHost {
    overrides: BTreeMap<String, Value>,
    wrong_key: Option<String>,
    timeout_keys: BTreeSet<String>,
    error_keys: BTreeSet<String>,
    skip: BTreeMap<String, String>,
    handshake_error: Option<String>,
    reset_error: Option<String>,
    spec_override: Option<u32>,
    fail_on_given: bool,
    log: Vec<String>,
    seen: Vec<When>,
    handshake_count: usize,
    reset_count: usize,
    clock: String,
}

impl FakeHost {
    fn new() -> Self {
        Self::default()
    }

    fn respond(&mut self, method: &str, path: &str, response: Value) {
        self.overrides.insert(http_key(method, path), response);
    }
}

impl Host for FakeHost {
    fn handshake(&mut self) -> Result<Handshake, HostError> {
        self.handshake_count += 1;
        if let Some(message) = &self.handshake_error {
            return Err(HostError::setup(message.clone()));
        }
        let mut handshake = Handshake::new("fake", "9.9.9");
        if let Some(spec) = self.spec_override {
            handshake.fixture_spec = spec;
        }
        Ok(handshake)
    }

    fn reset(&mut self) -> Result<(), HostError> {
        self.reset_count += 1;
        self.log.push("reset".to_string());
        if let Some(message) = &self.reset_error {
            return Err(HostError::setup(message.clone()));
        }
        Ok(())
    }

    fn set_clock(&mut self, at: &str) -> Result<(), HostError> {
        self.clock = at.to_string();
        self.log.push(format!("clock:{at}"));
        Ok(())
    }

    fn advance_clock(&mut self, seconds: u64) -> Result<(), HostError> {
        self.log.push(format!("advance:{seconds}"));
        Ok(())
    }

    fn apply_given(&mut self, given: &Given) -> Result<(), HostError> {
        if self.fail_on_given {
            return Err(HostError::setup("seed rejected"));
        }
        let records = given
            .records
            .iter()
            .map(|(table, rows)| format!("{table}:{}", rows.len()))
            .collect::<Vec<_>>()
            .join(",");
        self.log.push(format!(
            "given:replace={};records={records}",
            given.replace.join(",")
        ));
        Ok(())
    }

    fn execute(&mut self, when: &When) -> Result<Value, HostError> {
        self.seen.push(when.clone());
        let key = request_key(when);
        self.log.push(format!("execute:{key}"));
        if self.timeout_keys.contains(&key) {
            return Err(HostError::timeout(format!("{key} exceeded the step limit")));
        }
        if self.error_keys.contains(&key) {
            return Err(HostError::other(format!("{key} disconnected")));
        }
        if self.wrong_key.as_deref() == Some(key.as_str()) {
            return Ok(json!({
                "status": 500,
                "headers": { "content-type": "application/json" },
                "body": { "text": "{\"error\":\"boom\"}", "json": { "error": "boom" } }
            }));
        }
        if let Some(response) = self.overrides.get(&key) {
            return Ok(response.clone());
        }
        Ok(default_response(when))
    }

    fn skip_reason(&mut self, case: &Case) -> Option<String> {
        self.skip.get(&case.id).cloned()
    }
}

fn http_key(method: &str, path: &str) -> String {
    format!("http {method} {path}")
}

fn model_key(op: ModelOp) -> String {
    format!("model {}", op.as_str())
}

fn request_key(when: &When) -> String {
    match when {
        When::Http(request) => http_key(&request.method, &request.path),
        When::Model(model) => model_key(model.op),
    }
}

fn default_response(when: &When) -> Value {
    match when {
        When::Http(_) => json!({
            "status": 200,
            "headers": { "content-type": "application/json" },
            "body": { "text": "{\"ok\":true}", "json": { "ok": true } }
        }),
        When::Model(_) => json!({
            "rows": [],
            "row": null,
            "count": 0,
            "errors": {},
            "mail": [],
            "jobs": { "enqueued": [], "performed": [] },
            "trace": [],
            "cookies": {}
        }),
    }
}

fn feature_of(id: &str) -> String {
    id.rsplit_once('.')
        .map(|(feature, _)| feature.to_string())
        .unwrap_or_else(|| id.to_string())
}

fn http_case(id: &str, method: &str, path: &str, then: Value) -> Value {
    json!({
        "schema": 1,
        "id": id,
        "feature": feature_of(id),
        "level": "core",
        "steps": [{
            "when": { "kind": "http", "method": method, "path": path },
            "then": then
        }]
    })
}

fn model_case(id: &str, when: Value, then: Value) -> Value {
    json!({
        "schema": 1,
        "id": id,
        "feature": feature_of(id),
        "level": "core",
        "steps": [{ "when": when, "then": then }]
    })
}

fn with_level(mut case: Value, level: &str) -> Value {
    case["level"] = json!(level);
    case
}

fn cases_from(values: Vec<Value>) -> Vec<Case> {
    load_cases_from_values(values).expect("test cases should validate")
}

fn run(host: &mut FakeHost, cases: &[Case], options: &RunOptions) -> RunResult {
    run_cases_at(host, cases, options, STARTED).expect("run should not fail setup")
}

fn token_response() -> Value {
    json!({
        "status": 200,
        "headers": { "content-type": "application/json" },
        "body": {
            "text": "{\"token\":\"abc123\"}",
            "json": { "token": "abc123" }
        }
    })
}

fn passing_cases() -> Vec<Value> {
    vec![
        json!({
            "schema": 1,
            "id": "http.flow.captures_token",
            "feature": "http.flow",
            "level": "core",
            "steps": [
                {
                    "when": { "kind": "http", "method": "GET", "path": "/token" },
                    "then": {
                        "status": 200,
                        "headers": { "content-type": "application/json" },
                        "body": { "json": { "token": "$not_null" }, "contains": "token" }
                    },
                    "capture": {
                        "token": { "from": "body.json.token", "match": "([a-z0-9]+)" }
                    }
                },
                {
                    "when": {
                        "kind": "http",
                        "method": "POST",
                        "path": "/use/${token}",
                        "headers": { "X-Token": "${token}" },
                        "form": { "token": "${token}" },
                        "json": { "nested": ["${token}"] },
                        "body": "raw ${token}"
                    },
                    "then": { "status": 204 }
                }
            ]
        }),
        http_case(
            "http.matchers.subset_and_matchers",
            "GET",
            "/ok",
            json!({
                "status": 200,
                "headers": { "Content-Type": "application/json" },
                "body": { "json": { "ok": "$not_null" }, "not_contains": ["error"] }
            }),
        ),
        http_case(
            "http.body.html_normalizes",
            "GET",
            "/html",
            json!({
                "status": 200,
                "body": { "html": "<body>Hello world</body>" }
            }),
        ),
        model_case(
            "model.rows.ordered_with_order",
            json!({
                "kind": "model", "op": "all", "model": "Post", "order": "id"
            }),
            json!({
                "rows": [
                    { "id": 1, "name": "Ada" },
                    { "id": 2, "name": "Grace" }
                ]
            }),
        ),
        model_case(
            "model.rows.unordered_without_order",
            json!({ "kind": "model", "op": "all", "model": "Post" }),
            json!({
                "rows": [
                    { "id": 2, "name": "Grace" },
                    { "id": 1, "name": "Ada" }
                ]
            }),
        ),
        model_case(
            "model.find.returns_row",
            json!({ "kind": "model", "op": "find", "model": "Post", "id": 1 }),
            json!({ "row": { "id": 7, "name": "$any" } }),
        ),
        http_case(
            "http.state.includes_mail_jobs_trace_cookies",
            "GET",
            "/state",
            json!({
                "status": 200,
                "mail": [{ "to": "a@example.com", "body": "$contains:token=" }],
                "jobs": {
                    "enqueued": [{ "name": "WelcomeJob", "args": { "id": "$any" } }],
                    "performed": []
                },
                "trace": [{
                    "phase": "route", "name": "match", "start_ms": "$any", "duration_ms": "$any"
                }],
                "cookies": { "session": { "value": "$any", "http_only": true } }
            }),
        ),
    ]
}

fn passing_host() -> FakeHost {
    let mut host = FakeHost::new();
    host.respond("GET", "/token", token_response());
    host.respond(
        "POST",
        "/use/abc123",
        json!({ "status": 204, "headers": {}, "body": { "text": "", "json": null } }),
    );
    host.respond(
        "GET",
        "/html",
        json!({
            "status": 200,
            "headers": { "content-type": "text/html" },
            "body": {
                "text": "<html>\n  <body>Hello   world</body>\n</html>",
                "json": null
            }
        }),
    );
    host.overrides.insert(
        model_key(ModelOp::All),
        json!({
            "rows": [
                { "id": 1, "name": "Ada" },
                { "id": 2, "name": "Grace" }
            ]
        }),
    );
    host.overrides.insert(
        model_key(ModelOp::Find),
        json!({ "row": { "id": 7, "name": "Ada" }, "count": 1 }),
    );
    host.respond(
        "GET",
        "/state",
        json!({
            "status": 200,
            "headers": { "content-type": "application/json" },
            "body": { "text": "{\"ok\":true}", "json": { "ok": true } },
            "mail": [{ "to": "a@example.com", "body": "token=abc123" }],
            "jobs": {
                "enqueued": [{ "name": "WelcomeJob", "args": { "id": 1 } }],
                "performed": []
            },
            "trace": [{
                "phase": "route", "name": "match", "start_ms": 0.0, "duration_ms": 0.1
            }],
            "cookies": { "session": { "value": "abc", "http_only": true } }
        }),
    );
    host
}

#[test]
fn fake_host_passes_all_core_cases() {
    let cases = cases_from(passing_cases());
    let mut host = passing_host();
    let result = run(&mut host, &cases, &RunOptions::default());

    assert_eq!(result.exit_code, EXIT_PASS);
    assert_eq!(result.report.summary.total, 7);
    assert_eq!(result.report.summary.pass, 7);
    assert_eq!(result.report.summary.fail, 0);
    assert_eq!(result.report.summary.skip, 0);
    assert!(result
        .report
        .cases
        .iter()
        .all(|case| case.status == CaseStatus::Pass));
    assert_eq!(result.report.cases[0].step, Some(2));
    assert_eq!(result.report.cases[1].step, Some(1));
    assert_eq!(host.handshake_count, 1);
    assert_eq!(host.reset_count, 7);
    assert!(host.log.contains(&"execute:http GET /ok".to_string()));

    // Step 2 received the substituted values, not the placeholders.
    match &host.seen[1] {
        When::Http(request) => {
            assert_eq!(request.method, "POST");
            assert_eq!(request.path, "/use/abc123");
            assert_eq!(
                request.headers.get("X-Token").map(String::as_str),
                Some("abc123")
            );
            assert_eq!(
                request.form.get("token").map(String::as_str),
                Some("abc123")
            );
            assert_eq!(request.json, Some(json!({ "nested": ["abc123"] })));
            assert_eq!(request.body.as_deref(), Some("raw abc123"));
        }
        When::Model(_) => panic!("expected an http step"),
    }
}

#[test]
fn wrong_host_fails_exactly_one_case() {
    let cases = cases_from(vec![
        http_case("wrong.one", "GET", "/one", json!({ "status": 200 })),
        http_case("wrong.two", "GET", "/two", json!({ "status": 200 })),
        http_case("wrong.three", "GET", "/three", json!({ "status": 200 })),
    ]);
    let mut host = FakeHost::new();
    host.wrong_key = Some(http_key("GET", "/two"));
    let result = run(&mut host, &cases, &RunOptions::default());

    assert_eq!(result.exit_code, EXIT_FAILURE);
    assert_eq!(
        result.report.summary,
        iron_conformance::Summary {
            total: 3,
            pass: 2,
            fail: 1,
            skip: 0
        }
    );
    let statuses: Vec<CaseStatus> = result.report.cases.iter().map(|case| case.status).collect();
    assert_eq!(
        statuses,
        vec![CaseStatus::Pass, CaseStatus::Fail, CaseStatus::Pass]
    );
    let failed = &result.report.cases[1];
    assert_eq!(failed.id, "wrong.two");
    assert_eq!(failed.step, Some(1));
    assert_eq!(failed.expected, Some(json!(200)));
    assert_eq!(failed.actual, Some(json!(500)));
    let message = failed.message.as_deref().expect("failure message");
    assert!(message.contains("status: expected 200"), "{message}");
    assert!(message.contains("500"), "{message}");

    let report = serde_json::to_value(&result.report).expect("report serializes");
    assert!(report["cases"][1].get("expected").is_some());
    assert!(report["cases"][1].get("actual").is_some());
    assert!(report["cases"][1].get("message").is_some());
    assert!(report["cases"][0].get("expected").is_none());
    assert!(report["cases"][0].get("actual").is_none());
    assert!(report["cases"][0].get("message").is_none());
}

#[test]
fn timeout_and_host_error_have_distinct_statuses() {
    let cases = cases_from(vec![
        http_case("host.slow", "GET", "/slow", json!({ "status": 200 })),
        http_case("host.boom", "GET", "/boom", json!({ "status": 200 })),
    ]);
    let mut host = FakeHost::new();
    host.timeout_keys.insert(http_key("GET", "/slow"));
    host.error_keys.insert(http_key("GET", "/boom"));
    let result = run(&mut host, &cases, &RunOptions::default());

    assert_eq!(result.exit_code, EXIT_FAILURE);
    assert_eq!(result.report.summary.total, 2);
    assert_eq!(result.report.summary.pass, 0);
    assert_eq!(result.report.summary.fail, 2);
    assert_eq!(result.report.cases[0].status, CaseStatus::Timeout);
    assert_eq!(result.report.cases[1].status, CaseStatus::Fail);
    let timeout = &result.report.cases[0];
    assert_eq!(timeout.step, Some(1));
    assert_eq!(timeout.expected, Some(json!({ "status": 200 })));
    assert_eq!(timeout.actual, Some(Value::Null));
    let timeout_message = timeout.message.as_deref().expect("timeout message");
    assert!(timeout_message.contains("timeout"), "{timeout_message}");
    let error_message = result.report.cases[1]
        .message
        .as_deref()
        .expect("error message");
    assert!(error_message.contains("host error"), "{error_message}");

    let report = serde_json::to_value(&result.report).expect("report serializes");
    assert_eq!(report["cases"][0]["status"], "timeout");
    assert_eq!(report["cases"][1]["status"], "fail");
    assert!(report["cases"][0].get("expected").is_some());
    assert!(report["cases"][0].get("actual").is_some());
    assert!(report["cases"][0].get("message").is_some());
}

#[test]
fn assertion_failures_report_expected_actual_and_message() {
    let cases = cases_from(vec![
        http_case("bad.status", "GET", "/ok", json!({ "status": 201 })),
        http_case(
            "bad.header",
            "GET",
            "/ok",
            json!({ "status": 200, "headers": { "content-type": "text/plain" } }),
        ),
        http_case(
            "bad.header_missing",
            "GET",
            "/ok",
            json!({ "status": 200, "headers": { "x-missing": "1" } }),
        ),
        http_case(
            "bad.json",
            "GET",
            "/ok",
            json!({ "status": 200, "body": { "json": { "ok": false } } }),
        ),
        http_case(
            "bad.text",
            "GET",
            "/ok",
            json!({ "status": 200, "body": { "text": "other" } }),
        ),
        http_case(
            "bad.contains",
            "GET",
            "/ok",
            json!({ "status": 200, "body": { "contains": "nope" } }),
        ),
        http_case(
            "bad.html",
            "GET",
            "/ok",
            json!({ "status": 200, "body": { "html": "Goodbye" } }),
        ),
        http_case(
            "bad.not_contains",
            "GET",
            "/ok",
            json!({ "status": 200, "body": { "not_contains": ["ok"] } }),
        ),
        model_case(
            "bad.rows_ordered",
            json!({ "kind": "model", "op": "all", "model": "Post", "order": "id" }),
            json!({ "rows": [{ "id": 2, "name": "B" }] }),
        ),
        model_case(
            "bad.rows_set",
            json!({ "kind": "model", "op": "all", "model": "Post" }),
            json!({ "rows": [{ "id": 2, "name": "B" }] }),
        ),
        model_case(
            "bad.row",
            json!({ "kind": "model", "op": "find", "model": "Post", "id": 1 }),
            json!({ "row": { "id": 9, "name": "Ada" } }),
        ),
        model_case(
            "bad.count",
            json!({ "kind": "model", "op": "count", "model": "Post" }),
            json!({ "count": 1 }),
        ),
        model_case(
            "bad.mail",
            json!({ "kind": "model", "op": "count", "model": "Post" }),
            json!({ "mail": [{ "subject": "x" }] }),
        ),
    ]);
    let fragments = [
        "status",
        "header `content-type`",
        "header `x-missing`",
        "body.json",
        "body.text",
        "body.contains",
        "body.html",
        "body.not_contains",
        "rows[0] (ordered)",
        "did not match as a set",
        "row:",
        "count:",
        "mail:",
    ];

    let mut host = FakeHost::new();
    host.overrides.insert(
        model_key(ModelOp::All),
        json!({ "rows": [{ "id": 1, "name": "Ada" }] }),
    );
    host.overrides.insert(
        model_key(ModelOp::Find),
        json!({ "row": { "id": 1, "name": "Ada" } }),
    );
    host.overrides
        .insert(model_key(ModelOp::Count), json!({ "count": 0, "mail": [] }));
    let result = run(&mut host, &cases, &RunOptions::default());

    assert_eq!(result.exit_code, EXIT_FAILURE);
    assert_eq!(result.report.summary.total, cases.len());
    assert_eq!(result.report.summary.fail, cases.len());
    assert_eq!(result.report.summary.pass, 0);
    for (index, case) in result.report.cases.iter().enumerate() {
        assert_eq!(case.status, CaseStatus::Fail, "case {}", case.id);
        assert_eq!(case.step, Some(1), "case {}", case.id);
        assert!(case.expected.is_some(), "case {} needs expected", case.id);
        assert!(case.actual.is_some(), "case {} needs actual", case.id);
        let message = case.message.as_deref().expect("failure message");
        assert!(
            message.contains(fragments[index]),
            "case {} message {message:?} should contain {:?}",
            case.id,
            fragments[index]
        );
    }

    let report = serde_json::to_value(&result.report).expect("report serializes");
    for entry in report["cases"].as_array().expect("cases array") {
        assert!(entry.get("expected").is_some(), "{entry}");
        assert!(entry.get("actual").is_some(), "{entry}");
        assert!(entry.get("message").is_some(), "{entry}");
    }
}

#[test]
fn matchers_apply_inside_assertions() {
    let mut host = FakeHost::new();
    host.respond(
        "GET",
        "/match",
        json!({
            "status": 200,
            "headers": { "content-type": "application/json" },
            "body": {
                "text": "{\"user\":{\"name\":\"Ada\",\"id\":1,\"email\":\"ada@example.com\"}}",
                "json": {
                    "user": { "name": "Ada", "id": 1, "email": "ada@example.com", "role": "admin" },
                    "count": 1
                }
            }
        }),
    );
    let cases = cases_from(vec![
        http_case(
            "match.subset.passes",
            "GET",
            "/match",
            json!({
                "status": 200,
                "body": { "json": {
                    "user": { "name": "$any", "id": "$not_null", "email": "$contains:@example.com" }
                } }
            }),
        ),
        http_case(
            "match.contains.fails",
            "GET",
            "/match",
            json!({ "status": 200, "body": { "contains": "not there" } }),
        ),
    ]);
    let options = RunOptions {
        filter: Some("match.".to_string()),
        ..RunOptions::default()
    };
    let result = run(&mut host, &cases, &options);
    assert_eq!(result.exit_code, EXIT_FAILURE);
    assert_eq!(result.report.cases[0].status, CaseStatus::Pass);
    assert_eq!(result.report.cases[1].status, CaseStatus::Fail);
    let message = result.report.cases[1].message.as_deref().expect("message");
    assert!(message.contains("body.contains"), "{message}");
}

#[test]
fn audit_state_assertion_checks_the_store() {
    let mut host = FakeHost::new();
    host.respond(
        "GET",
        "/audit",
        json!({
            "status": 201,
            "audit": [{ "id": 1, "actor": "user:1" }]
        }),
    );
    let cases = cases_from(vec![
        http_case(
            "audit.pass",
            "GET",
            "/audit",
            json!({ "status": 201, "audit": [{ "id": 1, "actor": "user:1" }] }),
        ),
        http_case(
            "audit.fail",
            "GET",
            "/audit",
            json!({ "status": 201, "audit": [] }),
        ),
    ]);
    let options = RunOptions {
        filter: Some("audit.".to_string()),
        ..RunOptions::default()
    };
    let result = run(&mut host, &cases, &options);
    assert_eq!(result.exit_code, EXIT_FAILURE);
    assert_eq!(result.report.cases[0].status, CaseStatus::Pass);
    assert_eq!(result.report.cases[1].status, CaseStatus::Fail);
    let message = result.report.cases[1].message.as_deref().expect("message");
    assert!(message.contains("audit:"), "{message}");
}

#[test]
fn flags_state_assertion_checks_the_store() {
    let mut host = FakeHost::new();
    host.respond(
        "GET",
        "/flags",
        json!({
            "status": 200,
            "flags": [{ "name": "beta", "enabled": true }]
        }),
    );
    let cases = cases_from(vec![
        http_case(
            "flags.pass",
            "GET",
            "/flags",
            json!({ "status": 200, "flags": [{ "name": "beta", "enabled": true }] }),
        ),
        http_case(
            "flags.fail",
            "GET",
            "/flags",
            json!({ "status": 200, "flags": [] }),
        ),
    ]);
    let options = RunOptions {
        filter: Some("flags.".to_string()),
        ..RunOptions::default()
    };
    let result = run(&mut host, &cases, &options);
    assert_eq!(result.exit_code, EXIT_FAILURE);
    assert_eq!(result.report.cases[0].status, CaseStatus::Pass);
    assert_eq!(result.report.cases[1].status, CaseStatus::Fail);
    let message = result.report.cases[1].message.as_deref().expect("message");
    assert!(message.contains("flags:"), "{message}");
}

#[test]
fn captures_from_mail_and_model_placeholders() {
    let mut host = FakeHost::new();
    host.respond("GET", "/token", token_response());
    host.overrides.insert(
        model_key(ModelOp::Update),
        json!({ "row": { "id": 42, "title": "post abc123" } }),
    );
    host.overrides.insert(
        model_key(ModelOp::All),
        json!({ "rows": [{ "id": 42, "title": "post abc123" }] }),
    );
    host.respond(
        "GET",
        "/mail",
        json!({
            "status": 200,
            "headers": { "content-type": "application/json" },
            "body": { "text": "{\"sent\":true}", "json": { "sent": true } },
            "mail": [{ "body": "code=777" }]
        }),
    );
    host.respond(
        "GET",
        "/mail/777/open",
        json!({ "status": 200, "headers": {}, "body": { "text": "ok", "json": null } }),
    );

    let cases = cases_from(vec![
        json!({
            "schema": 1,
            "id": "capture.model_placeholders",
            "feature": "capture.model",
            "level": "core",
            "steps": [
                {
                    "when": { "kind": "http", "method": "GET", "path": "/token" },
                    "then": { "status": 200 },
                    "capture": { "token": { "from": "body.json.token", "match": "([a-z0-9]+)" } }
                },
                {
                    "when": {
                        "kind": "model",
                        "op": "update",
                        "model": "Post",
                        "id": 42,
                        "attributes": { "title": "post ${token}" }
                    },
                    "then": { "row": { "id": 42, "title": "post abc123" } }
                },
                {
                    "when": {
                        "kind": "model",
                        "op": "all",
                        "model": "Post",
                        "where": { "title": "post ${token}" }
                    },
                    "then": { "rows": [{ "id": 42, "title": "post abc123" }] }
                }
            ]
        }),
        json!({
            "schema": 1,
            "id": "capture.mail_dotted_path",
            "feature": "capture.mail",
            "level": "core",
            "steps": [
                {
                    "when": { "kind": "http", "method": "GET", "path": "/mail" },
                    "then": { "status": 200 },
                    "capture": { "code": { "from": "mail.0.body", "match": "code=([0-9]+)" } }
                },
                {
                    "when": { "kind": "http", "method": "GET", "path": "/mail/${code}/open" },
                    "then": { "status": 200 }
                }
            ]
        }),
    ]);
    let result = run(&mut host, &cases, &RunOptions::default());

    assert_eq!(result.exit_code, EXIT_PASS);
    assert_eq!(result.report.summary.pass, 2);
    assert_eq!(host.seen.len(), 5);
    match &host.seen[1] {
        When::Model(model) => {
            let attributes = model.attributes.as_ref().expect("attributes");
            assert_eq!(attributes.get("title"), Some(&json!("post abc123")));
            assert_eq!(model.id, Some(json!(42)));
        }
        When::Http(_) => panic!("expected a model step"),
    }
    match &host.seen[2] {
        When::Model(model) => {
            let condition = model.r#where.as_ref().expect("where");
            assert_eq!(
                condition,
                &iron_conformance::Where::Field {
                    name: "title".to_string(),
                    value: json!("post abc123")
                }
            );
        }
        When::Http(_) => panic!("expected a model step"),
    }
    match &host.seen[4] {
        When::Http(request) => assert_eq!(request.path, "/mail/777/open"),
        When::Model(_) => panic!("expected an http step"),
    }
}

#[test]
fn captures_read_body_json_from_raw_or_text_body() {
    let mut host = FakeHost::new();
    host.respond(
        "GET",
        "/raw",
        json!({
            "status": 200,
            "headers": { "content-type": "application/json" },
            "body": "{\"post\":{\"id\":13}}"
        }),
    );
    host.respond(
        "GET",
        "/text",
        json!({
            "status": 200,
            "headers": { "content-type": "application/json" },
            "body": { "text": "{\"post\":{\"id\":27}}" }
        }),
    );
    let cases = cases_from(vec![
        json!({
            "schema": 1,
            "id": "capture.raw_body_json",
            "feature": "capture.body",
            "level": "core",
            "steps": [
                {
                    "when": { "kind": "http", "method": "GET", "path": "/raw" },
                    "then": { "status": 200, "body": { "json": { "post": { "id": 13 } } } },
                    "capture": {
                        "post_id": { "from": "body.json.post.id", "match": "(\\d+)" }
                    }
                },
                {
                    "when": { "kind": "http", "method": "GET", "path": "/posts/${post_id}" },
                    "then": { "status": 200 }
                }
            ]
        }),
        json!({
            "schema": 1,
            "id": "capture.text_body_json",
            "feature": "capture.body",
            "level": "core",
            "steps": [
                {
                    "when": { "kind": "http", "method": "GET", "path": "/text" },
                    "then": { "status": 200, "body": { "json": { "post": { "id": 27 } } } },
                    "capture": {
                        "post_id": { "from": "body.json.post.id", "match": "(\\d+)" }
                    }
                },
                {
                    "when": { "kind": "http", "method": "GET", "path": "/posts/${post_id}" },
                    "then": { "status": 200 }
                }
            ]
        }),
    ]);
    let result = run(&mut host, &cases, &RunOptions::default());
    assert_eq!(result.exit_code, EXIT_PASS);
    assert_eq!(result.report.summary.pass, 2);
    let mut followed = BTreeSet::new();
    for when in &host.seen {
        if let When::Http(request) = when {
            if request.path.starts_with("/posts/") {
                followed.insert(request.path.clone());
            }
        }
    }
    assert!(followed.contains("/posts/13"), "{followed:?}");
    assert!(followed.contains("/posts/27"), "{followed:?}");
}

#[test]
fn capture_failures_fail_the_step() {
    let zero_match = json!({
        "schema": 1,
        "id": "capture.zero_match",
        "feature": "capture.fail",
        "level": "core",
        "steps": [{
            "when": { "kind": "http", "method": "GET", "path": "/token" },
            "then": { "status": 200 },
            "capture": { "token": { "from": "body.json.token", "match": "zzz-([a-z]+)" } }
        }]
    });
    let multi_match = json!({
        "schema": 1,
        "id": "capture.multi_match",
        "feature": "capture.fail",
        "level": "core",
        "steps": [{
            "when": { "kind": "http", "method": "GET", "path": "/token" },
            "then": { "status": 200 },
            "capture": { "token": { "from": "body.json.token", "match": "([a-z])" } }
        }]
    });
    let missing_field = json!({
        "schema": 1,
        "id": "capture.missing_field",
        "feature": "capture.fail",
        "level": "core",
        "steps": [{
            "when": { "kind": "http", "method": "GET", "path": "/token" },
            "then": { "status": 200 },
            "capture": { "token": { "from": "mail.0.body", "match": "code=([0-9]+)" } }
        }]
    });
    let non_scalar = json!({
        "schema": 1,
        "id": "capture.non_scalar",
        "feature": "capture.fail",
        "level": "core",
        "steps": [{
            "when": { "kind": "http", "method": "GET", "path": "/token" },
            "then": { "status": 200 },
            "capture": { "token": { "from": "body.json", "match": "(.+)" } }
        }]
    });
    let undefined_placeholder = json!({
        "schema": 1,
        "id": "capture.undefined_placeholder",
        "feature": "capture.fail",
        "level": "core",
        "steps": [
            {
                "when": { "kind": "http", "method": "GET", "path": "/token" },
                "then": { "status": 200 }
            },
            {
                "when": { "kind": "http", "method": "GET", "path": "/next/${nope}" },
                "then": { "status": 200 }
            }
        ]
    });
    let unterminated = json!({
        "schema": 1,
        "id": "capture.unterminated_placeholder",
        "feature": "capture.fail",
        "level": "core",
        "steps": [{
            "when": { "kind": "http", "method": "GET", "path": "/bad/${token" },
            "then": { "status": 200 }
        }]
    });

    let expectations = [
        (&zero_match, "matched 0 times", 1usize),
        (&multi_match, "matched 3 times", 1),
        (&missing_field, "mail.0.body", 1),
        (&non_scalar, "must be a string, number or boolean", 1),
        (&undefined_placeholder, "has no captured value", 1),
        (&unterminated, "unterminated placeholder", 0),
    ];
    for (index, (value, fragment, executed_before)) in expectations.iter().enumerate() {
        let mut host = FakeHost::new();
        host.respond("GET", "/token", token_response());
        let cases = cases_from(vec![(*value).clone()]);
        let result = run(&mut host, &cases, &RunOptions::default());
        assert_eq!(result.exit_code, EXIT_FAILURE, "case #{index}");
        assert_eq!(result.report.summary.fail, 1, "case #{index}");
        let case = &result.report.cases[0];
        assert_eq!(case.status, CaseStatus::Fail, "case #{index}");
        let message = case.message.as_deref().expect("message");
        assert!(
            message.contains(fragment),
            "case {index} message {message:?} should contain {fragment:?}"
        );
        assert!(case.expected.is_some(), "case #{index} expected");
        assert!(case.actual.is_some(), "case #{index} actual");
        assert_eq!(
            host.seen.len(),
            *executed_before,
            "case {index} executed host steps"
        );
        if index == 4 {
            assert_eq!(case.step, Some(2));
            assert_eq!(case.actual, Some(Value::Null));
        } else {
            assert_eq!(case.step, Some(1));
        }
    }
}

#[test]
fn clock_given_advance_and_lifecycle_are_ordered() {
    let custom = json!({
        "schema": 1,
        "id": "setup.lifecycle",
        "feature": "setup",
        "level": "core",
        "clock": { "at": "2026-03-04T05:06:07Z" },
        "given": {
            "records": {
                "authors": [{ "id": 1, "name": "Ada" }],
                "books": [{ "id": 10, "title": "Notes", "author_id": 1 }]
            },
            "replace": ["books"]
        },
        "steps": [
            {
                "when": { "kind": "http", "method": "GET", "path": "/one" },
                "then": { "status": 200 },
                "advance": 900
            },
            {
                "when": { "kind": "http", "method": "GET", "path": "/two" },
                "then": { "status": 200 }
            }
        ]
    });
    let mut host = FakeHost::new();
    let cases = cases_from(vec![custom]);
    let result = run(&mut host, &cases, &RunOptions::default());
    assert_eq!(result.exit_code, EXIT_PASS);
    assert_eq!(
        host.log,
        vec![
            "reset".to_string(),
            "clock:2026-03-04T05:06:07Z".to_string(),
            "given:replace=books;records=authors:1,books:1".to_string(),
            "advance:900".to_string(),
            "execute:http GET /one".to_string(),
            "execute:http GET /two".to_string(),
        ]
    );
    assert_eq!(host.clock, "2026-03-04T05:06:07Z");
    assert_eq!(host.reset_count, 1);

    let default_clock_case = http_case(
        "setup.default_clock",
        "GET",
        "/ok",
        json!({ "status": 200 }),
    );
    let mut host = FakeHost::new();
    let cases = cases_from(vec![default_clock_case]);
    let result = run(&mut host, &cases, &RunOptions::default());
    assert_eq!(result.exit_code, EXIT_PASS);
    assert_eq!(
        host.log,
        vec![
            "reset".to_string(),
            "clock:2026-01-01T00:00:00Z".to_string(),
            "execute:http GET /ok".to_string(),
        ]
    );
    assert_eq!(host.clock, "2026-01-01T00:00:00Z");

    // A skipped case does not reset or call the host.
    let skip_case = http_case("setup.skipped", "GET", "/ok", json!({ "status": 200 }));
    let mut host = FakeHost::new();
    host.skip.insert(
        "setup.skipped".to_string(),
        "no fixture support".to_string(),
    );
    let cases = cases_from(vec![skip_case]);
    let result = run(&mut host, &cases, &RunOptions::default());
    assert_eq!(result.exit_code, EXIT_SKIP);
    assert_eq!(result.report.cases[0].status, CaseStatus::Skip);
    assert_eq!(host.reset_count, 0);
    assert!(host.log.is_empty());
    assert!(host.seen.is_empty());
}

#[test]
fn setup_failures_are_setup_errors_not_case_failures() {
    let cases = cases_from(vec![http_case(
        "setup.one",
        "GET",
        "/ok",
        json!({ "status": 200 }),
    )]);

    let mut host = FakeHost::new();
    host.handshake_error = Some("fixture did not start".to_string());
    let error = run_cases_at(&mut host, &cases, &RunOptions::default(), STARTED)
        .expect_err("handshake failure is a setup error");
    match &error {
        SetupError::Host { phase, message } => {
            assert_eq!(*phase, "handshake");
            assert!(message.contains("fixture did not start"), "{message}");
        }
        other => panic!("expected a host setup error, got {other:?}"),
    }
    assert!(error.to_string().contains("handshake"), "{error}");

    let mut host = FakeHost::new();
    host.spec_override = Some(7);
    let error = run_cases_at(&mut host, &cases, &RunOptions::default(), STARTED)
        .expect_err("spec mismatch is a setup error");
    assert_eq!(
        error,
        SetupError::FixtureSpec {
            expected: 11,
            actual: 7
        }
    );
    assert!(
        error.to_string().contains("fixture spec mismatch"),
        "{error}"
    );

    let mut host = FakeHost::new();
    host.reset_error = Some("reset refused".to_string());
    let error = run_cases_at(&mut host, &cases, &RunOptions::default(), STARTED)
        .expect_err("reset failure is a setup error");
    match &error {
        SetupError::Host { phase, message } => {
            assert_eq!(*phase, "setup");
            assert!(message.contains("case `setup.one`"), "{message}");
            assert!(message.contains("reset refused"), "{message}");
        }
        other => panic!("expected a host setup error, got {other:?}"),
    }

    let seeded = cases_from(vec![{
        let mut value = http_case("setup.seeded", "GET", "/ok", json!({ "status": 200 }));
        value["given"] = json!({ "records": { "posts": [{ "id": 1 }] } });
        value
    }]);
    let mut host = FakeHost::new();
    host.fail_on_given = true;
    let error = run_cases_at(&mut host, &seeded, &RunOptions::default(), STARTED)
        .expect_err("seed failure is a setup error");
    match &error {
        SetupError::Host { phase, message } => {
            assert_eq!(*phase, "setup");
            assert!(message.contains("seed failed"), "{message}");
        }
        other => panic!("expected a host setup error, got {other:?}"),
    }
}

#[test]
fn skips_filters_and_levels_follow_the_policy() {
    let values = vec![
        http_case("alpha.one", "GET", "/ok", json!({ "status": 200 })),
        http_case("alpha.skip", "GET", "/ok", json!({ "status": 200 })),
        with_level(
            http_case("beta.skip", "GET", "/ok", json!({ "status": 200 })),
            "extended",
        ),
        with_level(
            http_case("beta.fail", "GET", "/extfail", json!({ "status": 500 })),
            "extended",
        ),
        with_level(
            http_case("gamma.fail", "GET", "/qfail", json!({ "status": 500 })),
            "quarantine",
        ),
    ];
    let cases = cases_from(values);

    // Default core level: a skipped core case blocks the run with exit 3.
    let mut host = FakeHost::new();
    host.skip
        .insert("alpha.skip".to_string(), "not supported".to_string());
    let result = run(&mut host, &cases, &RunOptions::default());
    assert_eq!(result.exit_code, EXIT_SKIP);
    assert_eq!(result.report.summary.total, 2);
    assert_eq!(result.report.summary.pass, 1);
    assert_eq!(result.report.summary.skip, 1);
    assert_eq!(result.report.cases[0].status, CaseStatus::Pass);
    assert_eq!(result.report.cases[1].status, CaseStatus::Skip);
    assert_eq!(
        result.report.cases[1].message.as_deref(),
        Some("not supported")
    );
    assert_eq!(result.report.cases[1].step, None);
    assert_eq!(host.reset_count, 1);

    // No skip: core cases pass.
    let mut host = FakeHost::new();
    let result = run(&mut host, &cases, &RunOptions::default());
    assert_eq!(result.exit_code, EXIT_PASS);
    assert_eq!(result.report.summary.total, 2);
    assert_eq!(result.report.summary.pass, 2);

    // All levels: extended and quarantine cases run and are reported.
    let mut host = FakeHost::new();
    host.skip
        .insert("alpha.skip".to_string(), "not supported".to_string());
    host.skip
        .insert("beta.skip".to_string(), "not supported".to_string());
    let all = RunOptions {
        level: LevelFilter::All,
        ..RunOptions::default()
    };
    let result = run(&mut host, &cases, &all);
    assert_eq!(
        result.exit_code, EXIT_SKIP,
        "a skipped core case still exits 3"
    );
    assert_eq!(result.report.summary.total, 5);
    assert_eq!(result.report.summary.pass, 1);
    assert_eq!(result.report.summary.fail, 2);
    assert_eq!(result.report.summary.skip, 2);
    let statuses: Vec<CaseStatus> = result.report.cases.iter().map(|case| case.status).collect();
    assert_eq!(
        statuses,
        vec![
            CaseStatus::Pass,
            CaseStatus::Skip,
            CaseStatus::Skip,
            CaseStatus::Fail,
            CaseStatus::Fail
        ]
    );

    // With only an extended skip, non-core failures do not block the exit code.
    let mut host = FakeHost::new();
    host.skip
        .insert("beta.skip".to_string(), "not supported".to_string());
    let result = run(&mut host, &cases, &all);
    assert_eq!(result.exit_code, EXIT_PASS);
    assert_eq!(result.report.summary.total, 5);
    assert_eq!(result.report.summary.pass, 2);
    assert_eq!(result.report.summary.fail, 2);
    assert_eq!(result.report.summary.skip, 1);

    // --fail-on-skip makes that extended skip exit 3.
    let mut host = FakeHost::new();
    host.skip
        .insert("beta.skip".to_string(), "not supported".to_string());
    let all_fail_on_skip = RunOptions {
        fail_on_skip: true,
        ..all
    };
    let result = run(&mut host, &cases, &all_fail_on_skip);
    assert_eq!(result.exit_code, EXIT_SKIP);

    // A core failure wins over a core skip.
    let core_failure_cases = cases_from(vec![
        http_case("alpha.skip", "GET", "/ok", json!({ "status": 200 })),
        http_case("delta.fail", "GET", "/ok", json!({ "status": 500 })),
    ]);
    let mut host = FakeHost::new();
    host.skip
        .insert("alpha.skip".to_string(), "not supported".to_string());
    let result = run(&mut host, &core_failure_cases, &RunOptions::default());
    assert_eq!(result.exit_code, EXIT_FAILURE);
    assert_eq!(result.report.summary.fail, 1);
    assert_eq!(result.report.summary.skip, 1);

    // Filter by id prefix or feature prefix; no match is a setup error.
    let filter_cases = cases_from(vec![
        http_case("alpha.one", "GET", "/ok", json!({ "status": 200 })),
        http_case("beta.one", "GET", "/ok", json!({ "status": 200 })),
        {
            let mut value = http_case("zeta.one", "GET", "/ok", json!({ "status": 200 }));
            value["feature"] = json!("special.feature");
            value
        },
    ]);
    let mut host = FakeHost::new();
    let options = RunOptions {
        filter: Some("alpha".to_string()),
        ..RunOptions::default()
    };
    let result = run(&mut host, &filter_cases, &options);
    assert_eq!(result.report.summary.total, 1);
    assert_eq!(result.report.cases[0].id, "alpha.one");

    let mut host = FakeHost::new();
    let options = RunOptions {
        filter: Some("special.feat".to_string()),
        ..RunOptions::default()
    };
    let result = run(&mut host, &filter_cases, &options);
    assert_eq!(result.report.summary.total, 1);
    assert_eq!(result.report.cases[0].id, "zeta.one");

    let mut host = FakeHost::new();
    let options = RunOptions {
        filter: Some("zzz".to_string()),
        ..RunOptions::default()
    };
    let error = run_cases_at(&mut host, &filter_cases, &options, STARTED)
        .expect_err("no matching filter is a setup error");
    match &error {
        SetupError::NoCases(message) => {
            assert!(message.contains("filter `zzz`"), "{message}");
        }
        other => panic!("expected no cases error, got {other:?}"),
    }

    // Core level with only extended cases also has nothing to run.
    let extended_only = cases_from(vec![with_level(
        http_case("beta.only", "GET", "/ok", json!({ "status": 200 })),
        "extended",
    )]);
    let mut host = FakeHost::new();
    let error = run_cases_at(&mut host, &extended_only, &RunOptions::default(), STARTED)
        .expect_err("no core cases is a setup error");
    match &error {
        SetupError::NoCases(message) => {
            assert!(message.contains("level core"), "{message}");
        }
        other => panic!("expected no cases error, got {other:?}"),
    }
}

#[test]
fn report_has_stable_fields_summary_hash_and_written_json() {
    let cases = cases_from(vec![
        http_case("report.pass", "GET", "/ok", json!({ "status": 200 })),
        http_case("report.fail", "GET", "/bad", json!({ "status": 201 })),
        http_case("report.skip", "GET", "/skip", json!({ "status": 200 })),
    ]);
    let mut host = FakeHost::new();
    host.skip
        .insert("report.skip".to_string(), "known skip".to_string());
    let result = run(&mut host, &cases, &RunOptions::default());

    assert_eq!(result.exit_code, EXIT_FAILURE);
    assert_eq!(
        result.report.summary,
        iron_conformance::Summary {
            total: 3,
            pass: 1,
            fail: 1,
            skip: 1
        }
    );
    assert_eq!(result.report.schema, 1);
    assert_eq!(result.report.host, "fake");
    assert_eq!(result.report.host_version, "9.9.9");
    assert_eq!(result.report.fixture_spec, 11);
    assert!(
        result.report.runner.starts_with("iron-conformance "),
        "{}",
        result.report.runner
    );
    assert_eq!(result.report.started, STARTED);
    assert_eq!(result.report.cases_hash, hash_cases(&cases));
    assert_eq!(result.report.cases_hash.len(), 64);

    let value = serde_json::to_value(&result.report).expect("report serializes");
    assert_eq!(value["schema"], 1);
    assert_eq!(value["host"], "fake");
    assert_eq!(value["host_version"], "9.9.9");
    assert_eq!(value["fixture_spec"], 11);
    assert_eq!(value["started"], STARTED);
    assert_eq!(value["cases_hash"], hash_cases(&cases));
    assert_eq!(value["summary"]["total"], 3);
    assert_eq!(value["summary"]["pass"], 1);
    assert_eq!(value["summary"]["fail"], 1);
    assert_eq!(value["summary"]["skip"], 1);
    let entries = value["cases"].as_array().expect("cases array");
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0]["id"], "report.pass");
    assert_eq!(entries[0]["status"], "pass");
    assert!(entries[0]["duration_ms"].is_u64(), "{}", entries[0]);
    assert_eq!(entries[0]["step"], 1);
    assert!(entries[0].get("expected").is_none());
    assert_eq!(entries[1]["status"], "fail");
    assert_eq!(entries[1]["step"], 1);
    assert_eq!(entries[1]["expected"], 201);
    assert_eq!(entries[1]["actual"], 200);
    assert!(entries[1]["message"].as_str().is_some());
    assert_eq!(entries[2]["status"], "skip");
    assert_eq!(entries[2]["message"], "known skip");
    assert!(entries[2].get("step").is_none());

    let pretty: Value =
        serde_json::from_str(&result.report.to_json_pretty()).expect("pretty report parses");
    assert_eq!(pretty, value);

    let path = unique_temp_path("report", "json");
    result.report.write(&path).expect("report writes to disk");
    let written: Value = serde_json::from_str(&fs::read_to_string(&path).expect("read report"))
        .expect("written report parses");
    assert_eq!(written, value);
    let _ = fs::remove_file(&path);

    // The hash covers all loaded cases, even when a filter narrows the run.
    let mut host = FakeHost::new();
    let options = RunOptions {
        filter: Some("report.pass".to_string()),
        ..RunOptions::default()
    };
    let filtered = run(&mut host, &cases, &options);
    assert_eq!(filtered.report.summary.total, 1);
    assert_eq!(filtered.report.cases_hash, hash_cases(&cases));
}

#[test]
fn loader_reads_sorted_files_and_reports_malformed_cases() {
    let directory = unique_temp_path("cases", "");
    let nested = directory.join("orm");
    fs::create_dir_all(&nested).expect("create temp cases dir");
    let first = serde_json::to_string_pretty(&http_case(
        "loader.b",
        "GET",
        "/b",
        json!({ "status": 200 }),
    ))
    .expect("json");
    let second = serde_json::to_string_pretty(&http_case(
        "loader.a",
        "GET",
        "/a",
        json!({ "status": 200 }),
    ))
    .expect("json");
    fs::write(nested.join("b.json"), first).expect("write case b");
    fs::write(directory.join("a.json"), second).expect("write case a");

    let loaded = load_cases_dir(&directory).expect("valid directory loads");
    assert_eq!(loaded.len(), 2);
    assert_eq!(loaded[0].id, "loader.a");
    assert_eq!(loaded[1].id, "loader.b");

    fs::write(
        nested.join("duplicate.json"),
        serde_json::to_string(&http_case(
            "loader.a",
            "GET",
            "/dup",
            json!({ "status": 200 }),
        ))
        .expect("json"),
    )
    .expect("write duplicate");
    let error = load_cases_dir(&directory).expect_err("duplicate ids must fail");
    assert!(error.to_string().contains("duplicate case id"), "{error}");
    let _ = fs::remove_file(nested.join("duplicate.json"));

    fs::write(directory.join("bad.json"), "{ not json").expect("write bad json");
    let error = load_cases_dir(&directory).expect_err("bad json must fail");
    assert!(error.to_string().contains("invalid JSON"), "{error}");
    let _ = fs::remove_file(directory.join("bad.json"));

    let mut unknown = http_case("loader.unknown", "GET", "/ok", json!({ "status": 200 }));
    unknown["unexpected"] = json!(true);
    fs::write(
        directory.join("unknown.json"),
        serde_json::to_string(&unknown).expect("json"),
    )
    .expect("write unknown");
    let error = load_cases_dir(&directory).expect_err("unknown field must fail");
    assert!(
        error.to_string().contains("unknown field `unexpected`"),
        "{error}"
    );
    let _ = fs::remove_file(directory.join("unknown.json"));

    let error = load_cases_from_values(vec![unknown]).expect_err("unknown field must fail");
    assert!(
        error.to_string().contains("unknown field `unexpected`"),
        "{error}"
    );

    let _ = fs::remove_dir_all(&directory);
}

fn unique_temp_path(label: &str, extension: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let mut name = format!("iron-conformance-{label}-{}-{nanos}", std::process::id());
    if !extension.is_empty() {
        name.push('.');
        name.push_str(extension);
    }
    std::env::temp_dir().join(name)
}
