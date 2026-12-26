//! Small shared test helpers for hotreload workers and adapter tests.
//!
//! This crate is a dev-only helper. It has no regular dependencies, is
//! published as `publish = false`, and must only appear in `dev-dependencies`.
//! Its public surface is deliberately small:
//!
//! * [`TempProject`] creates a unique temporary folder, writes files into it,
//!   can build a small Rust cdylib or binary, and removes the folder on drop.
//! * [`Worker`] starts a worker process on a free loopback port, waits for it
//!   to answer HTTP, gives a [`HttpClient`], and stops and reaps it cleanly.
//! * [`HttpClient`] and [`HttpResponse`] make small HTTP requests without a
//!   browser.
//! * [`FakeManifest`] builds a small valid worker manifest JSON block.
//! * [`free_port`] and [`wait_ready`] expose the port and ready-wait helpers for
//!   tests that run a server in-process.

use std::ffi::OsStr;
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// A unique temporary project folder. The folder is removed when this value
/// drops, including after a panic.
#[derive(Debug)]
pub struct TempProject {
    path: PathBuf,
}

impl TempProject {
    /// Create a new temporary project folder with a readable `label`.
    pub fn new(label: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let clean: String = label
            .chars()
            .map(|character| {
                if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
                    character
                } else {
                    '_'
                }
            })
            .collect();
        let clean = if clean.is_empty() {
            "project".to_string()
        } else {
            clean
        };
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos() as u64)
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "hotreload-testkit-{}-{serial}-{stamp:x}-{clean}",
            std::process::id()
        ));
        // `create_dir` fails if the name ever collides. `create_dir_all` would
        // silently share an existing folder.
        fs::create_dir(&path).unwrap_or_else(|error| {
            panic!(
                "could not create the temporary project {}: {error}",
                path.display()
            )
        });
        Self { path }
    }

    /// The root of the temporary project.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Write one file under the project, creating parent folders as needed.
    pub fn write(&self, relative: &str, contents: &str) -> PathBuf {
        let path = self.path.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap_or_else(|error| {
                panic!("could not create the folder {}: {error}", parent.display())
            });
        }
        fs::write(&path, contents).unwrap_or_else(|error| {
            panic!(
                "could not write the fixture file {}: {error}",
                path.display()
            )
        });
        path
    }

    /// Compile a small Rust `cdylib` from source and return its artifact path.
    pub fn compile_cdylib(&self, crate_name: &str, source: &str) -> Result<PathBuf, String> {
        self.compile_rust(crate_name, source, "cdylib", std::env::consts::DLL_SUFFIX)
    }

    /// Compile a small Rust binary from source and return its executable path.
    pub fn compile_bin(&self, crate_name: &str, source: &str) -> Result<PathBuf, String> {
        self.compile_rust(crate_name, source, "bin", std::env::consts::EXE_SUFFIX)
    }

    fn compile_rust(
        &self,
        crate_name: &str,
        source: &str,
        crate_type: &str,
        suffix: &str,
    ) -> Result<PathBuf, String> {
        let source_path = self.write(&format!("{crate_name}.rs"), source);
        let output = self.path.join(format!("{crate_name}{suffix}"));
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let result = Command::new(&rustc)
            .arg("--edition=2021")
            .arg(format!("--crate-type={crate_type}"))
            .arg(format!("--crate-name={crate_name}"))
            .arg("-o")
            .arg(&output)
            .arg(&source_path)
            .output()
            .map_err(|error| format!("could not run {}: {error}", rustc.to_string_lossy()))?;
        if !result.status.success() {
            return Err(format!(
                "fixture `{crate_name}` did not compile:\n{}",
                String::from_utf8_lossy(&result.stderr).trim()
            ));
        }
        Ok(output)
    }
}

impl Drop for TempProject {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Pick an unused loopback port by binding port 0 and releasing it. The worker
/// start helper passes this port to the child in `PORT`.
pub fn free_port() -> Result<u16, String> {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|error| format!("could not bind an ephemeral test port: {error}"))?;
    listener
        .local_addr()
        .map(|address| address.port())
        .map_err(|error| format!("could not read the selected test port: {error}"))
}

/// Wait until `path` on `127.0.0.1:port` answers HTTP, or return a clear
/// timeout error with the last attempt.
pub fn wait_ready(port: u16, path: &str, timeout: Duration) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    let mut last = String::from("no attempt was made");
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        let attempt_timeout = remaining
            .min(Duration::from_millis(250))
            .max(Duration::from_millis(1));
        match HttpClient::with_timeout(port, attempt_timeout).get(path) {
            Ok(_) => return Ok(()),
            Err(error) => last = error,
        }
        if Instant::now() >= deadline {
            break;
        }
        let pause =
            Duration::from_millis(20).min(deadline.saturating_duration_since(Instant::now()));
        if !pause.is_zero() {
            std::thread::sleep(pause);
        }
    }
    Err(format!(
        "worker on 127.0.0.1:{port} did not become ready at {path} within {} ms; last attempt: {last}",
        timeout.as_millis()
    ))
}

/// A small blocking HTTP/1.1 client for browserless tests. Each request sends
/// `Connection: close` and reads the whole response body.
#[derive(Debug)]
pub struct HttpClient {
    port: u16,
    timeout: Duration,
}

impl HttpClient {
    /// Create a client for `127.0.0.1:port` with a 5 second request timeout.
    pub fn new(port: u16) -> Self {
        Self {
            port,
            timeout: Duration::from_secs(5),
        }
    }

    /// Create a client with a custom connect, read and write timeout.
    pub fn with_timeout(port: u16, timeout: Duration) -> Self {
        Self {
            port,
            timeout: timeout.max(Duration::from_millis(1)),
        }
    }

    /// The port this client talks to.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Send a `GET` request for `path`.
    pub fn get(&self, path: &str) -> Result<HttpResponse, String> {
        self.request("GET", path, &[], &[])
    }

    /// Send a `POST` request with a content type and raw body.
    pub fn post(
        &self,
        path: &str,
        content_type: &str,
        body: &[u8],
    ) -> Result<HttpResponse, String> {
        let headers = [("Content-Type", content_type.to_string())];
        self.request("POST", path, &headers, body)
    }

    fn request(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, String)],
        body: &[u8],
    ) -> Result<HttpResponse, String> {
        let path = if path.starts_with('/') {
            path.to_string()
        } else {
            format!("/{path}")
        };
        let address: SocketAddr = ([127, 0, 0, 1], self.port).into();
        let mut stream = TcpStream::connect_timeout(&address, self.timeout).map_err(|error| {
            format!(
                "could not connect to 127.0.0.1:{} for {path}: {error}",
                self.port
            )
        })?;
        let _ = stream.set_read_timeout(Some(self.timeout));
        let _ = stream.set_write_timeout(Some(self.timeout));
        let mut request = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n",
            self.port
        );
        for (name, value) in headers {
            request.push_str(name);
            request.push_str(": ");
            request.push_str(value);
            request.push_str("\r\n");
        }
        if !body.is_empty() {
            request.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        request.push_str("\r\n");
        stream
            .write_all(request.as_bytes())
            .and_then(|_| stream.write_all(body))
            .and_then(|_| stream.flush())
            .map_err(|error| {
                format!(
                    "could not write the request to 127.0.0.1:{}: {error}",
                    self.port
                )
            })?;
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).map_err(|error| {
            format!(
                "could not read the response from 127.0.0.1:{}: {error}",
                self.port
            )
        })?;
        parse_response(&raw, self.port)
    }
}

/// One parsed HTTP response from [`HttpClient`].
#[derive(Clone, Debug)]
pub struct HttpResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl HttpResponse {
    /// The numeric HTTP status code.
    pub fn status(&self) -> u16 {
        self.status
    }

    /// The response body bytes.
    pub fn body(&self) -> &[u8] {
        &self.body
    }

    /// The response body as lossy UTF-8 text.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// Look up a response header by case-insensitive name.
    pub fn header(&self, name: &str) -> Option<&str> {
        let wanted = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(header, _)| header == &wanted)
            .map(|(_, value)| value.as_str())
    }
}

fn parse_response(raw: &[u8], port: u16) -> Result<HttpResponse, String> {
    let Some(header_end) = raw.windows(4).position(|window| window == b"\r\n\r\n") else {
        return Err(format!(
            "malformed HTTP response from 127.0.0.1:{port}: missing header terminator"
        ));
    };
    let head = String::from_utf8_lossy(&raw[..header_end]);
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or_default();
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|value| value.parse::<u16>().ok())
        .ok_or_else(|| {
            format!("malformed HTTP status line from 127.0.0.1:{port}: {status_line:?}")
        })?;
    let mut headers = Vec::new();
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
    }
    Ok(HttpResponse {
        status,
        headers,
        body: raw[header_end + 4..].to_vec(),
    })
}

/// A spawned worker process on a free loopback port.
///
/// `Worker::start` chooses an ephemeral port through [`free_port`] and sets it
/// in the `PORT` environment variable (and `HOTRELOAD_TEST_PORT`). The worker
/// must answer HTTP on `127.0.0.1:$PORT`. [`Worker::stop`] and [`Drop`] stop,
/// reap and join the log readers for the child process.
#[derive(Debug)]
pub struct Worker {
    child: Option<Child>,
    port: u16,
    program: String,
    log: Arc<Mutex<String>>,
    readers: Vec<JoinHandle<()>>,
}

impl Worker {
    /// Spawn `program` with `args` on a free loopback port.
    pub fn start(program: impl AsRef<OsStr>, args: &[&str]) -> Result<Self, String> {
        let port = free_port()?;
        let program_os = program.as_ref();
        let program_label = program_os.to_string_lossy().into_owned();
        let mut command = Command::new(program_os);
        command
            .args(args)
            .env("PORT", port.to_string())
            .env("HOTRELOAD_TEST_PORT", port.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|error| format!("could not start worker `{program_label}`: {error}"))?;
        let log = Arc::new(Mutex::new(String::new()));
        let mut readers = Vec::new();
        if let Some(stdout) = child.stdout.take() {
            readers.push(spawn_log_reader(stdout, Arc::clone(&log), "stdout"));
        }
        if let Some(stderr) = child.stderr.take() {
            readers.push(spawn_log_reader(stderr, Arc::clone(&log), "stderr"));
        }
        Ok(Self {
            child: Some(child),
            port,
            program: program_label,
            log,
            readers,
        })
    }

    /// The selected loopback port.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The base URL with `path` added.
    pub fn url(&self, path: &str) -> String {
        let path = if path.starts_with('/') {
            path.to_string()
        } else {
            format!("/{path}")
        };
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    /// A browserless HTTP client for this worker.
    pub fn client(&self) -> HttpClient {
        HttpClient::new(self.port)
    }

    /// The combined stdout and stderr captured so far.
    pub fn log(&self) -> String {
        self.log
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Wait until the worker answers HTTP at `path`, or return a clear timeout
    /// error. If the worker exits first, the error includes its status and log.
    pub fn wait_ready(&mut self, path: &str, timeout: Duration) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        let mut last = String::from("no attempt was made");
        loop {
            if let Some(child) = self.child.as_mut() {
                match child.try_wait() {
                    Ok(Some(status)) => {
                        self.child = None;
                        self.join_readers();
                        return Err(format!(
                            "worker `{}` exited before it became ready at {path} ({status}); log:\n{}",
                            self.program,
                            log_tail(&self.log())
                        ));
                    }
                    Ok(None) => {}
                    Err(error) => {
                        return Err(format!(
                            "could not check worker `{}` while waiting for {path}: {error}",
                            self.program
                        ))
                    }
                }
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            let attempt_timeout = remaining
                .min(Duration::from_millis(250))
                .max(Duration::from_millis(1));
            match HttpClient::with_timeout(self.port, attempt_timeout).get(path) {
                Ok(_) => return Ok(()),
                Err(error) => last = error,
            }
            if Instant::now() >= deadline {
                break;
            }
            let pause =
                Duration::from_millis(20).min(deadline.saturating_duration_since(Instant::now()));
            if !pause.is_zero() {
                std::thread::sleep(pause);
            }
        }
        Err(format!(
            "worker `{}` on 127.0.0.1:{} did not become ready at {path} within {} ms; last attempt: {last}; log:\n{}",
            self.program,
            self.port,
            timeout.as_millis(),
            log_tail(&self.log())
        ))
    }

    /// Stop the worker, wait for it to exit and join its log readers. Calling
    /// `stop` more than once is allowed.
    pub fn stop(&mut self) -> Result<(), String> {
        let mut result = Ok(());
        if let Some(mut child) = self.child.take() {
            match child.try_wait() {
                Ok(Some(_)) => {}
                Ok(None) => {
                    if let Err(error) = child.kill() {
                        result = Err(format!("could not stop worker `{}`: {error}", self.program));
                    }
                    match child.wait() {
                        Ok(_) => {}
                        Err(error) if result.is_ok() => {
                            result = Err(format!(
                                "could not wait for worker `{}` to stop: {error}",
                                self.program
                            ));
                        }
                        Err(_) => {}
                    }
                }
                Err(error) => {
                    result = Err(format!(
                        "could not check worker `{}` before stopping: {error}",
                        self.program
                    ));
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
        }
        self.join_readers();
        result
    }

    fn join_readers(&mut self) {
        for handle in self.readers.drain(..) {
            let _ = handle.join();
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

fn spawn_log_reader<R: Read + Send + 'static>(
    reader: R,
    log: Arc<Mutex<String>>,
    label: &'static str,
) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let mut reader = std::io::BufReader::new(reader);
        let mut buffer = Vec::new();
        loop {
            buffer.clear();
            match std::io::BufRead::read_until(&mut reader, b'\n', &mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let line = String::from_utf8_lossy(&buffer);
                    let mut log = log.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    log.push_str(label);
                    log.push_str(": ");
                    log.push_str(&line);
                    if !line.ends_with('\n') {
                        log.push('\n');
                    }
                }
            }
        }
    })
}

fn log_tail(log: &str) -> String {
    let trimmed = log.trim();
    if trimmed.is_empty() {
        return "(no output)".to_string();
    }
    if trimmed.len() <= 4000 {
        return trimmed.to_string();
    }
    let mut start = trimmed.len() - 4000;
    while !trimmed.is_char_boundary(start) {
        start += 1;
    }
    format!("…{}", &trimmed[start..])
}

/// A small fake worker manifest JSON builder for tests. It emits schema
/// version 1 with the same public shape as `hotreload::WorkerManifest`.
#[derive(Clone, Debug, Default)]
pub struct FakeManifest {
    routes: Vec<(String, String)>,
    health: Option<String>,
    migrations: Vec<String>,
    capabilities: Vec<(String, bool)>,
}

impl FakeManifest {
    /// Create an empty schema version 1 manifest.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add one `METHOD /path` route.
    pub fn route(mut self, method: &str, path: &str) -> Self {
        self.routes.push((method.to_string(), path.to_string()));
        self
    }

    /// Set the read-only `GET` health path.
    pub fn health(mut self, path: &str) -> Self {
        self.health = Some(path.to_string());
        self
    }

    /// Add one migration name.
    pub fn migration(mut self, name: &str) -> Self {
        self.migrations.push(name.to_string());
        self
    }

    /// Add one boolean capability flag.
    pub fn capability(mut self, name: &str, enabled: bool) -> Self {
        self.capabilities.push((name.to_string(), enabled));
        self
    }

    /// Render the manifest JSON block.
    pub fn json(&self) -> String {
        let routes = self
            .routes
            .iter()
            .map(|(method, path)| {
                format!(
                    "{{\"method\":{},\"path\":{}}}",
                    json_string(method),
                    json_string(path)
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        let mut fields = vec![
            "\"schema_version\":1".to_string(),
            format!("\"routes\":[{routes}]"),
        ];
        if let Some(path) = &self.health {
            fields.push(format!(
                "\"health\":{{\"method\":\"GET\",\"path\":{}}}",
                json_string(path)
            ));
        }
        if !self.migrations.is_empty() {
            let migrations = self
                .migrations
                .iter()
                .map(|name| json_string(name))
                .collect::<Vec<_>>()
                .join(",");
            fields.push(format!("\"migrations\":[{migrations}]"));
        }
        if !self.capabilities.is_empty() {
            let capabilities = self
                .capabilities
                .iter()
                .map(|(name, enabled)| format!("{}:{enabled}", json_string(name)))
                .collect::<Vec<_>>()
                .join(",");
            fields.push(format!("\"capabilities\":{{{capabilities}}}"));
        }
        format!("{{{}}}", fields.join(","))
    }
}

fn json_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for character in value.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}
