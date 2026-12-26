//! End-to-end check for the read-only dev MCP bridge (card A2-12).
//!
//! This test starts a real `iron dev` process in a small temporary app, reads
//! the loopback MCP URL it prints, and calls the bridge over HTTP. The app is a
//! tiny std-only probe crate so the test does not need a full framework build;
//! its loopback listener answers `/_iron/trace` so the success path of
//! `get_request_trace` runs against the real dev process too.
//!
//! The shared dev-process harness (probe crate, `iron dev` wrapper and MCP
//! client) is in `tests/support/mod.rs`.

mod support;

use std::time::{Duration, Instant};

use serde_json::{json, Value};
use support::{call_tool_ok, free_port, mcp_rpc, temp_dir, write_probe_app, DevProcess};

#[test]
fn a_running_iron_dev_process_serves_the_read_only_mcp_bridge() {
    let root = temp_dir("process");
    let port = free_port();
    let mut app_trace = iron_trace::Trace::new(
        "req-dev-process",
        "GET",
        "/posts/42",
        "2026-12-15T00:00:00.000Z",
    )
    .with_route("/posts/:id");
    app_trace.push(
        iron_trace::Event::new(iron_trace::Phase::Response, "send", 0.0, 0.5)
            .with_data("bytes", json!(42)),
    );
    app_trace.finish(200, 0.5);
    let trace_body = app_trace.to_json().unwrap();
    write_probe_app(&root, "devmcp-probe", port, Some(&trace_body));
    let mut dev = DevProcess::start(&root, port);
    let url = dev.wait_for_startup(Duration::from_secs(120));
    assert!(url.starts_with("http://127.0.0.1:"), "{url}");
    assert!(url.ends_with("/mcp"), "{url}");

    let initialized = mcp_rpc(
        &url,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "dev-mcp-process-test", "version": "1" }
            }
        }),
    );
    assert_eq!(initialized["result"]["serverInfo"]["name"], "iron-dev-mcp");
    assert_eq!(
        initialized["result"]["capabilities"]["tools"]["listChanged"],
        false
    );

    let listed = mcp_rpc(
        &url,
        &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }),
    );
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .expect("tools list")
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "get_reload_status",
            "get_errors",
            "get_core_state",
            "get_request_trace",
            "list_routes",
            "check_route",
            "get_core_openapi",
            "preview_core_edit"
        ]
    );
    for tool in listed["result"]["tools"].as_array().unwrap() {
        assert_eq!(tool["annotations"]["readOnlyHint"], true, "{tool}");
    }

    let mut status = Value::Null;
    let status_deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < status_deadline {
        status = call_tool_ok(&url, 3, "get_reload_status", json!({}));
        if status["building"] == false && status["generation"].as_u64().unwrap_or(0) >= 1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(status["building"], false, "{status}");
    assert!(status["generation"].as_u64().unwrap_or(0) >= 1, "{status}");
    assert!(status["error"].is_null(), "{status}");
    assert!(status["last_build_ms"].is_number(), "{status}");

    let errors = call_tool_ok(&url, 4, "get_errors", json!({}));
    assert_eq!(errors["errors"], json!([]), "{errors}");

    let routes = call_tool_ok(&url, 5, "list_routes", json!({}));
    assert_eq!(routes["source"], "src/routes.rs");
    assert_eq!(routes["scan"], "static");
    let route_list = routes["routes"].as_array().expect("routes array");
    assert_eq!(routes["count"].as_u64().unwrap() as usize, route_list.len());
    assert!(
        route_list
            .iter()
            .any(|route| route["path"] == "/posts/:id" && route["method"] == "GET"),
        "{routes}"
    );

    let matched = call_tool_ok(
        &url,
        6,
        "check_route",
        json!({ "method": "get", "path": "/posts/42/?draft=1" }),
    );
    assert_eq!(matched["matched"], true, "{matched}");
    assert_eq!(matched["method"], "GET");
    assert_eq!(matched["path"], "/posts/42");
    assert_eq!(matched["route"]["path"], "/posts/:id");
    assert_eq!(matched["route"]["controller"], "PostsController");
    assert_eq!(matched["params"], json!({ "id": "42" }));
    assert!(matched["reason"].is_null(), "{matched}");

    let missing = call_tool_ok(
        &url,
        7,
        "check_route",
        json!({ "method": "GET", "path": "/missing" }),
    );
    assert_eq!(missing["matched"], false, "{missing}");
    assert!(missing["route"].is_null());
    assert_eq!(missing["params"], json!({}));
    assert_eq!(
        missing["reason"],
        "no route matches GET /missing in src/routes.rs"
    );

    let wrong_method = call_tool_ok(
        &url,
        8,
        "check_route",
        json!({ "method": "POST", "path": "/health" }),
    );
    assert_eq!(wrong_method["matched"], false, "{wrong_method}");

    let trace = call_tool_ok(&url, 9, "get_request_trace", json!({}));
    assert_eq!(trace["request_id"], "req-dev-process", "{trace}");
    assert_eq!(trace["method"], "GET", "{trace}");
    assert_eq!(trace["route"], "/posts/:id", "{trace}");
    assert_eq!(trace["status"], 200, "{trace}");

    // An app without core/ reports core_unavailable from get_core_state.
    let core = mcp_rpc(
        &url,
        &json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": { "name": "get_core_state", "arguments": {} }
        }),
    );
    assert_eq!(core["result"]["isError"], true, "{core}");
    assert_eq!(
        core["result"]["structuredContent"]["error"],
        "core_unavailable"
    );
    let openapi = mcp_rpc(
        &url,
        &json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": { "name": "get_core_openapi", "arguments": {} }
        }),
    );
    assert_eq!(openapi["result"]["isError"], true, "{openapi}");
    assert_eq!(
        openapi["result"]["structuredContent"]["error"],
        "core_unavailable"
    );
    let preview = mcp_rpc(
        &url,
        &json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": {
                "name": "preview_core_edit",
                "arguments": { "language": "up", "source": "" }
            }
        }),
    );
    assert_eq!(preview["result"]["isError"], true, "{preview}");
    assert_eq!(
        preview["result"]["structuredContent"]["error"],
        "core_unavailable"
    );

    drop(dev);
    let _ = std::fs::remove_dir_all(&root);
}
