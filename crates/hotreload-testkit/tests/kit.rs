//! Self-tests for the shared hotreload test kit.

use std::time::{Duration, Instant};

use hotreload_testkit::{free_port, FakeManifest, TempProject, Worker};

const SERVER: &str = r##"
use std::io::{Read, Write};
use std::net::TcpListener;

fn main() {
    let port: u16 = std::env::var("PORT")
        .expect("PORT is set by the test kit")
        .parse()
        .expect("PORT is a number");
    let listener = TcpListener::bind(("127.0.0.1", port)).expect("bind the selected port");
    eprintln!("listening on {port}");
    for stream in listener.incoming() {
        let mut stream = match stream {
            Ok(stream) => stream,
            Err(_) => continue,
        };
        let mut buffer = [0u8; 8192];
        let read = stream.read(&mut buffer).unwrap_or(0);
        let text = String::from_utf8_lossy(&buffer[..read]);
        let mut lines = text.lines();
        let request_line = lines.next().unwrap_or("");
        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or("");
        let path = parts.next().unwrap_or("/");
        let mut content_length = 0usize;
        let mut content_type = String::new();
        for line in lines {
            if let Some((name, value)) = line.split_once(':') {
                if name.eq_ignore_ascii_case("content-length") {
                    content_length = value.trim().parse().unwrap_or(0);
                }
                if name.eq_ignore_ascii_case("content-type") {
                    content_type = value.trim().to_string();
                }
            }
        }
        let body_start = text.find("\r\n\r\n").map(|index| index + 4).unwrap_or(read);
        let mut body = buffer[body_start.min(read)..read].to_vec();
        while body.len() < content_length {
            let mut more = [0u8; 1024];
            let got = stream.read(&mut more).unwrap_or(0);
            if got == 0 {
                break;
            }
            body.extend_from_slice(&more[..got]);
        }
        body.truncate(content_length);
        let (status, response_body, response_type) = match (method, path) {
            ("GET", "/health") => ("200 OK", b"ok".to_vec(), "text/plain"),
            ("GET", "/") => ("200 OK", b"worker".to_vec(), "text/plain"),
            ("POST", "/echo") => (
                "200 OK",
                body,
                if content_type.is_empty() {
                    "application/octet-stream"
                } else {
                    content_type.as_str()
                },
            ),
            _ => ("404 Not Found", b"missing".to_vec(), "text/plain"),
        };
        let head = format!(
            "HTTP/1.1 {status}\r\nContent-Type: {response_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            response_body.len()
        );
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.write_all(&response_body);
    }
}
"##;

#[test]
fn worker_starts_answers_and_stops_cleanly() {
    let temp = TempProject::new("worker-start");
    let binary = temp
        .compile_bin("worker_server", SERVER)
        .expect("the worker compiles");
    let mut worker = Worker::start(&binary, &[]).expect("the worker starts");
    assert_ne!(worker.port(), 0);
    worker
        .wait_ready("/health", Duration::from_secs(5))
        .expect("the worker becomes ready");

    let health = worker.client().get("/health").expect("GET /health");
    assert_eq!(health.status(), 200);
    assert_eq!(health.text(), "ok");

    let echo = worker
        .client()
        .post("/echo", "text/plain", b"hello worker")
        .expect("POST /echo");
    assert_eq!(echo.status(), 200);
    assert_eq!(echo.text(), "hello worker");
    assert_eq!(echo.header("content-type"), Some("text/plain"));

    worker.stop().expect("the worker stops cleanly");
    worker.stop().expect("a second stop is allowed");
    let log = worker.log();
    assert!(
        log.contains("listening on"),
        "the worker log was not captured: {log:?}"
    );
}

#[test]
fn ready_timeout_reports_the_port_path_and_log() {
    let temp = TempProject::new("ready-timeout");
    let binary = temp
        .compile_bin(
            "slow_worker",
            r#"
fn main() {
    eprintln!("slow worker starting");
    std::thread::sleep(std::time::Duration::from_secs(30));
}
"#,
        )
        .expect("the slow worker compiles");
    let mut worker = Worker::start(&binary, &[]).expect("the slow worker starts");
    let started = Instant::now();
    let error = worker
        .wait_ready("/health", Duration::from_millis(300))
        .expect_err("the slow worker must time out");
    let elapsed = started.elapsed();
    assert!(error.contains("did not become ready"), "{error}");
    assert!(
        error.contains(&format!("127.0.0.1:{}", worker.port())),
        "{error}"
    );
    assert!(error.contains("/health"), "{error}");
    assert!(error.contains("300 ms"), "{error}");
    assert!(error.contains("log:"), "{error}");
    assert!(error.contains("slow worker starting"), "{error}");
    assert!(
        elapsed < Duration::from_secs(3),
        "ready timeout took {elapsed:?}"
    );
    worker.stop().expect("the slow worker stops");
}

#[test]
fn port_selection_uses_an_ephemeral_port_for_each_worker() {
    let temp = TempProject::new("port-selection");
    let binary = temp
        .compile_bin("worker_server", SERVER)
        .expect("the worker compiles");
    assert_ne!(free_port().expect("a free port"), 0);

    let mut first = Worker::start(&binary, &[]).expect("the first worker starts");
    first
        .wait_ready("/health", Duration::from_secs(5))
        .expect("the first worker becomes ready");
    let mut second = Worker::start(&binary, &[]).expect("the second worker starts");
    second
        .wait_ready("/health", Duration::from_secs(5))
        .expect("the second worker becomes ready");

    assert_ne!(first.port(), 0);
    assert_ne!(second.port(), 0);
    assert_ne!(
        first.port(),
        second.port(),
        "each worker needs its own selected port"
    );
    assert_eq!(first.client().get("/").expect("first GET").text(), "worker");
    assert_eq!(
        second.client().get("/").expect("second GET").text(),
        "worker"
    );
    first.stop().expect("the first worker stops");
    second.stop().expect("the second worker stops");
}

#[test]
fn temp_project_cleanup_removes_the_folder() {
    let project = TempProject::new("cleanup-test");
    let path = project.path().to_path_buf();
    let file = project.write("src/lib.rs", "pub fn value() -> u8 { 1 }\n");
    let binary = project
        .compile_bin("cleanup_bin", "fn main() {}\n")
        .expect("the tiny binary compiles");
    assert!(path.is_dir());
    assert!(file.is_file());
    assert!(binary.is_file());
    drop(project);
    assert!(
        !path.exists(),
        "the temporary folder was not removed: {}",
        path.display()
    );
}

#[test]
fn fake_manifest_builds_a_small_schema_v1_json_block() {
    let json = FakeManifest::new()
        .route("GET", "/")
        .route("GET", "/users/:id")
        .health("/health")
        .migration("0001_init")
        .capability("stream", true)
        .capability("styles", false)
        .json();
    assert!(json.starts_with('{') && json.ends_with('}'), "{json}");
    assert!(json.contains("\"schema_version\":1"), "{json}");
    assert!(
        json.contains("{\"method\":\"GET\",\"path\":\"/users/:id\"}"),
        "{json}"
    );
    assert!(
        json.contains("\"health\":{\"method\":\"GET\",\"path\":\"/health\"}"),
        "{json}"
    );
    assert!(json.contains("\"migrations\":[\"0001_init\"]"), "{json}");
    assert!(
        json.contains("\"capabilities\":{\"stream\":true,\"styles\":false}"),
        "{json}"
    );
    assert_eq!(
        FakeManifest::new().json(),
        "{\"schema_version\":1,\"routes\":[]}"
    );
}
