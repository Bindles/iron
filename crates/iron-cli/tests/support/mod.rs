//! Shared harness for the real-process `iron dev` tests
//! (`dev_core_process.rs` and `dev_mcp_process.rs`): temporary app folders,
//! the std-only probe crate, the `iron dev` process wrapper and the read-only
//! MCP client.
//!
//! Each test file uses a subset of these helpers.
#![allow(dead_code)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// The `src/routes.rs` stub for a probe app with a `core/` folder: the
/// `iron:core` markers are there so core sync can write the generated block.
const CORE_ROUTES: &str = "use iron::prelude::*;\n\npub fn draw(app: &mut Application) {\n    // iron:core begin\n    // iron:core end\n}\n";

/// The `src/routes.rs` stub for the dev MCP probe app: two controllers so
/// `list_routes` and `check_route` have routes to report and match.
const MCP_ROUTES: &str = "use iron::prelude::*;\nuse crate::controllers::{HomeController, PostsController};\n\npub fn draw(app: &mut Application) {\n    app.root::<HomeController>(\"index\");\n    app.resources::<PostsController>(\"posts\");\n    app.get_named::<PostsController>(\"/health\", \"health\", \"health\");\n}\n";

/// Create a temporary app folder with `src/` for a dev-process test.
pub fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "iron-dev-it-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(dir.join("src")).unwrap();
    dir
}

/// Pick one free loopback port for the probe app.
pub fn free_port() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind free port");
    listener.local_addr().unwrap().port()
}

/// Write a tiny std-only probe crate named `package` that listens on loopback
/// with `PORT` or `port`. Without `trace` it answers every request with
/// `200 ok` and `src/routes.rs` holds the `iron:core` marker stub. With a
/// schema-1 trace body it answers `GET /_iron/trace` with that JSON and other
/// requests with `404`, so `get_request_trace` has a real source.
pub fn write_probe_app(root: &Path, package: &str, port: u16, trace: Option<&str>) {
    std::fs::write(
        root.join("Cargo.toml"),
        format!(
            "[package]\nname = \"{package}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n"
        ),
    )
    .unwrap();
    let template = if trace.is_some() {
        r###"use std::io::{Read, Write};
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
"###
    } else {
        r###"use std::io::{Read, Write};
use std::net::TcpListener;

fn main() {
    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(__PORT__);
    let listener = TcpListener::bind(("127.0.0.1", port)).expect("bind the core probe");
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        let mut buffer = [0u8; 4096];
        let _ = stream.read(&mut buffer);
        let body = "ok";
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(response.as_bytes());
    }
}
"###
    };
    let main = template
        .replace("__PORT__", &port.to_string())
        .replace("__TRACE__", trace.unwrap_or(""));
    std::fs::write(root.join("src/main.rs"), main).unwrap();
    std::fs::write(
        root.join("src/routes.rs"),
        if trace.is_some() {
            MCP_ROUTES
        } else {
            CORE_ROUTES
        },
    )
    .unwrap();
}

/// A running `iron dev` process with its output lines and full log.
pub struct DevProcess {
    child: Child,
    child_pid: Option<u32>,
    lines: Receiver<String>,
    log: Arc<Mutex<Vec<String>>>,
}

impl DevProcess {
    /// Start `iron dev` in `app` with the app port from `PORT`, an ephemeral
    /// MCP port, an in-memory core store (`IRON_CORE_DATA` is removed) and a
    /// private `target` folder unless `configure` changes it.
    pub fn start(app: &Path, port: u16) -> DevProcess {
        Self::start_with(app, port, |_| {})
    }

    pub fn start_with(app: &Path, port: u16, configure: impl FnOnce(&mut Command)) -> DevProcess {
        let mut command = Command::new(env!("CARGO_BIN_EXE_iron"));
        command
            .arg("dev")
            .current_dir(app)
            .env("IRON_MCP_PORT", "0")
            .env("PORT", port.to_string())
            .env("HOST", "127.0.0.1")
            .env_remove("IRON_CORE_DATA")
            .env("CARGO_TARGET_DIR", app.join("target"))
            .env("CARGO_NET_OFFLINE", "true")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        configure(&mut command);
        let mut child = command.spawn().expect("spawn iron dev");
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

    /// Wait for the next stdout line. Returns `None` after `deadline`; panics
    /// when the process exits or closes its output first.
    pub fn wait_for_output(&mut self, deadline: Instant) -> Option<String> {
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

    /// The captured stdout and stderr lines, for failure messages.
    pub fn log_text(&self) -> String {
        self.log
            .lock()
            .map(|log| log.join("\n"))
            .unwrap_or_default()
    }

    /// Wait for the `MCP (read-only): <url>` line that `iron dev` prints
    /// before the first build starts.
    pub fn wait_for_mcp_url(&mut self, timeout: Duration) -> String {
        let deadline = Instant::now() + timeout;
        let mut url: Option<String> = None;
        while url.is_none() {
            let Some(line) = self.wait_for_output(deadline) else {
                panic!("timed out waiting for the MCP URL\n{}", self.log_text());
            };
            if let Some(found) = line.trim().strip_prefix("MCP (read-only): ") {
                url = Some(found.to_string());
            }
        }
        url.expect("iron dev prints the MCP URL")
    }

    /// Wait for the MCP URL, the first finished build (`Built in <ms>`) and
    /// the running child (`Running <pid>`). A build or runtime error that
    /// stops the dev loop fails the wait at once instead of at the timeout.
    pub fn wait_for_startup(&mut self, timeout: Duration) -> String {
        let deadline = Instant::now() + timeout;
        let mut url: Option<String> = None;
        let mut built = false;
        let mut running = false;
        while !(built && running && url.is_some()) {
            let now = Instant::now();
            if now >= deadline {
                panic!(
                    "timed out waiting for iron dev; built={built} running={running} url={url:?}\n{}",
                    self.log_text()
                );
            }
            let slice = (now + Duration::from_millis(500)).min(deadline);
            let Some(line) = self.wait_for_output(slice) else {
                // Fail fast on a build or startup error instead of waiting out
                // the whole deadline while iron dev keeps watching.
                if let Some(url) = &url {
                    let status = call_tool_ok(url, 50, "get_reload_status", json!({}));
                    if status["building"] == false
                        && (!status["error"].is_null() || !status["runtime_error"].is_null())
                    {
                        panic!(
                            "iron dev could not start the app: {status}\n{}",
                            self.log_text()
                        );
                    }
                }
                continue;
            };
            if let Some(found) = line.trim().strip_prefix("MCP (read-only): ") {
                url = Some(found.to_string());
            } else if line.starts_with("Built in ") {
                built = true;
            } else if let Some(pid) = line.trim().strip_prefix("Running ") {
                self.child_pid = pid.trim().parse::<u32>().ok();
                running = true;
            }
        }
        url.expect("iron dev prints the MCP URL")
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

/// POST one JSON body to the dev MCP bridge URL and parse the JSON answer.
pub fn mcp_rpc(url: &str, body: &Value) -> Value {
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

/// Call one read-only MCP tool, check the error flag and the text/structured
/// parity, and return the structured content.
pub fn call_tool_ok(url: &str, id: u64, name: &str, arguments: Value) -> Value {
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
