//! `iron smoke`: build and boot the app, then check its HTTP surface.
//!
//! The command is local-only. It runs `cargo build`, starts the built binary
//! on a free loopback port with a temporary `IRON_DATABASE` file, and checks
//! `GET /`, `GET /health`, `GET /ready` and one concrete application route.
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
    let port = free_port()?;
    let database = temp_database_path(&name);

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
    let child = command
        .spawn()
        .map_err(|error| format!("could not start {}: {error}", executable.display()))?;
    let mut app = AppProcess {
        child,
        exited: false,
    };

    let result = run_checks(&mut app, port, &route);
    let logs = app.stop_and_logs();
    let _ = std::fs::remove_file(&database);
    let _ = std::fs::remove_file(format!("{}.tmp", database.display()));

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

fn run_checks(
    app: &mut AppProcess,
    port: u16,
    route: &(String, String),
) -> Result<Vec<String>, String> {
    wait_for_startup(app, port)?;
    let mut lines = Vec::new();

    let root = http_get(port, "/", REQUEST_TIMEOUT)?;
    if !(200..=399).contains(&root.status) {
        return Err(format!(
            "GET / returned {} (expected 2xx or 3xx)",
            root.status
        ));
    }
    lines.push(format!("GET /  {}", root.status));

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
    body: String,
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
    Ok(HttpResponse {
        status,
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
}
