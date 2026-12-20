//! Smoke tests for the conformance fixture shell (I-13).
//!
//! The fixture is spawned as a real child process so the startup rule
//! (`CONFORMANCE=1`), the loopback bind, the single startup line, the actual
//! bound port and the HTTP handshake are all observed on the real binary.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_conformance-fixture");
const STARTUP_TIMEOUT: Duration = Duration::from_secs(20);
const EXIT_TIMEOUT: Duration = Duration::from_secs(10);

/// Kills and reaps the child even when an assertion panics.
struct ChildGuard {
    child: Child,
}

impl ChildGuard {
    fn new(mut command: Command) -> ChildGuard {
        let child = command.spawn().expect("spawn conformance-fixture");
        ChildGuard { child }
    }

    fn kill_and_wait(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.kill_and_wait();
    }
}

fn fixture_command() -> Command {
    let mut command = Command::new(BIN);
    command
        .args(["--port", "0"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .env_remove("IRON_ENV")
        .env_remove("PORT")
        .env_remove("HOST");
    command
}

/// Read the first stdout line with a deadline, so a stuck fixture fails the
/// test instead of hanging the suite.
fn read_startup_line(guard: &mut ChildGuard) -> String {
    let stdout = guard.child.stdout.take().expect("stdout is piped");
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let result = reader
            .read_line(&mut line)
            .map(|_| line.trim_end_matches(['\r', '\n']).to_string());
        let _ = sender.send(result);
    });
    match receiver.recv_timeout(STARTUP_TIMEOUT) {
        Ok(Ok(line)) => line,
        Ok(Err(error)) => panic!("could not read fixture stdout: {error}"),
        Err(_) => panic!("fixture did not print a startup line within {STARTUP_TIMEOUT:?}"),
    }
}

fn parse_base_url(line: &str) -> &str {
    line.split_whitespace()
        .find(|token| token.starts_with("http://"))
        .unwrap_or_else(|| panic!("startup line has no http:// URL: {line:?}"))
}

fn http_get(base_url: &str, path: &str) -> (u16, String, String) {
    let address_part = base_url
        .strip_prefix("http://")
        .unwrap_or_else(|| panic!("not an http base URL: {base_url}"));
    let address: SocketAddr = address_part
        .parse()
        .unwrap_or_else(|_| panic!("base URL is not host:port: {base_url}"));
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(5))
        .unwrap_or_else(|error| panic!("connect to {base_url}: {error}"));
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("set read timeout");
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .expect("set write timeout");
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {address_part}\r\nAccept: application/json\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).expect("write request");
    stream.flush().expect("flush request");
    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes).expect("read response");
    let response = String::from_utf8(bytes).expect("response must be UTF-8");
    let (head, body) = response
        .split_once("\r\n\r\n")
        .unwrap_or_else(|| panic!("response has no header terminator: {response:?}"));
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .unwrap_or_else(|| panic!("response has no status code: {head:?}"));
    (status, head.to_string(), body.to_string())
}

fn wait_for_exit(child: &mut Child, timeout: Duration) -> ExitStatus {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait().expect("try_wait on fixture") {
            return status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("fixture did not exit within {timeout:?}");
        }
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn fixture_prints_its_url_and_answers_the_handshake() {
    let mut command = fixture_command();
    command.env("CONFORMANCE", "1");
    let mut guard = ChildGuard::new(command);

    let line = read_startup_line(&mut guard);
    let base_url = parse_base_url(&line);
    assert!(
        line.split_whitespace()
            .any(|token| token == "fixture_spec=10"),
        "startup line must carry the spec version: {line:?}"
    );
    assert!(
        base_url.starts_with("http://127.0.0.1:"),
        "fixture must bind loopback only and report the actual port: {base_url}"
    );
    let port: u16 = base_url
        .rsplit(':')
        .next()
        .and_then(|value| value.parse().ok())
        .unwrap_or_else(|| panic!("startup URL has no port: {base_url}"));
    assert_ne!(port, 0, "the startup line must show the actual bound port");

    let (status, headers, body) = http_get(base_url, "/__conformance/ready");
    assert_eq!(status, 200, "ready body: {body}");
    assert!(
        headers
            .to_ascii_lowercase()
            .contains("content-type: application/json"),
        "ready headers: {headers}"
    );
    let handshake: serde_json::Value =
        serde_json::from_str(&body).expect("ready body must be valid JSON");
    assert_eq!(handshake["fixture_spec"], 10);
    assert_eq!(handshake["host"], "iron");
    assert_eq!(handshake["host_version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(handshake["protocol_version"], 1);
    assert_eq!(
        handshake["capabilities"],
        serde_json::json!([
            "http", "model", "clock", "mail", "jobs", "trace", "audit", "flags", "tenancy",
            "webhooks", "media", "storage"
        ])
    );
    assert_eq!(handshake["seed"], 1);

    guard.kill_and_wait();
}

#[test]
fn fixture_refuses_to_start_without_conformance_one() {
    for value in [None, Some("0"), Some("true")] {
        let mut command = Command::new(BIN);
        command
            .args(["--port", "0"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env_remove("CONFORMANCE");
        if let Some(value) = value {
            command.env("CONFORMANCE", value);
        }
        let mut child = command.spawn().expect("spawn conformance-fixture");
        let status = wait_for_exit(&mut child, EXIT_TIMEOUT);
        let mut stdout = String::new();
        if let Some(mut pipe) = child.stdout.take() {
            let _ = pipe.read_to_string(&mut stdout);
        }
        let mut stderr = String::new();
        if let Some(mut pipe) = child.stderr.take() {
            let _ = pipe.read_to_string(&mut stderr);
        }
        assert!(
            !status.success(),
            "CONFORMANCE={value:?} must refuse to start, status={status:?}, stdout={stdout:?}"
        );
        assert!(
            stderr.to_ascii_lowercase().contains("conformance"),
            "refusal must name CONFORMANCE, stderr={stderr:?}"
        );
        assert!(
            stdout.is_empty(),
            "refusal must not print a startup line, stdout={stdout:?}"
        );
    }
}
