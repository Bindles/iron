//! `iron smoke`: build and boot the app, then check its HTTP surface.
//!
//! The command is local-only. It runs `cargo build`, starts the built binary
//! on a free loopback port with a temporary `IRON_DATABASE` file, and checks
//! `GET /`, `GET /health`, `GET /ready` and one concrete application route.
//! A core app (one with `core/app.up`) has no root page: smoke gives it a
//! temporary `IRON_CORE_DATA` store and checks `GET /<segment>` for every
//! resource, the JSON array body and the `x-iron-core-revision` header, then
//! runs the full `iron core verify` behavior script against the running app.
//! A failure returns a plain error so `--json` uses the stable CLI envelope.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const STARTUP_TIMEOUT: Duration = Duration::from_secs(60);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

/// Run `iron smoke` in `root`.
pub fn run(root: &Path) -> Result<u8, String> {
    let missing = || "no application here; run `iron smoke` inside an application".to_string();
    let root = root.canonicalize().map_err(|_| missing())?;
    if !root.join("Cargo.toml").is_file() {
        return Err("no Cargo.toml here; run `iron smoke` inside an application".to_string());
    }
    if !root.join("src/main.rs").is_file() {
        return Err("no src/main.rs here; run `iron smoke` inside an application".to_string());
    }
    let name = crate::deploy::package_name(&root)?;
    let executable = build(&root)?;
    let route = discover_route(&root);
    let core = discover_core(&root)?;
    let port = free_port()?;
    let database = temp_database_path(&name);
    // A core store lives in its own temporary folder so the smoke run never
    // touches a real store and cleanup also removes lock and temp files.
    let core_store = core.as_ref().map(|_| temp_core_dir(&name));

    println!("Smoke: starting {name} on http://127.0.0.1:{port}");
    let mut command = Command::new(&executable);
    command
        .current_dir(&root)
        .env("HOST", "127.0.0.1")
        .env("PORT", port.to_string())
        .env("IRON_ENV", "production")
        .env("IRON_DATABASE", &database)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let (Some(core), Some(dir)) = (&core, &core_store) {
        std::fs::create_dir_all(dir)
            .map_err(|error| format!("could not create the smoke core store folder: {error}"))?;
        let data = if core.multi {
            dir.clone()
        } else {
            dir.join("core.json")
        };
        command.env("IRON_CORE_DATA", data);
    }
    let child = command
        .spawn()
        .map_err(|error| format!("could not start {}: {error}", executable.display()))?;
    let mut app = AppProcess {
        child,
        exited: false,
    };

    let result = run_checks(&mut app, &root, port, &route, core.as_ref());
    let logs = app.stop_and_logs();
    let _ = std::fs::remove_file(&database);
    let _ = std::fs::remove_file(format!("{}.tmp", database.display()));
    if let Some(dir) = &core_store {
        let _ = std::fs::remove_dir_all(dir);
    }

    match result {
        Ok(lines) => {
            for line in &lines {
                println!("  ok  {line}");
            }
            println!("Smoke passed: {} checks.", lines.len());
            Ok(0)
        }
        Err(message) => Err(with_app_output(message, &logs)),
    }
}

/// A built child process, always stopped and reaped when dropped.
struct AppProcess {
    child: Child,
    exited: bool,
}

impl AppProcess {
    fn try_wait(&mut self) -> Result<Option<std::process::ExitStatus>, String> {
        self.child
            .try_wait()
            .map_err(|error| format!("could not check the application: {error}"))
    }

    fn stop_and_logs(&mut self) -> String {
        if !self.exited {
            let _ = self.child.kill();
            let _ = self.child.wait();
            self.exited = true;
        }
        let mut output = String::new();
        if let Some(mut stdout) = self.child.stdout.take() {
            let mut text = String::new();
            let _ = stdout.read_to_string(&mut text);
            output.push_str(&text);
        }
        if let Some(mut stderr) = self.child.stderr.take() {
            let mut text = String::new();
            let _ = stderr.read_to_string(&mut text);
            if !text.trim().is_empty() {
                if !output.is_empty() {
                    output.push('\n');
                }
                output.push_str(&text);
            }
        }
        output
    }
}

impl Drop for AppProcess {
    fn drop(&mut self) {
        if !self.exited {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// What a core app must answer in `iron smoke`.
#[derive(Debug)]
struct CoreApp {
    /// The `x-iron-core-revision` value every JSON answer must carry.
    revision: String,
    /// One resource segment per unit, for example `posts`.
    segments: Vec<String>,
    /// True when the store is a folder of `<segment>.json` files.
    multi: bool,
}

fn discover_core(root: &Path) -> Result<Option<CoreApp>, String> {
    let path = root.join("core/app.up");
    if !path.is_file() {
        return Ok(None);
    }
    let source = std::fs::read_to_string(&path)
        .map_err(|error| format!("could not read core/app.up: {error}"))?;
    let program = iron_up::parse(iron_up::Language::Up, &source)
        .map_err(|error| format!("core/app.up is not a valid core app: {}", error.message()))?;
    program
        .validate()
        .map_err(|error| format!("core/app.up is not a valid core app: {}", error.message()))?;
    let revision = iron_up::revision(&program)
        .map_err(|error| format!("core/app.up is not a valid core app: {}", error.message()))?;
    Ok(Some(CoreApp {
        revision,
        segments: program
            .units
            .iter()
            .map(|unit| unit.resource.segment.clone())
            .collect(),
        multi: program.units.len() > 1,
    }))
}

fn run_checks(
    app: &mut AppProcess,
    root: &Path,
    port: u16,
    route: &(String, String),
    core: Option<&CoreApp>,
) -> Result<Vec<String>, String> {
    wait_for_startup(app, port)?;
    let mut lines = Vec::new();

    // A core app is a JSON API with no root page; its resource routes are
    // checked below instead.
    if core.is_none() {
        let root = http_get(port, "/", REQUEST_TIMEOUT)?;
        if !(200..=399).contains(&root.status) {
            return Err(format!(
                "GET / returned {} (expected 2xx or 3xx)",
                root.status
            ));
        }
        lines.push(format!("GET /  {}", root.status));
    }

    for path in ["/health", "/ready"] {
        let response = http_get(port, path, REQUEST_TIMEOUT)?;
        if response.status != 200 {
            return Err(format!(
                "GET {path} returned {} (expected 200): {}",
                response.status,
                snippet(&response.body)
            ));
        }
        if !response.body.contains("\"status\":\"healthy\"") {
            return Err(format!(
                "GET {path} did not report a healthy status: {}",
                snippet(&response.body)
            ));
        }
        lines.push(format!("GET {path}  {} healthy", response.status));
    }

    let (method, path) = route;
    let response = http_get(port, path, REQUEST_TIMEOUT)?;
    if !(200..=399).contains(&response.status) {
        return Err(format!(
            "route {method} {path} returned {} (expected 2xx or 3xx)",
            response.status
        ));
    }
    lines.push(format!("route {method} {path}  {}", response.status));

    if let Some(core) = core {
        for segment in &core.segments {
            let path = format!("/{segment}");
            let response = http_get(port, &path, REQUEST_TIMEOUT)?;
            if response.status != 200 {
                return Err(format!(
                    "GET {path} returned {} (expected 200): {}",
                    response.status,
                    snippet(&response.body)
                ));
            }
            let body: serde_json::Value =
                serde_json::from_str(&response.body).map_err(|error| {
                    format!(
                        "GET {path} did not return JSON: {error}: {}",
                        snippet(&response.body)
                    )
                })?;
            if !body.is_array() {
                return Err(format!(
                    "GET {path} did not return a JSON array: {}",
                    snippet(&response.body)
                ));
            }
            match response.header("x-iron-core-revision") {
                Some(value) if value == core.revision => {}
                Some(value) => {
                    return Err(format!(
                        "GET {path} returned x-iron-core-revision {value}, expected {}",
                        core.revision
                    ));
                }
                None => {
                    return Err(format!(
                        "GET {path} has no x-iron-core-revision header (expected {})",
                        core.revision
                    ));
                }
            }
            lines.push(format!(
                "GET {path}  {} json, revision {}",
                response.status, core.revision
            ));
        }
        // Replay the whole behavior script (create, validation, guards, update,
        // pagination, destroy) against the running app, as `iron core verify`
        // does. The store is the smoke run's temporary folder.
        let base = format!("http://127.0.0.1:{port}");
        let steps = crate::core::verify::verify_against(root, &base)
            .map_err(|message| format!("core verify failed: {message}"))?;
        lines.push(format!(
            "core verify  {} steps match core/app.up, revision {}",
            steps.len(),
            core.revision
        ));
    }
    Ok(lines)
}

fn wait_for_startup(app: &mut AppProcess, port: u16) -> Result<(), String> {
    let deadline = Instant::now() + STARTUP_TIMEOUT;
    loop {
        if let Some(status) = app.try_wait()? {
            app.exited = true;
            return Err(format!(
                "the application exited before it answered /health (status {status})"
            ));
        }
        if http_get(port, "/health", Duration::from_millis(600)).is_ok() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "the application did not answer on http://127.0.0.1:{port}/health within {}s",
                STARTUP_TIMEOUT.as_secs()
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

struct HttpResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl HttpResponse {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

fn http_get(port: u16, path: &str, timeout: Duration) -> Result<HttpResponse, String> {
    let address = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = TcpStream::connect_timeout(&address, timeout)
        .map_err(|error| format!("could not connect to 127.0.0.1:{port}: {error}"))?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|error| format!("could not set the read timeout: {error}"))?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|error| format!("could not set the write timeout: {error}"))?;
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAccept: */*\r\nConnection: close\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|error| format!("could not send GET {path}: {error}"))?;
    let mut bytes = Vec::new();
    stream
        .read_to_end(&mut bytes)
        .map_err(|error| format!("could not read GET {path}: {error}"))?;
    let text = String::from_utf8_lossy(&bytes);
    let (head, body) = text
        .split_once("\r\n\r\n")
        .or_else(|| text.split_once("\n\n"))
        .unwrap_or((&text, ""));
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|value| value.parse::<u16>().ok())
        .ok_or_else(|| format!("GET {path} returned an invalid HTTP response"))?;
    let mut headers = Vec::new();
    for line in head.lines().skip(1) {
        if let Some((key, value)) = line.split_once(':') {
            headers.push((key.trim().to_string(), value.trim().to_string()));
        }
    }
    Ok(HttpResponse {
        status,
        headers,
        body: body.to_string(),
    })
}

fn build(root: &Path) -> Result<PathBuf, String> {
    println!("Smoke: building application...");
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .args(["build", "--message-format=json-render-diagnostics"])
        .current_dir(root)
        .output()
        .map_err(|error| format!("could not run `cargo build`: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "`cargo build` failed ({}):\n{}",
            output.status,
            tail(&stderr, 4000)
        ));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut executable: Option<PathBuf> = None;
    for line in stdout.lines() {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
            continue;
        };
        if value.get("reason").and_then(|value| value.as_str()) != Some("compiler-artifact") {
            continue;
        }
        let Some(path) = value.get("executable").and_then(|value| value.as_str()) else {
            continue;
        };
        let is_binary = value
            .pointer("/target/kind")
            .and_then(|value| value.as_array())
            .map(|kinds| kinds.iter().any(|kind| kind.as_str() == Some("bin")))
            .unwrap_or(false);
        if is_binary {
            executable = Some(PathBuf::from(path));
        }
    }
    if let Some(path) = executable {
        if path.is_file() {
            return Ok(path);
        }
    }

    let name = crate::deploy::package_name(root)?;
    let target_dir = match std::env::var_os("CARGO_TARGET_DIR") {
        Some(value) => {
            let path = PathBuf::from(value);
            if path.is_absolute() {
                path
            } else {
                root.join(path)
            }
        }
        None => root.join("target"),
    };
    let candidate = target_dir
        .join("debug")
        .join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    if candidate.is_file() {
        return Ok(candidate);
    }
    Err("`cargo build` finished but no binary artifact was found; does Cargo.toml define a binary target?".to_string())
}

/// Pick one concrete GET route from `src/routes.rs`; fall back to `/`.
fn discover_route(root: &Path) -> (String, String) {
    let source = std::fs::read_to_string(root.join("src/routes.rs")).unwrap_or_default();
    for row in crate::project::scan(&source) {
        if row.method == "GET"
            && row.path.starts_with('/')
            && !row.path.contains(':')
            && !row.path.contains('*')
            && !row.path.contains('{')
            && !matches!(row.path.as_str(), "/" | "/health" | "/ready")
        {
            return (row.method, row.path);
        }
    }
    ("GET".to_string(), "/".to_string())
}

fn free_port() -> Result<u16, String> {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|error| format!("could not reserve a loopback port: {error}"))?;
    let port = listener
        .local_addr()
        .map_err(|error| format!("could not read the reserved port: {error}"))?
        .port();
    drop(listener);
    Ok(port)
}

/// A fresh temporary folder for the smoke core store. It sits at a unique
/// path so parallel smoke runs and earlier leftovers never collide.
fn temp_core_dir(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "iron-smoke-{name}-{}-{}-core",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ))
}

fn temp_database_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "iron-smoke-{name}-{}-{}.json",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ))
}

fn snippet(text: &str) -> String {
    let text = text.trim();
    let short: String = text.chars().take(160).collect();
    if text.chars().count() > 160 {
        format!("{short}...")
    } else {
        short
    }
}

fn tail(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.trim().to_string();
    }
    let start = count - max_chars;
    text.chars()
        .skip(start)
        .collect::<String>()
        .trim()
        .to_string()
}

fn with_app_output(mut message: String, logs: &str) -> String {
    let logs = tail(logs, 2000);
    if !logs.is_empty() {
        message.push_str("\napplication output:\n");
        message.push_str(&logs);
    }
    message
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_a_concrete_get_route_and_falls_back_to_root() {
        let root = std::env::temp_dir().join(format!(
            "iron-smoke-routes-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("src/routes.rs"),
            "pub fn draw(app: &mut Application) {\n    app.root::<HomeController>(\"index\");\n    app.resources::<PostsController>(\"posts\");\n}\n",
        )
        .unwrap();
        assert_eq!(
            discover_route(&root),
            ("GET".to_string(), "/posts".to_string())
        );
        std::fs::write(
            root.join("src/routes.rs"),
            "pub fn draw(app: &mut Application) {\n    app.root::<HomeController>(\"index\");\n}\n",
        )
        .unwrap();
        assert_eq!(discover_route(&root), ("GET".to_string(), "/".to_string()));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn tails_long_build_output() {
        assert_eq!(tail("abcdef", 4), "cdef");
        assert_eq!(tail("abc", 10), "abc");
    }

    #[test]
    fn discovers_a_core_app_revision_and_resources() {
        let root = std::env::temp_dir().join(format!(
            "iron-smoke-core-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(root.join("core")).unwrap();
        assert!(discover_core(&root).unwrap().is_none());

        let program = iron_up::demo::catalog_program();
        let canonical = iron_up::up::print(&program).unwrap();
        std::fs::write(root.join("core/app.up"), &canonical).unwrap();
        let core = discover_core(&root).unwrap().expect("a core app");
        assert_eq!(core.revision, iron_up::revision_of(&canonical));
        assert_eq!(
            core.segments,
            vec!["posts".to_string(), "comments".to_string()]
        );
        assert!(core.multi);

        std::fs::write(
            root.join("core/app.up"),
            iron_up::up::print(&iron_up::demo::blog_program()).unwrap(),
        )
        .unwrap();
        let core = discover_core(&root).unwrap().expect("a core app");
        assert_eq!(core.segments, vec!["posts".to_string()]);
        assert!(!core.multi);

        std::fs::write(root.join("core/app.up"), "model Post\n  bogus\n").unwrap();
        let error = discover_core(&root).unwrap_err();
        assert!(
            error.contains("core/app.up is not a valid core app"),
            "{error}"
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
