//! End-to-end check for the read-only dev MCP bridge (card A2-12).
//!
//! This test starts a real `iron dev` process in a small temporary app, reads
//! the loopback MCP URL it prints, and calls the bridge over HTTP. The app is a
//! tiny std-only probe crate so the test does not need a full framework build;
//! its loopback listener answers `/_iron/trace` so the success path of
//! `get_request_trace` runs against the real dev process too.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "iron-dev-mcp-it-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(dir.join("src")).unwrap();
    dir
}

/// Pick one free loopback port for the probe app and the dev trace probe.
fn free_port() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind free port");
    listener.local_addr().unwrap().port()
}

fn write_probe_app(root: &Path, port: u16, trace_body: &str) {
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"devmcp-probe\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )
    .unwrap();
    let template = r###"use std::io::{Read, Write};
use std::net::TcpListener;

const TRACE: &str = r##"__TRACE__"##;

fn main() {
    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(__PORT__);
    let listener = TcpListener::bind(("127.0.0.1", port)).expect("bind the dev trace probe");
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        let mut buffer = [0u8; 4096];
        let read = stream.read(&mut buffer).unwrap_or(0);
        let request = String::from_utf8_lossy(&buffer[..read]);
        let (status, body) = if request.starts_with("GET /_iron/trace") {
            ("200 OK", TRACE)
        } else {
            ("404 Not Found", "{\"error\":\"not found\"}")
        };
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(response.as_bytes());
    }
}
"###;
    let main = template
        .replace("__PORT__", &port.to_string())
        .replace("__TRACE__", trace_body);
    std::fs::write(root.join("src/main.rs"), main).unwrap();
    std::fs::write(
        root.join("src/routes.rs"),
        "use iron::prelude::*;\nuse crate::controllers::{HomeController, PostsController};\n\npub fn draw(app: &mut Application) {\n    app.root::<HomeController>(\"index\");\n    app.resources::<PostsController>(\"posts\");\n    app.get_named::<PostsController>(\"/health\", \"health\", \"health\");\n}\n",
    )
    .unwrap();
}

struct DevProcess {
    child: Child,
    child_pid: Option<u32>,
    lines: Receiver<String>,
    log: Arc<Mutex<Vec<String>>>,
}

impl DevProcess {
    fn start(app: &Path, port: u16) -> DevProcess {
        let mut child = Command::new(env!("CARGO_BIN_EXE_iron"))
            .arg("dev")
            .current_dir(app)
            .env("IRON_MCP_PORT", "0")
            .env("PORT", port.to_string())
            .env("CARGO_TARGET_DIR", app.join("target"))
            .env("CARGO_NET_OFFLINE", "true")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn iron dev");
        let (sender, lines) = mpsc::channel();
        let log = Arc::new(Mutex::new(Vec::new()));
        if let Some(stdout) = child.stdout.take() {
            let sender = sender.clone();
            let log = Arc::clone(&log);
            std::thread::spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if let Ok(mut log) = log.lock() {
                        log.push(format!("stdout: {line}"));
                    }
                    let _ = sender.send(line);
                }
            });
        }
        if let Some(stderr) = child.stderr.take() {
            let log = Arc::clone(&log);
            std::thread::spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    if let Ok(mut log) = log.lock() {
                        log.push(format!("stderr: {line}"));
                    }
                }
            });
        }
        DevProcess {
            child,
            child_pid: None,
            lines,
            log,
        }
    }

    fn wait_for_output(&mut self, deadline: Instant) -> Option<String> {
        loop {
            if Instant::now() >= deadline {
                return None;
            }
            match self.lines.recv_timeout(Duration::from_millis(250)) {
                Ok(line) => return Some(line),
                Err(RecvTimeoutError::Timeout) => {
                    if let Ok(Some(status)) = self.child.try_wait() {
                        panic!("iron dev exited early with {status}:\n{}", self.log_text());
                    }
                }
                Err(RecvTimeoutError::Disconnected) => {
                    panic!("iron dev closed its output:\n{}", self.log_text());
                }
            }
        }
    }

    fn log_text(&self) -> String {
        self.log
            .lock()
            .map(|log| log.join("\n"))
            .unwrap_or_default()
    }
}

impl Drop for DevProcess {
    fn drop(&mut self) {
        let pid = self.child.id().to_string();
        #[cfg(windows)]
        {
            let _ = Command::new("taskkill")
                .args(["/PID", &pid, "/T", "/F"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        #[cfg(unix)]
        {
            if let Some(child_pid) = self.child_pid {
                let _ = Command::new("kill")
                    .args(["-TERM", &child_pid.to_string()])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
            let _ = Command::new("pkill")
                .args(["-TERM", "-P", &pid])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn mcp_rpc(url: &str, body: &Value) -> Value {
    let rest = url.strip_prefix("http://").expect("loopback http URL");
    let (authority, path) = rest.split_once('/').expect("host:port and MCP path");
    let path = format!("/{path}");
    let payload = body.to_string();
    let mut stream = TcpStream::connect(authority).expect("connect to dev MCP bridge");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    write!(
        stream,
        "POST {path} HTTP/1.1\r\nHost: {authority}\r\nContent-Type: application/json\r\nAccept: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (head, body) = response
        .split_once("\r\n\r\n")
        .unwrap_or_else(|| panic!("malformed HTTP response: {response}"));
    assert!(
        head.starts_with("HTTP/1.1 200 "),
        "MCP bridge returned non-200: {head}\n{body}"
    );
    serde_json::from_str(body).unwrap_or_else(|error| panic!("invalid JSON: {error}\n{body}"))
}

fn call_tool(url: &str, id: u64, name: &str, arguments: Value) -> Value {
    let response = mcp_rpc(
        url,
        &json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": { "name": name, "arguments": arguments },
        }),
    );
    let result = response["result"].clone();
    assert_eq!(result["isError"], false, "{response}");
    let text = result["content"][0]["text"].as_str().unwrap();
    let parsed: Value = serde_json::from_str(text).unwrap();
    assert_eq!(parsed, result["structuredContent"]);
    result["structuredContent"].clone()
}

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
    write_probe_app(&root, port, &trace_body);
    let mut dev = DevProcess::start(&root, port);
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut url: Option<String> = None;
    let mut built = false;
    let mut running = false;
    while !(built && running && url.is_some()) {
        let Some(line) = dev.wait_for_output(deadline) else {
            panic!(
                "timed out waiting for iron dev; built={built} running={running} url={url:?}\n{}",
                dev.log_text()
            );
        };
        if let Some(found) = line.trim().strip_prefix("MCP (read-only): ") {
            url = Some(found.to_string());
        } else if line.starts_with("Built in ") {
            built = true;
        } else if let Some(pid) = line.trim().strip_prefix("Running ") {
            dev.child_pid = pid.trim().parse::<u32>().ok();
            running = true;
        }
    }
    let url = url.expect("iron dev prints the MCP URL");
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
            "check_route"
        ]
    );
    for tool in listed["result"]["tools"].as_array().unwrap() {
        assert_eq!(tool["annotations"]["readOnlyHint"], true, "{tool}");
    }

    let mut status = Value::Null;
    let status_deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < status_deadline {
        status = call_tool(&url, 3, "get_reload_status", json!({}));
        if status["building"] == false && status["generation"].as_u64().unwrap_or(0) >= 1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(status["building"], false, "{status}");
    assert!(status["generation"].as_u64().unwrap_or(0) >= 1, "{status}");
    assert!(status["error"].is_null(), "{status}");
    assert!(status["last_build_ms"].is_number(), "{status}");

    let errors = call_tool(&url, 4, "get_errors", json!({}));
    assert_eq!(errors["errors"], json!([]), "{errors}");

    let routes = call_tool(&url, 5, "list_routes", json!({}));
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

    let matched = call_tool(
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

    let missing = call_tool(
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

    let wrong_method = call_tool(
        &url,
        8,
        "check_route",
        json!({ "method": "POST", "path": "/health" }),
    );
    assert_eq!(wrong_method["matched"], false, "{wrong_method}");

    let trace = call_tool(&url, 9, "get_request_trace", json!({}));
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

    drop(dev);
    let _ = std::fs::remove_dir_all(&root);
}
