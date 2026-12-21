//! End-to-end check for Iron core in `iron dev`: startup sync, a view edit,
//! a refusal, a repair, and the read-only `get_core_state` / `get_errors`
//! tools over HTTP.
//!
//! The first two tests start a real `iron dev` process in a small temporary
//! app with a `core/` folder. The app is a tiny std-only probe crate so those
//! tests do not need a full framework build. The last test copies the real
//! `examples/core-studio` app into a temporary folder, lets `iron dev` build
//! it, and checks over HTTP that the running app serves changed behavior after
//! a core view edit.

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
        Self::start_with(app, port, |_| {})
    }

    fn start_with(app: &Path, port: u16, configure: impl FnOnce(&mut Command)) -> DevProcess {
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
    wait_for_core_for(url, ready, dev, Duration::from_secs(90))
}

fn wait_for_core_for(
    url: &str,
    ready: impl Fn(&Value) -> bool,
    dev: &DevProcess,
    timeout: Duration,
) -> Value {
    let deadline = Instant::now() + timeout;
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

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// A forward-slash path that a TOML manifest and Cargo accept on Windows
/// (canonicalize adds the `\\?\` prefix, which is stripped here).
fn manifest_path(path: &Path) -> String {
    let full = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let separator = std::path::MAIN_SEPARATOR;
    let text = full.display().to_string();
    // Windows canonical paths start with the verbatim prefix (two separators,
    // a question mark and a separator); Cargo rejects it in a manifest path.
    let prefix = format!("{separator}{separator}?{separator}");
    let text = text.strip_prefix(&prefix).unwrap_or(&text);
    text.replace(separator, "/")
}

/// Rewrite the `path = "..."` values of a manifest line. Relative paths are
/// resolved against the example folder so the temporary app, which lives
/// outside the workspace, points at the same crates.
fn adapt_manifest_line(line: &str, example: &Path) -> String {
    let Some(start) = line.find("path = \"") else {
        return line.to_string();
    };
    let value_start = start + "path = \"".len();
    let Some(offset) = line[value_start..].find('"') else {
        return line.to_string();
    };
    let value = &line[value_start..value_start + offset];
    let resolved = if Path::new(value).is_relative() {
        manifest_path(&example.join(value))
    } else {
        value.replace(std::path::MAIN_SEPARATOR, "/")
    };
    format!(
        "{}{resolved}{}",
        &line[..value_start],
        &line[value_start + offset..]
    )
}

/// Copy the real `examples/core-studio` app into `root`: everything under
/// `src/` except the generated `src/generated_core.rs` (so `iron dev` startup
/// must write it) and the `core/` folder. The example's own `Cargo.toml` is
/// adapted, not rewritten: a standalone workspace with the license it
/// inherits, the crate name `core-studio-dev-smoke`, the library name
/// `core_studio` that `src/main.rs` calls, and absolute paths for the local
/// path dependencies.
fn write_core_studio_app(repo: &Path, root: &Path) {
    let example = repo.join("examples/core-studio");
    copy_dir(&example.join("src"), &root.join("src"));
    let generated = root.join("src/generated_core.rs");
    if generated.exists() {
        std::fs::remove_file(&generated).expect("remove the copied generated_core.rs");
    }
    copy_dir(&example.join("core"), &root.join("core"));
    let manifest = std::fs::read_to_string(example.join("Cargo.toml"))
        .expect("read examples/core-studio/Cargo.toml");
    let mut adapted = String::from(
        "[workspace]\n\n[workspace.package]\nlicense = \"MIT\"\n\n[lib]\nname = \"core_studio\"\npath = \"src/lib.rs\"\n\n",
    );
    for line in manifest.lines() {
        if line.trim() == "name = \"core-studio\"" {
            adapted.push_str("name = \"core-studio-dev-smoke\"\n");
        } else {
            adapted.push_str(&adapt_manifest_line(line, &example));
            adapted.push('\n');
        }
    }
    std::fs::write(root.join("Cargo.toml"), adapted).unwrap();
    // Reuse the workspace lockfile so offline resolution picks the exact
    // crate versions that are already compiled in the shared target folder.
    let lock = repo.join("Cargo.lock");
    if lock.is_file() {
        std::fs::copy(&lock, root.join("Cargo.lock")).unwrap();
    }
}

/// The target folder where the workspace dependencies are compiled. The
/// real-app test builds there so it reuses the framework artifacts instead of
/// compiling the dependency graph again in a private folder. A relative
/// `CARGO_TARGET_DIR` is resolved against the workspace root, where cargo is
/// normally started.
fn workspace_target_dir(repo: &Path) -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .map(|dir| {
            if dir.is_absolute() {
                dir
            } else {
                repo.join(dir)
            }
        })
        .unwrap_or_else(|| repo.join("target"))
}

/// Remove the real-app test's build outputs from the shared target folder:
/// the debug binary, its dependency and fingerprint files, and any staged
/// `.iron-dev-` link left behind when the dev process tree was killed.
fn clean_shared_target(target: &Path) {
    let debug = target.join("debug");
    let Ok(entries) = std::fs::read_dir(&debug) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name.starts_with("core-studio-dev-smoke")
            || name.starts_with(".iron-dev-core-studio-dev-smoke-")
            || name.starts_with(".iron-dev-replay-core-studio-dev-smoke")
            || name.starts_with(".iron-dev-thin-core-studio-dev-smoke")
        {
            remove_entry(&entry);
        }
    }
    for folder in ["deps", "incremental", ".fingerprint", "build"] {
        let Ok(entries) = std::fs::read_dir(debug.join(folder)) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if name.starts_with("core_studio_dev_smoke-")
                || name.starts_with("core-studio-dev-smoke-")
            {
                remove_entry(&entry);
            }
        }
    }
}

fn remove_entry(entry: &std::fs::DirEntry) {
    let path = entry.path();
    if entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
        let _ = std::fs::remove_dir_all(path);
    } else {
        let _ = std::fs::remove_file(path);
    }
}

/// One HTTP/1.1 request to the app under test, retried while the app is
/// restarting or still binding its port.
fn http_request(port: u16, method: &str, path: &str, body: Option<&str>) -> (u16, String) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match try_http_request(port, method, path, body) {
            Ok(response) => return response,
            Err(error) => {
                if Instant::now() >= deadline {
                    panic!("{method} {path} on port {port} failed: {error}");
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

fn try_http_request(
    port: u16,
    method: &str,
    path: &str,
    body: Option<&str>,
) -> std::io::Result<(u16, String)> {
    let mut stream = TcpStream::connect(("127.0.0.1", port))?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let payload = body.unwrap_or("");
    let content_type = if body.is_some() {
        "Content-Type: application/json\r\n"
    } else {
        ""
    };
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAccept: application/json\r\n{content_type}Content-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    )?;
    let mut response = String::new();
    stream.read_to_string(&mut response)?;
    let (head, body) = response.split_once("\r\n\r\n").ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("malformed HTTP response: {response}"),
        )
    })?;
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("HTTP response has no status code: {head}"),
            )
        })?;
    Ok((status, body.to_string()))
}

/// Check the status of a JSON response and return its parsed body.
fn expect_json(port: u16, method: &str, path: &str, body: Option<&str>, status: u16) -> Value {
    let (actual, text) = http_request(port, method, path, body);
    assert_eq!(actual, status, "{method} {path} returned {text}");
    serde_json::from_str(&text)
        .unwrap_or_else(|error| panic!("{method} {path} did not return JSON: {error}\n{text}"))
}

#[test]
fn a_real_core_studio_app_serves_changed_behavior_after_a_core_edit() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let root = temp_dir("core-studio-app");
    let port = free_port();
    write_core_studio_app(&repo, &root);
    let target = workspace_target_dir(&repo);

    let mut dev = DevProcess::start_with(&root, port, |command| {
        // Build into the shared workspace target folder and keep the system
        // linker (the plain `cargo build` path). That path reuses the
        // dependency artifacts already cached there; the probe tests cover
        // the default fast-linker build.
        command
            .env("CARGO_TARGET_DIR", &target)
            .env("IRON_DEV_NO_FAST_LINKER", "1");
    });

    // The first build can compile the framework on a cold target folder.
    let deadline = Instant::now() + Duration::from_secs(600);
    let mut url: Option<String> = None;
    let mut built = false;
    let mut running = false;
    while !(built && running && url.is_some()) {
        let now = Instant::now();
        if now >= deadline {
            panic!(
                "timed out waiting for iron dev; built={built} running={running} url={url:?}\n{}",
                dev.log_text()
            );
        }
        let slice = (now + Duration::from_millis(500)).min(deadline);
        let Some(line) = dev.wait_for_output(slice) else {
            // Fail fast on a build or startup error instead of waiting out the
            // whole deadline while iron dev keeps watching.
            if let Some(url) = &url {
                let status = call_tool_ok(url, 50, "get_reload_status", json!({}));
                if status["building"] == false
                    && (!status["error"].is_null() || !status["runtime_error"].is_null())
                {
                    panic!(
                        "iron dev could not start the core-studio app: {status}\n{}",
                        dev.log_text()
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
            dev.child_pid = pid.trim().parse::<u32>().ok();
            running = true;
        }
    }
    let url = url.expect("iron dev prints the MCP URL");

    // The real app started from the copied core-studio core/: startup repaired
    // the generated files and the built app is serving that revision.
    let initial = wait_for_core(
        &url,
        |state| {
            state["serving"]["in_sync"] == true
                && state["serving"]["generation"].as_u64().unwrap_or(0) >= 1
        },
        &dev,
    );
    assert_eq!(initial["concepts"]["model"], "Post");
    assert_eq!(initial["last_sync"]["source"], "core/app.up");
    assert_eq!(initial["last_sync"]["ok"], true);
    assert_eq!(
        initial["concepts"]["condition"]["reject"],
        json!({ "status": 409, "message": "Published posts cannot be deleted" })
    );
    let first_revision = initial["revision"]
        .as_str()
        .expect("a revision")
        .to_string();
    let first_generation = initial["serving"]["generation"].as_u64().unwrap();
    let generated = root.join("src/generated_core.rs");
    let generated_text = std::fs::read_to_string(&generated).expect("startup generated core Rust");
    assert!(
        generated_text.contains("core_error(409, \"Published posts cannot be deleted\")"),
        "{generated_text}"
    );
    assert!(std::fs::read_to_string(root.join("src/routes.rs"))
        .unwrap()
        .contains("resources_only::<PostsController>(\"posts\""));

    // The running Iron app serves the original behavior over HTTP: create a
    // published post and the destroy guard refuses with 409.
    let (status, body) = http_request(port, "GET", "/posts", None);
    assert_eq!(status, 200, "GET /posts: {body}");
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap(), json!([]));
    let created = expect_json(
        port,
        "POST",
        "/posts",
        Some(r#"{"title":"Hello","published":true}"#),
        201,
    );
    assert_eq!(created["id"], 1);
    assert_eq!(created["title"], "Hello");
    assert_eq!(created["published"], true);
    assert_eq!(
        expect_json(port, "GET", "/posts/1", None, 200)["title"],
        "Hello"
    );
    let refused_delete = expect_json(port, "DELETE", "/posts/1", None, 409);
    assert_eq!(
        refused_delete,
        json!({ "error": "Published posts cannot be deleted" })
    );
    assert_eq!(
        expect_json(port, "GET", "/posts/1", None, 200)["title"],
        "Hello"
    );

    // Edit the Ruby view: the destroy guard now rejects with 423. `iron dev`
    // syncs the view, rebuilds the app and restarts it on a new generation.
    let view_path = root.join("core/views/blog.rb");
    let view = std::fs::read_to_string(&view_path).unwrap();
    let edited_view = view.replace(
        "return { status: 409, error: \"Published posts cannot be deleted\" }",
        "return { status: 423, error: \"Published posts are locked\" }",
    );
    assert_ne!(
        edited_view, view,
        "the core-studio destroy guard was not found in core/views/blog.rb"
    );
    std::fs::write(&view_path, &edited_view).unwrap();
    let edited = wait_for_core_for(
        &url,
        |state| {
            state["last_sync"]["source"] == "core/views/blog.rb"
                && state["last_sync"]["ok"] == true
                && state["last_sync"]["runtime_changed"] == true
                && state["serving"]["in_sync"] == true
                && state["revision"].as_str() != Some(first_revision.as_str())
        },
        &dev,
        Duration::from_secs(180),
    );
    assert_eq!(edited["serving"]["revision"], edited["revision"]);
    assert!(
        edited["serving"]["generation"].as_u64().unwrap() > first_generation,
        "{edited}"
    );
    assert_eq!(
        edited["concepts"]["condition"]["reject"],
        json!({ "status": 423, "message": "Published posts are locked" })
    );
    assert!(std::fs::read_to_string(root.join("core/app.up"))
        .unwrap()
        .contains("reject 423 \"Published posts are locked\""));
    let generated_text = std::fs::read_to_string(&generated).unwrap();
    assert!(
        generated_text.contains("core_error(423, \"Published posts are locked\")"),
        "{generated_text}"
    );

    // The rebuilt real app serves the changed behavior. The restart reset the
    // in-memory store, so create a fresh published post and check the guard.
    let (status, body) = http_request(port, "GET", "/posts", None);
    assert_eq!(status, 200, "GET /posts after the edit: {body}");
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap(), json!([]));
    let created = expect_json(
        port,
        "POST",
        "/posts",
        Some(r#"{"title":"After edit","published":true}"#),
        201,
    );
    assert_eq!(created["id"], 1);
    let locked = expect_json(port, "DELETE", "/posts/1", None, 423);
    assert_eq!(locked, json!({ "error": "Published posts are locked" }));
    assert_eq!(
        expect_json(port, "GET", "/posts/1", None, 200)["title"],
        "After edit"
    );
    let updated = expect_json(
        port,
        "PATCH",
        "/posts/1",
        Some(r#"{"title":"After edit","published":false}"#),
        200,
    );
    assert_eq!(updated["published"], false);
    let (status, body) = http_request(port, "DELETE", "/posts/1", None);
    assert_eq!(status, 204, "DELETE /posts/1: {body}");
    let missing = expect_json(port, "GET", "/posts/1", None, 404);
    assert_eq!(missing, json!({ "error": "Post not found" }));
    let errors = call_tool_ok(&url, 60, "get_errors", json!({}));
    assert_eq!(errors["errors"], json!([]), "{errors}");

    drop(dev);
    let _ = std::fs::remove_dir_all(&root);
    clean_shared_target(&target);
}
