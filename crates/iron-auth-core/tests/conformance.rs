//! Shared HTTP conformance vectors.
//!
//! The Go repository holds the canonical fixture. In a side-by-side checkout
//! this test reads that file; a vendored copy in this repository keeps a
//! standalone Rust checkout runnable. The drift test compares the two copies.
//! This test exercises the neutral core dispatcher, so both Rust adapters
//! inherit the contract without duplicating it.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use http::Method;
use iron_auth_core::{
    Auth, AuthConfig, Body, CookieConfig, MemorySession, MemoryStore, Reply, RequestData,
};
use serde_json::Value;

#[test]
fn conformance_fixture_matches_go_checkout() {
    let local = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../conformance/vectors.json");
    let go = std::env::var("AUTH_GO_CONFORMANCE_VECTORS")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../../../ironauth/conformance/vectors.json")
        });
    let local =
        std::fs::read(&local).unwrap_or_else(|error| panic!("read {}: {error}", local.display()));
    let other = match std::fs::read(&go) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            eprintln!(
                "skipping: no Go checkout at {}; set AUTH_GO_CONFORMANCE_VECTORS",
                go.display()
            );
            return;
        }
        Err(error) => panic!("read {}: {error}", go.display()),
    };
    assert_eq!(
        local,
        other,
        "conformance copies drifted: {}; update both vectors.json files in one change",
        go.display()
    );
}

#[tokio::test]
async fn shared_conformance_vectors() {
    let local = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../conformance/vectors.json");
    let sibling = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../ironauth/conformance/vectors.json");
    let path = std::env::var("AUTH_CONFORMANCE_VECTORS")
        .map(PathBuf::from)
        .unwrap_or_else(|_| if sibling.exists() { sibling } else { local });
    let data = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    let suite: Value = serde_json::from_str(&data)
        .unwrap_or_else(|error| panic!("parse {}: {error}", path.display()));

    let throttle_attempts = suite["config"]["throttle_attempts"].as_u64().unwrap_or(10) as u32;
    let cases = suite["cases"].as_array().expect("cases array");
    assert!(!cases.is_empty(), "fixture has no cases");

    for case in cases {
        let name = case["name"].as_str().unwrap_or("unnamed case");
        run_case(name, case, throttle_attempts).await;
    }
}

async fn run_case(name: &str, case: &Value, throttle_attempts: u32) {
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

async fn run_step(
    case: &str,
    auth: &Auth,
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
    let path = render(step["path"].as_str().unwrap_or_default(), vars);
    let mut request = RequestData::new(method, path.clone());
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
        let Some(document) = document else {
            panic!("{case} step {}: expected JSON, got {body_text}", index + 1);
        };
        for (pointer, prefix) in prefixes {
            let value = pointer_value(document, pointer).unwrap_or_else(|| {
                panic!(
                    "{case} step {}: JSON pointer {pointer} is missing\nbody: {body_text}",
                    index + 1
                )
            });
            let prefix = prefix.as_str().unwrap_or_default();
            assert!(
                value
                    .as_str()
                    .is_some_and(|value| value.starts_with(prefix)),
                "{case} step {}: JSON pointer {pointer} = {value}, want prefix {prefix:?}",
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
        let Some(document) = document else {
            panic!("{case} step {}: capture needs JSON", index + 1);
        };
        for (name, pointer) in captures {
            let pointer = pointer.as_str().unwrap_or_default();
            let value = pointer_value(document, pointer).unwrap_or_else(|| {
                panic!(
                    "{case} step {}: capture {name}: JSON pointer {pointer} is missing\nbody: {body_text}",
                    index + 1
                )
            });
            vars.insert(name.clone(), json_scalar(value));
        }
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

fn pointer_value<'a>(value: &'a Value, pointer: &str) -> Option<&'a Value> {
    if pointer.is_empty() || pointer == "/" {
        return Some(value);
    }
    let mut current = value;
    for part in pointer.trim_start_matches('/').split('/') {
        if part.is_empty() {
            continue;
        }
        current = match current {
            Value::Object(map) => map.get(part)?,
            Value::Array(array) => array.get(part.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(current)
}

fn json_scalar(value: &Value) -> String {
    match value {
        Value::String(value) => value.clone(),
        Value::Bool(value) => value.to_string(),
        Value::Number(value) => value.to_string(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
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
