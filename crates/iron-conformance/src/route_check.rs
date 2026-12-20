//! Shared static route-check contract for fixture spec v10 and `iron dev`'s
//! `check_route` tool.
//!
//! [`ROUTE_CHECK_ROUTES`] is the single route table for the Rust conformance
//! fixture and mirrors the `route_check.routes` list in
//! `conformance/fixture/spec.json`. [`normalize_method`], [`normalize_path`]
//! and [`match_route`] are the single Rust implementation used by the fixture
//! endpoint and the dev MCP bridge. The shared HTTP case
//! `conformance/cases/http/route_check.json` is the executable contract: both
//! fixtures run it over HTTP and the bridge runs its matcher against the same
//! expected results in `crates/iron-cli/src/dev/mcp.rs`. The Go fixture keeps
//! its own Go matcher and is checked by the same HTTP case.

use std::collections::BTreeMap;

/// The static route table `GET /__conformance/route-check` checks against.
///
/// This matches `route_check.routes` in fixture spec v10 in order.
pub const ROUTE_CHECK_ROUTES: &[(&str, &str)] = &[
    ("GET", "/posts"),
    ("POST", "/posts"),
    ("GET", "/posts/:id"),
    ("PATCH", "/posts/:id"),
    ("DELETE", "/posts/:id"),
    ("POST", "/files"),
    ("GET", "/files/:id"),
    ("GET", "/storage/blobs/*"),
    ("PUT", "/storage/blobs/*"),
    ("DELETE", "/storage/blobs/*"),
    ("GET", "/flags"),
    ("PUT", "/flags/:name"),
    ("GET", "/flags/:name/evaluate"),
    ("GET", "/webhooks/endpoints"),
    ("*", "/auth/*"),
    ("*", "/admin/auth/*"),
];

/// Normalize a route-check method: trim, upper-case and require ASCII letters
/// or hyphens.
pub fn normalize_method(raw: &str) -> Result<String, &'static str> {
    let method = raw.trim().to_ascii_uppercase();
    if method.is_empty()
        || !method
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte == b'-')
    {
        return Err("invalid route-check method");
    }
    Ok(method)
}

/// Normalize a route-check path: trim, require a leading `/`, drop a fragment
/// and query string, and remove trailing slashes.
pub fn normalize_path(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if !trimmed.starts_with('/') {
        return Err("route-check path must start with /");
    }
    let without_fragment = trimmed.split('#').next().unwrap_or(trimmed);
    let without_query = without_fragment
        .split('?')
        .next()
        .unwrap_or(without_fragment);
    let mut path = without_query.to_string();
    while path.len() > 1 && path.ends_with('/') {
        path.pop();
    }
    Ok(path)
}

/// Match one normalized pattern (`/posts/:id`, `/files/*path`) against one
/// normalized path and return the captured parameters.
///
/// `:name` captures one non-empty segment; `*name` or `*` captures the
/// remaining one or more non-empty segments under `name` (or `wildcard` for a
/// bare `*`).
pub fn match_route(pattern: &str, path: &str) -> Option<BTreeMap<String, String>> {
    let pattern_segments = segments(pattern);
    let path_segments = segments(path);
    let mut params = BTreeMap::new();
    let mut path_index = 0usize;
    for segment in &pattern_segments {
        if let Some(name) = segment.strip_prefix(':') {
            let name = name.split('(').next().unwrap_or(name);
            if name.is_empty() || path_index >= path_segments.len() {
                return None;
            }
            let value = path_segments[path_index];
            if value.is_empty() {
                return None;
            }
            params.insert(name.to_string(), value.to_string());
            path_index += 1;
        } else if let Some(name) = segment.strip_prefix('*') {
            let rest = path_segments[path_index..].join("/");
            if rest.is_empty() {
                return None;
            }
            let name = name.trim_start_matches('*');
            let name = if name.is_empty() { "wildcard" } else { name };
            params.insert(name.to_string(), rest);
            path_index = path_segments.len();
        } else {
            if path_index >= path_segments.len() || path_segments[path_index] != *segment {
                return None;
            }
            path_index += 1;
        }
    }
    (path_index == path_segments.len()).then_some(params)
}

/// Split a normalized path into segments. `/` has no segments.
fn segments(path: &str) -> Vec<&str> {
    let stripped = path.trim_start_matches('/');
    if stripped.is_empty() {
        Vec::new()
    } else {
        stripped.trim_end_matches('/').split('/').collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use percent_encoding::percent_decode_str;
    use serde_json::{json, Value};

    const SPEC: &str = include_str!("../../../conformance/fixture/spec.json");
    const CASE: &str = include_str!("../../../conformance/cases/http/route_check.json");

    fn decode(value: &str) -> String {
        let replaced = value.replace('+', " ");
        percent_decode_str(&replaced)
            .decode_utf8_lossy()
            .into_owned()
    }

    fn query(target: &str) -> BTreeMap<String, String> {
        let mut fields = BTreeMap::new();
        let Some((_, raw)) = target.split_once('?') else {
            return fields;
        };
        for pair in raw.split('&').filter(|pair| !pair.is_empty()) {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            fields.insert(decode(key), decode(value));
        }
        fields
    }

    #[test]
    fn route_table_matches_fixture_spec_routes_in_order() {
        let spec: Value = serde_json::from_str(SPEC).unwrap();
        let rows: Vec<(String, String)> = spec["route_check"]["routes"]
            .as_array()
            .expect("spec route_check.routes")
            .iter()
            .map(|route| {
                (
                    route["method"].as_str().unwrap().to_string(),
                    route["path"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        let shared: Vec<(String, String)> = ROUTE_CHECK_ROUTES
            .iter()
            .map(|(method, path)| ((*method).to_string(), (*path).to_string()))
            .collect();
        assert_eq!(shared, rows);
    }

    #[test]
    fn shared_matcher_satisfies_every_route_check_contract_step() {
        let case: Value = serde_json::from_str(CASE).unwrap();
        let mut checked = 0usize;
        for step in case["steps"].as_array().unwrap() {
            let status = step["then"]["status"].as_u64().unwrap();
            let target = step["when"]["path"].as_str().unwrap();
            let fields = query(target);
            if status == 400 {
                assert!(
                    !fields.contains_key("method") || !fields.contains_key("path"),
                    "400 step must omit method or path: {target}"
                );
                continue;
            }
            assert_eq!(status, 200, "{target}");
            let method = normalize_method(fields.get("method").unwrap()).unwrap();
            let path = normalize_path(fields.get("path").unwrap()).unwrap();
            let matched = ROUTE_CHECK_ROUTES
                .iter()
                .find(|(route_method, pattern)| {
                    (*route_method == "*" || route_method.eq_ignore_ascii_case(&method))
                        && match_route(pattern, &path).is_some()
                })
                .map(|(route_method, pattern)| {
                    (
                        *route_method,
                        *pattern,
                        match_route(pattern, &path).unwrap(),
                    )
                });
            let actual = match matched {
                Some((_, pattern, params)) => json!({
                    "matched": true,
                    "method": method,
                    "path": path,
                    "route": pattern,
                    "params": params,
                    "reason": Value::Null,
                }),
                None => json!({
                    "matched": false,
                    "method": method,
                    "path": path,
                    "route": Value::Null,
                    "params": {},
                    "reason": format!("no route matches {method} {path}"),
                }),
            };
            assert_eq!(
                actual, step["then"]["body"]["json"],
                "shared matcher drift for {target}"
            );
            checked += 1;
        }
        assert_eq!(checked, 7, "expected seven 200 contract steps");
    }
}
