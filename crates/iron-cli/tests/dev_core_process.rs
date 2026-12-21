//! End-to-end check for Iron core in `iron dev`: startup sync, a view edit,
//! a refusal, a repair, and the read-only `get_core_state` / `get_errors`
//! tools over HTTP.
//!
//! The test starts a real `iron dev` process in a small temporary app with a
//! `core/` folder. The app is a tiny std-only probe crate so the test does not
//! need a full framework build.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iron_up::{Language, Program};
use serde_json::{json, Value};

const BLOG_UP: &str = r#"# Core Studio: a small blog in Iron core v0.
# core/app.up is the canonical app; core/views/blog.rb is an editable Ruby view.

# A blog post.
model Post
  # Identity assigned on insert.
  field id: integer
  # Required title.
  field title: string
  # Published posts cannot be deleted.
  field published: boolean
  validate title present
end

# One REST resource: /posts.
resource posts -> PostsController

# CRUD controller for Post.
controller PostsController for Post
  # GET /posts
  action index
    list
  end
  # GET /posts/:id
  action show
    find
  end
  # POST /posts
  action create
    validate
    insert
  end
  # PATCH /posts/:id
  action update
    find
    validate
    update
  end
  # DELETE /posts/:id
  action destroy
    find
    if published is true
      reject 409 "Published posts cannot be deleted"
    else
      delete
    end
  end
end
"#;

const ROUTES: &str = "use iron::prelude::*;\n\npub fn draw(app: &mut Application) {\n    // iron:core begin\n    // iron:core end\n}\n";

fn blog_program() -> Program {
    iron_up::parse(Language::Up, BLOG_UP).unwrap()
}

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "iron-dev-core-it-{label}-{}-{}",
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
fn free_port() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind free port");
    listener.local_addr().unwrap().port()
}

fn write_probe_app(root: &Path, port: u16) {
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"devcore-probe\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )
    .unwrap();
    let template = r###"use std::io::{Read, Write};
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
"###;
    std::fs::write(
        root.join("src/main.rs"),
        template.replace("__PORT__", &port.to_string()),
    )
    .unwrap();
    std::fs::write(root.join("src/routes.rs"), ROUTES).unwrap();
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

fn call_tool_ok(url: &str, id: u64, name: &str, arguments: Value) -> Value {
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

/// Poll `get_core_state` until `ready` accepts the state.
fn wait_for_core(url: &str, ready: impl Fn(&Value) -> bool, dev: &DevProcess) -> Value {
    let deadline = Instant::now() + Duration::from_secs(90);
    let mut id = 100;
    loop {
        id += 1;
        let state = call_tool_ok(url, id, "get_core_state", json!({}));
        if ready(&state) {
            return state;
        }
        if Instant::now() >= deadline {
            panic!(
                "timed out waiting for the core state; last={state}\n{}",
                dev.log_text()
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn core_edits_are_synced_refused_and_repaired_in_a_running_iron_dev_process() {
    let root = temp_dir("process");
    let port = free_port();
    let program = blog_program();
    write_probe_app(&root, port);
    std::fs::create_dir_all(root.join("core/views")).unwrap();
    // Write the canonical forms; generated files are left for startup to repair.
    std::fs::write(
        root.join("core/app.up"),
        iron_up::up::print(&program).unwrap(),
    )
    .unwrap();
    std::fs::write(
        root.join("core/views/blog.rb"),
        iron_up::print(&program, Language::Ruby).unwrap(),
    )
    .unwrap();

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

    // Startup synced from core/app.up, repaired the missing generated file and
    // the build that is serving matches that revision.
    let initial = wait_for_core(
        &url,
        |state| {
            state["serving"]["in_sync"] == true
                && state["serving"]["generation"].as_u64().unwrap_or(0) >= 1
        },
        &dev,
    );
    assert_eq!(initial["concepts"]["model"], "Post");
    assert_eq!(initial["canonical"]["path"], "core/app.up");
    assert_eq!(
        initial["views"],
        json!([{ "path": "core/views/blog.rb", "language": "ruby" }])
    );
    assert_eq!(
        initial["generated"],
        json!(["src/generated_core.rs", "src/routes.rs#iron:core"])
    );
    assert_eq!(initial["last_sync"]["ok"], true);
    assert_eq!(initial["last_sync"]["source"], "core/app.up");
    assert!(initial["error"].is_null(), "{initial}");
    let first_revision = initial["revision"]
        .as_str()
        .expect("a revision")
        .to_string();
    assert_eq!(first_revision.len(), 12);
    assert!(
        first_revision.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "{first_revision}"
    );
    assert_eq!(initial["serving"]["revision"], first_revision.as_str());
    assert_eq!(initial["concepts"]["condition"]["reject"]["status"], 409);
    let first_generation = initial["serving"]["generation"].as_u64().unwrap();
    let generated = root.join("src/generated_core.rs");
    let generated_text = std::fs::read_to_string(&generated).unwrap();
    assert!(
        generated_text.contains("core_error(409, \"Published posts cannot be deleted\")"),
        "{generated_text}"
    );
    assert!(std::fs::read_to_string(root.join("src/routes.rs"))
        .unwrap()
        .contains("resources_only::<PostsController>(\"posts\""));
    let initial_errors = call_tool_ok(&url, 10, "get_errors", json!({}));
    assert_eq!(initial_errors["errors"], json!([]), "{initial_errors}");

    // A view edit is used as the input: it reprints core/app.up, regenerates
    // the Rust and restarts the app on a new serving generation.
    let view = std::fs::read_to_string(root.join("core/views/blog.rb"))
        .unwrap()
        .replace(
            "return { status: 409, error: \"Published posts cannot be deleted\" }",
            "return { status: 423, error: \"Published posts are locked\" }",
        );
    assert!(view.contains("status: 423"));
    std::fs::write(root.join("core/views/blog.rb"), &view).unwrap();
    let edited = wait_for_core(
        &url,
        |state| {
            state["last_sync"]["source"] == "core/views/blog.rb"
                && state["last_sync"]["ok"] == true
                && state["serving"]["in_sync"] == true
                && state["revision"].as_str() != Some(first_revision.as_str())
        },
        &dev,
    );
    let second_revision = edited["revision"].as_str().unwrap().to_string();
    assert_ne!(second_revision, first_revision);
    assert_eq!(edited["serving"]["revision"], second_revision.as_str());
    assert!(
        edited["serving"]["generation"].as_u64().unwrap() > first_generation,
        "{edited}"
    );
    assert_eq!(edited["last_sync"]["runtime_changed"], true);
    assert_eq!(edited["concepts"]["condition"]["reject"]["status"], 423);
    assert_eq!(
        edited["concepts"]["condition"]["reject"]["message"],
        "Published posts are locked"
    );
    assert!(std::fs::read_to_string(root.join("core/app.up"))
        .unwrap()
        .contains("reject 423 \"Published posts are locked\""));
    let generated_text = std::fs::read_to_string(&generated).unwrap();
    assert!(
        generated_text.contains("core_error(423, \"Published posts are locked\")"),
        "{generated_text}"
    );
    let second_generation = edited["serving"]["generation"].as_u64().unwrap();

    // A refused edit keeps the last good tree and serving state, and shows the
    // refusal with its file and line in get_core_state and get_errors.
    let canonical = std::fs::read_to_string(root.join("core/app.up")).unwrap();
    let broken = canonical.replace(
        "  action index\n    list\n",
        "  action index\n    list\n    bogus\n",
    );
    assert_ne!(broken, canonical);
    let expected_line = broken
        .lines()
        .position(|line| line.trim() == "bogus")
        .unwrap()
        + 1;
    std::fs::write(root.join("core/app.up"), &broken).unwrap();
    let refused = wait_for_core(&url, |state| !state["error"].is_null(), &dev);
    assert_eq!(refused["revision"], second_revision.as_str());
    assert_eq!(refused["serving"]["revision"], second_revision.as_str());
    assert_eq!(refused["serving"]["generation"], second_generation);
    assert_eq!(refused["serving"]["in_sync"], false);
    assert_eq!(refused["concepts"]["condition"]["reject"]["status"], 423);
    assert_eq!(refused["error"]["kind"], "core");
    assert_eq!(refused["error"]["file"], "core/app.up");
    assert_eq!(refused["error"]["line"], expected_line);
    assert_eq!(refused["last_sync"]["ok"], false);
    assert_eq!(refused["last_sync"]["source"], "core/app.up");
    let refusal_message = refused["error"]["message"].as_str().unwrap().to_string();
    assert!(
        refusal_message.starts_with("Rust-only: "),
        "{refusal_message}"
    );
    let errors = call_tool_ok(&url, 20, "get_errors", json!({}));
    let core_errors: Vec<&Value> = errors["errors"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|error| error["kind"] == "core")
        .collect();
    assert_eq!(core_errors.len(), 1, "{errors}");
    assert_eq!(
        core_errors[0]["message"],
        format!("{refusal_message} (core/app.up:{expected_line})")
    );
    // Nothing was rewritten by the refusal.
    assert_eq!(
        std::fs::read_to_string(root.join("core/app.up")).unwrap(),
        broken
    );
    assert_eq!(
        std::fs::read_to_string(root.join("core/views/blog.rb")).unwrap(),
        view
    );
    assert_eq!(std::fs::read_to_string(&generated).unwrap(), generated_text);

    // Restoring the canonical bytes is accepted again, clears the error and
    // keeps the running generation (the tree did not change).
    std::fs::write(root.join("core/app.up"), &canonical).unwrap();
    let repaired = wait_for_core(
        &url,
        |state| {
            state["error"].is_null()
                && state["serving"]["in_sync"] == true
                && state["last_sync"]["ok"] == true
        },
        &dev,
    );
    assert_eq!(repaired["revision"], second_revision.as_str());
    assert_eq!(repaired["last_sync"]["source"], "core/app.up");
    assert_eq!(repaired["last_sync"]["runtime_changed"], false);
    assert_eq!(repaired["serving"]["generation"], second_generation);
    let errors = call_tool_ok(&url, 21, "get_errors", json!({}));
    assert_eq!(errors["errors"], json!([]), "{errors}");

    drop(dev);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_failed_build_does_not_adopt_the_runtime_on_a_comment_only_core_edit() {
    let root = temp_dir("failed-build");
    let port = free_port();
    let program = blog_program();
    write_probe_app(&root, port);
    // Break the probe so the first cargo build fails.
    let main = std::fs::read_to_string(root.join("src/main.rs")).unwrap();
    let broken_main = main.replace(
        "fn main() {",
        "fn main() { let broken: u32 = \"not a number\"; let _ = broken;",
    );
    assert_ne!(broken_main, main);
    std::fs::write(root.join("src/main.rs"), &broken_main).unwrap();
    std::fs::create_dir_all(root.join("core/views")).unwrap();
    std::fs::write(
        root.join("core/app.up"),
        iron_up::up::print(&program).unwrap(),
    )
    .unwrap();
    std::fs::write(
        root.join("core/views/blog.rb"),
        iron_up::print(&program, Language::Ruby).unwrap(),
    )
    .unwrap();

    let mut dev = DevProcess::start(&root, port);
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut url: Option<String> = None;
    while url.is_none() {
        let Some(line) = dev.wait_for_output(deadline) else {
            panic!("timed out waiting for the MCP URL\n{}", dev.log_text());
        };
        if let Some(found) = line.trim().strip_prefix("MCP (read-only): ") {
            url = Some(found.to_string());
        }
    }
    let url = url.expect("iron dev prints the MCP URL");

    // The first build fails, so no child is serving.
    let status_deadline = Instant::now() + Duration::from_secs(90);
    loop {
        let status = call_tool_ok(&url, 11, "get_reload_status", json!({}));
        if status["building"] == false && !status["error"].is_null() {
            break;
        }
        if Instant::now() >= status_deadline {
            panic!(
                "the broken probe never failed to build: {status}\n{}",
                dev.log_text()
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let initial = call_tool_ok(&url, 12, "get_core_state", json!({}));
    assert_eq!(initial["serving"]["generation"], Value::Null, "{initial}");
    assert_eq!(initial["serving"]["revision"], Value::Null, "{initial}");
    assert_eq!(initial["serving"]["in_sync"], false, "{initial}");
    assert_eq!(initial["last_sync"]["ok"], true, "{initial}");
    let first_revision = initial["revision"]
        .as_str()
        .expect("a revision")
        .to_string();

    // A comment-only edit leaves the runtime alone, but with no child serving
    // there is nothing to adopt: in_sync must stay false.
    let canonical = std::fs::read_to_string(root.join("core/app.up")).unwrap();
    let edited = canonical.replace("# A blog post.", "# A blog post (comment-only edit).");
    assert_ne!(edited, canonical);
    std::fs::write(root.join("core/app.up"), &edited).unwrap();
    let comment_only = wait_for_core(
        &url,
        |state| {
            state["last_sync"]["ok"] == true
                && state["last_sync"]["source"] == "core/app.up"
                && state["last_sync"]["runtime_changed"] == false
                && state["revision"].as_str() != Some(first_revision.as_str())
        },
        &dev,
    );
    assert_eq!(comment_only["serving"]["generation"], Value::Null);
    assert_eq!(comment_only["serving"]["revision"], Value::Null);
    assert_eq!(comment_only["serving"]["in_sync"], false, "{comment_only}");
    let comment_revision = comment_only["revision"].as_str().unwrap().to_string();
    let errors = call_tool_ok(&url, 13, "get_errors", json!({}));
    assert!(
        errors["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|error| error["kind"] == "build"),
        "{errors}"
    );

    // Fixing the probe lets the build succeed; the new generation serves the
    // comment-only revision and in_sync becomes true.
    let fixed = std::fs::read_to_string(root.join("src/main.rs"))
        .unwrap()
        .replace(
            "fn main() { let broken: u32 = \"not a number\"; let _ = broken;",
            "fn main() {",
        );
    assert_eq!(fixed, main);
    std::fs::write(root.join("src/main.rs"), &fixed).unwrap();
    let serving = wait_for_core(
        &url,
        |state| {
            state["serving"]["in_sync"] == true
                && state["serving"]["generation"].as_u64().unwrap_or(0) >= 1
                && state["last_sync"]["ok"] == true
        },
        &dev,
    );
    assert_eq!(serving["revision"], comment_revision.as_str());
    assert_eq!(serving["serving"]["revision"], comment_revision.as_str());
    assert!(serving["serving"]["generation"].as_u64().unwrap() >= 1);
    assert!(serving["error"].is_null(), "{serving}");

    drop(dev);
    let _ = std::fs::remove_dir_all(&root);
}
