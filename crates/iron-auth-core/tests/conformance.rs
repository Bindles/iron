//! HTTP conformance vectors for the Rust core.
//!
//! The fixture is shared with the Go runner. This test exercises the neutral
//! core dispatcher, so both Rust adapters inherit the contract without
//! duplicating it. Each case runs on a fresh store and session.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use http::Method;
use iron_auth_core::{
    Auth, AuthConfig, Body, CookieConfig, MemorySession, MemoryStore, Reply, RequestData,
};
use serde_json::Value;

#[tokio::test]
async fn shared_conformance_vectors() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../conformance/vectors.json");
    let data = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    let suite: Value = serde_json::from_str(&data)
        .unwrap_or_else(|error| panic!("parse {}: {error}", path.display()));

    let throttle_attempts = suite["config"]["throttle_attempts"].as_u64().unwrap_or(10) as u32;
    let cases = suite["cases"].as_array().expect("cases array");
    assert!(!cases.is_empty(), "the shared suite has cases");

    for case in cases {
        let name = case["name"].as_str().unwrap_or("unnamed case");
        run_case(name, case, throttle_attempts).await;
    }
}

async fn run_case(name: &str, case: &Value, throttle_attempts: u32) {
    if let Some(scopes) = case["scopes"].as_array() {
        run_scoped_case(name, case, scopes, throttle_attempts).await;
        return;
    }
    let store = Arc::new(MemoryStore::new());
    let config = AuthConfig {
        throttle_attempts,
        ..AuthConfig::default()
    };
    let auth = Auth::new(store, config, CookieConfig::default()).expect("build auth service");
    let mut session = MemorySession::new();
    let mut vars = HashMap::new();

    let steps = case["steps"].as_array().expect("steps array");
    for (index, step) in steps.iter().enumerate() {
        run_step(name, &auth, &mut session, &mut vars, index, step).await;
    }
}

async fn run_scoped_case(name: &str, case: &Value, scopes: &[Value], throttle_attempts: u32) {
    let mut services: Vec<(String, Auth, String)> = Vec::new();
    for scope in scopes {
        let scope = scope.as_str().expect("scope name");
        let config = AuthConfig {
            scope: scope.to_string(),
            throttle_attempts,
            ..AuthConfig::default()
        };
        let cookies = CookieConfig::for_scope(scope).expect("scope cookies");
        let auth = Auth::new(Arc::new(MemoryStore::new()), config, cookies)
            .expect("build scoped auth service");
        let prefix = auth.config().path_prefix.clone();
        assert!(
            services
                .iter()
                .all(|(_, other, _)| other.config().path_prefix != prefix),
            "{name}: duplicate path prefix {prefix}"
        );
        services.push((scope.to_string(), auth, prefix));
    }
    // One browser session simulates the shared host session that carries the
    // auth.v2 envelope for every scope.
    let mut session = MemorySession::new();
    let mut vars = HashMap::new();
    let steps = case["steps"].as_array().expect("steps array");
    for (index, step) in steps.iter().enumerate() {
        let full_path = render(step["path"].as_str().unwrap_or_default(), &vars);
        let Some((auth, relative)) = services.iter().find_map(|(_, auth, prefix)| {
            if full_path == *prefix || full_path.starts_with(&format!("{prefix}/")) {
                let rest = full_path.strip_prefix(prefix).unwrap_or("");
                Some((
                    auth,
                    if rest.is_empty() {
                        "/".to_string()
                    } else {
                        rest.to_string()
                    },
                ))
            } else {
                None
            }
        }) else {
            panic!(
                "{name} step {}: no scope mount matches {full_path}",
                index + 1
            );
        };
        run_step_against(name, auth, &relative, &mut session, &mut vars, index, step).await;
    }
}

async fn run_step(
    case: &str,
    auth: &Auth,
    session: &mut MemorySession,
    vars: &mut HashMap<String, String>,
    index: usize,
    step: &Value,
) {
    let path = render(step["path"].as_str().unwrap_or_default(), vars);
    run_step_against(case, auth, &path, session, vars, index, step).await;
}

async fn run_step_against(
    case: &str,
    auth: &Auth,
    path: &str,
    session: &mut MemorySession,
    vars: &mut HashMap<String, String>,
    index: usize,
    step: &Value,
) {
    let method = match step["method"].as_str().unwrap_or("GET") {
        "GET" => Method::GET,
        "POST" => Method::POST,
        other => panic!("{case} step {}: unsupported method {other}", index + 1),
    };
    let mut request = RequestData::new(method, path.to_string());
    request.wants_json = step["accept"].as_str() == Some("json");
    request.client_ip = step["client_ip"].as_str().map(|ip| render(ip, vars));

    if let Some(form) = step["form"].as_object() {
        for (key, value) in form {
            request.params.insert(
                render(key, vars),
                render(value.as_str().unwrap_or_default(), vars),
            );
        }
    }
    if let Some(json) = step["json"].as_object() {
        for (key, value) in json {
            request
                .params
                .insert(render(key, vars), value_as_string(value));
        }
    }
    if let Some(csrf) = step["csrf"].as_str() {
        request.csrf_submitted = Some(render(csrf, vars));
    }

    let reply = auth.handle(request, session).await;
    let body_text = body_text(&reply);
    let expect = &step["expect"];

    if let Some(status) = expect["status"].as_u64() {
        assert_eq!(
            reply.status.as_u16(),
            status as u16,
            "{case} step {}: status\nbody: {body_text}",
            index + 1
        );
    }
    for needle in expect["html_contains"].as_array().into_iter().flatten() {
        let needle = needle.as_str().unwrap_or_default();
        assert!(
            body_text.contains(needle),
            "{case} step {}: body does not contain {needle:?}\nbody: {body_text}",
            index + 1
        );
    }
    for needle in expect["body_not_contains"].as_array().into_iter().flatten() {
        let needle = needle.as_str().unwrap_or_default();
        assert!(
            !body_text.contains(needle),
            "{case} step {}: body contains forbidden {needle:?}\nbody: {body_text}",
            index + 1
        );
    }
    if let Some(headers) = expect["headers"].as_object() {
        for (name, want) in headers {
            let want = want.as_str().unwrap_or_default();
            let got = reply
                .headers
                .iter()
                .find(|(header, _)| header.as_str().eq_ignore_ascii_case(name))
                .and_then(|(_, value)| value.to_str().ok())
                .unwrap_or_default();
            assert_eq!(got, want, "{case} step {}: header {name}", index + 1);
        }
    }

    let document = match &reply.body {
        Body::Json(value) => Some(value),
        Body::Empty => None,
        Body::Html(_) => None,
    };
    if !expect["json_subset"].is_null() {
        let actual = document
            .unwrap_or_else(|| panic!("{case} step {}: expected JSON, got {body_text}", index + 1));
        assert!(
            json_subset(&expect["json_subset"], actual),
            "{case} step {}: JSON subset mismatch\nwant: {}\nbody: {body_text}",
            index + 1,
            expect["json_subset"]
        );
    }
    if let Some(prefixes) = expect["json_prefix"].as_object() {
        let actual = document
            .unwrap_or_else(|| panic!("{case} step {}: expected JSON, got {body_text}", index + 1));
        for (pointer, want) in prefixes {
            let want = want.as_str().unwrap_or_default();
            let got = json_pointer(actual, pointer)
                .and_then(Value::as_str)
                .unwrap_or_default();
            assert!(
                got.starts_with(want),
                "{case} step {}: JSON pointer {pointer} = {got:?}, want prefix {want:?}",
                index + 1
            );
        }
    }
    if let Some(name) = expect["capture_csrf"].as_str() {
        let token = csrf_from_html(&body_text).unwrap_or_else(|| {
            panic!(
                "{case} step {}: no CSRF field\nbody: {body_text}",
                index + 1
            )
        });
        vars.insert(name.to_string(), token);
    }
    if let Some(captures) = step["capture"].as_object() {
        let actual = document
            .unwrap_or_else(|| panic!("{case} step {}: expected JSON, got {body_text}", index + 1));
        for (name, pointer) in captures {
            let pointer = pointer.as_str().unwrap_or_default();
            let value = json_pointer(actual, pointer).unwrap_or_else(|| {
                panic!(
                    "{case} step {}: capture {name}: JSON pointer {pointer} is missing\nbody: {body_text}",
                    index + 1
                )
            });
            vars.insert(name.clone(), scalar_text(value));
        }
    }
}

fn json_pointer<'a>(value: &'a Value, pointer: &str) -> Option<&'a Value> {
    if pointer.is_empty() || pointer == "/" {
        return Some(value);
    }
    pointer
        .trim_start_matches('/')
        .split('/')
        .try_fold(value, |current, part| match current {
            Value::Object(map) => map.get(part),
            Value::Array(items) => part
                .parse::<usize>()
                .ok()
                .and_then(|index| items.get(index)),
            _ => None,
        })
}

fn scalar_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Bool(flag) => flag.to_string(),
        other => panic!("cannot capture non-scalar {other}"),
    }
}

fn body_text(reply: &Reply) -> String {
    match &reply.body {
        Body::Empty => String::new(),
        Body::Html(html) => html.clone(),
        Body::Json(value) => value.to_string(),
    }
}

fn value_as_string(value: &Value) -> String {
    match value {
        Value::String(value) => value.clone(),
        Value::Bool(value) => value.to_string(),
        Value::Number(value) => value.to_string(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn render(input: &str, vars: &HashMap<String, String>) -> String {
    let mut result = input.to_string();
    for (name, value) in vars {
        result = result.replace(&format!("{{{{{name}}}}}"), value);
    }
    assert!(!result.contains("{{"), "unresolved template in {result:?}");
    result
}

fn csrf_from_html(body: &str) -> Option<String> {
    let (_, rest) = body.split_once("name=\"authenticity_token\" value=\"")?;
    let (token, _) = rest.split_once('"')?;
    Some(token.to_string())
}

fn json_subset(expected: &Value, actual: &Value) -> bool {
    match expected {
        Value::Object(expected) => {
            let Some(actual) = actual.as_object() else {
                return false;
            };
            expected.iter().all(|(key, value)| {
                actual
                    .get(key)
                    .is_some_and(|actual| json_subset(value, actual))
            })
        }
        Value::Array(expected) => {
            let Some(actual) = actual.as_array() else {
                return false;
            };
            expected.len() == actual.len()
                && expected
                    .iter()
                    .zip(actual)
                    .all(|(expected, actual)| json_subset(expected, actual))
        }
        _ => expected == actual,
    }
}
