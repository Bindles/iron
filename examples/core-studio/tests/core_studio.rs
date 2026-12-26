//! Core Studio tests: the checked-in Iron file matches the emitter, the real
//! HTTP app behaves like the core interpreter, and the optional durable store
//! behind `IRON_CORE_DATA` survives restarts, refuses corrupt files and rolls
//! back a failed save.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

use core_studio::build_with;
use iron::prelude::*;
use iron_up::interp::{Interpreter, Record, Request as CoreRequest, ResponseBody};
use iron_up::{Language, Program, Value};
use serde_json::{json, Value as Json};

fn app_up() -> String {
    std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/core/app.up")).unwrap()
}

fn program() -> Program {
    iron_up::parse(Language::Up, &app_up()).expect("core/app.up is inside Iron core v0")
}

fn app() -> Application {
    build_with(Config::new("core-studio").without_csrf()).expect("the core-studio app builds")
}

#[test]
fn checked_in_views_are_canonical_printings_of_the_tree() {
    let program = program();
    for (path, language) in [
        ("core/views/blog.rb", Language::Ruby),
        ("core/views/blog.py", Language::Python),
        ("core/views/blog.rs", Language::Rust),
    ] {
        let absolute = format!("{}/{path}", env!("CARGO_MANIFEST_DIR"));
        let text =
            std::fs::read_to_string(&absolute).unwrap_or_else(|error| panic!("{path}: {error}"));
        let printed = iron_up::print(&program, language).expect("the tree prints");
        assert_eq!(text, printed, "{path} is out of date; run `iron core sync`");
        let parsed = iron_up::parse(language, &text).expect("a view parses back");
        assert_eq!(parsed, program, "{path} parses to a different tree");
    }
}

#[test]
fn checked_in_generated_core_and_routes_match_the_emitter() {
    let program = program();
    let emitted = iron_up::emit_iron(&program).expect("the tree emits");
    let checked_in = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/generated_core.rs"
    ))
    .expect("src/generated_core.rs exists; run `iron core sync`");
    assert_eq!(
        checked_in, emitted,
        "run `iron core sync` to refresh src/generated_core.rs"
    );
    let block = iron_up::emit_routes_block(&program).expect("the tree emits a routes block");
    let routes =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/routes.rs")).unwrap();
    assert!(
        routes.contains(block.trim_end()),
        "src/routes.rs is missing the iron:core block; run `iron core sync`"
    );
    assert_eq!(program.model().name, "Post");
    assert_eq!(program.resource().segment, "posts");
}

fn value_json(value: &Value) -> Json {
    match value {
        Value::Integer(number) => json!(number),
        Value::String(text) => json!(text),
        Value::Bool(flag) => json!(flag),
    }
}

fn record_json(program: &Program, record: &Record) -> String {
    let mut object = serde_json::Map::new();
    for (field, value) in program.model().fields.iter().zip(&record.fields) {
        if field.name == "id" {
            continue;
        }
        object.insert(field.name.clone(), value_json(value));
    }
    Json::Object(object).to_string()
}

fn record_value(program: &Program, record: &Record) -> Json {
    let mut object = serde_json::Map::new();
    for (field, value) in program.model().fields.iter().zip(&record.fields) {
        object.insert(field.name.clone(), value_json(value));
    }
    Json::Object(object)
}

fn expected_body(program: &Program, response: &iron_up::Response) -> Option<Json> {
    if let Some(message) = &response.error {
        return Some(json!({ "error": message }));
    }
    match &response.body {
        ResponseBody::Empty => None,
        ResponseBody::Record(record) => Some(record_value(program, record)),
        ResponseBody::Records(records) => Some(Json::Array(
            records
                .iter()
                .map(|record| record_value(program, record))
                .collect(),
        )),
    }
}

fn actual_body(response: &Response) -> Option<Json> {
    let body = response.body_string();
    if body.is_empty() {
        None
    } else {
        Some(serde_json::from_str(&body).expect("the app answers JSON"))
    }
}

#[tokio::test]
async fn http_app_matches_the_interpreter_and_refuses_bad_requests() {
    // This app runs in process, so it must use the default in-memory store.
    assert!(
        std::env::var_os("IRON_CORE_DATA").is_none(),
        "unset IRON_CORE_DATA before running the in-memory parity test"
    );
    let program = program();
    let app = app();
    let revision = iron_up::revision(&program).expect("the blog tree has a revision");
    let script =
        iron_up::compiled::behavior_script(&program).expect("the blog tree has a behavior script");
    let mut interpreter = Interpreter::new(program.clone()).expect("the interpreter starts");
    for (step, request) in script.iter().enumerate() {
        let expected = interpreter.handle(request);
        let response = match request {
            CoreRequest::Index {
                resource,
                limit,
                offset,
                filters,
                sort,
            } => {
                let mut query = format!("limit={limit}&offset={offset}");
                for (name, value) in filters {
                    let text = match value {
                        Value::Integer(number) => number.to_string(),
                        Value::String(text) => text.clone(),
                        Value::Bool(flag) => flag.to_string(),
                    };
                    query.push_str(&format!("&{name}={text}"));
                }
                if let Some(sort) = sort {
                    query.push_str(&format!(
                        "&sort={}&order={}",
                        sort.field,
                        if sort.descending { "desc" } else { "asc" }
                    ));
                }
                app.call(Request::get(format!("/{resource}?{query}"))).await
            }
            CoreRequest::Show { resource, id } => {
                app.call(Request::get(format!("/{resource}/{id}"))).await
            }
            CoreRequest::Create { resource, record } => {
                app.call(Request::post(format!("/{resource}")).json(record_json(&program, record)))
                    .await
            }
            CoreRequest::Update {
                resource,
                id,
                record,
            } => {
                app.call(
                    Request::patch(format!("/{resource}/{id}")).json(record_json(&program, record)),
                )
                .await
            }
            CoreRequest::Destroy { resource, id } => {
                app.call(Request::delete(format!("/{resource}/{id}"))).await
            }
        };
        assert_eq!(
            response.status.code(),
            expected.status,
            "step {step} {request:?}: {}",
            response.body_string()
        );
        // Every answer, including 204, carries the canonical revision header.
        assert_eq!(
            response.headers.get("x-iron-core-revision"),
            Some(revision.as_str()),
            "step {step} {request:?}"
        );
        assert_eq!(
            actual_body(&response),
            expected_body(&program, &expected),
            "step {step} {request:?}"
        );
    }

    // Malformed JSON never reaches the controller: Iron's JSON parameter
    // parser answers 400 before dispatch.
    let response = app.call(Request::post("/posts").json("not json")).await;
    assert_eq!(response.status.code(), 400);
    assert_eq!(actual_body(&response).unwrap()["error"], "bad_request");

    // Other bad bodies are refused by the controller before the store is touched.
    for (body, needle) in [
        ("[]", "body must be a JSON object"),
        (r#"{"title":"Hi"}"#, "missing field `published`"),
        (
            r#"{"title":"Hi","published":false,"id":5}"#,
            "do not supply `id`; the store assigns it",
        ),
        (
            r#"{"title":"Hi","published":false,"extra":1}"#,
            "unknown field `extra`",
        ),
        (
            r#"{"title":"Hi","published":"yes"}"#,
            "field `published` needs a boolean value",
        ),
    ] {
        let response = app.call(Request::post("/posts").json(body)).await;
        assert_eq!(
            response.status.code(),
            400,
            "{body}: {}",
            response.body_string()
        );
        let error = actual_body(&response).unwrap()["error"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(error, format!("invalid body: {needle}"), "{body}");
    }
    let response = app
        .call(Request::post("/posts").json(r#"{"title":"   ","published":false}"#))
        .await;
    assert_eq!(response.status.code(), 422);
    assert_eq!(
        actual_body(&response),
        Some(json!({"error": "Title can't be blank"}))
    );

    // Ids that are not integers, and missing records.
    for (request, status, error) in [
        (Request::get("/posts/abc"), 400, "invalid id"),
        (Request::get("/posts/999"), 404, "Post not found"),
        (
            Request::patch("/posts/999").json(r#"{"title":"Hi","published":false}"#),
            404,
            "Post not found",
        ),
        (Request::delete("/posts/999"), 404, "Post not found"),
    ] {
        let response = app.call(request).await;
        assert_eq!(response.status.code(), status, "{}", response.body_string());
        assert_eq!(actual_body(&response), Some(json!({ "error": error })));
    }
}

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "core-studio-it-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Pick one free loopback port for a child `core-studio` server.
fn free_port() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind a free loopback port");
    listener.local_addr().unwrap().port()
}

/// A real `core-studio` HTTP server process on loopback.
struct ServerProcess {
    child: Child,
}

impl ServerProcess {
    fn start(port: u16, data: Option<&Path>) -> ServerProcess {
        let mut command = Command::new(env!("CARGO_BIN_EXE_core-studio"));
        command
            .env("HOST", "127.0.0.1")
            .env("PORT", port.to_string())
            .env_remove("IRON_CORE_DATA")
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(data) = data {
            command.env("IRON_CORE_DATA", data);
        }
        let mut server = ServerProcess {
            child: command.spawn().expect("spawn core-studio"),
        };
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Ok(Some(status)) = server.child.try_wait() {
                panic!("core-studio exited early with {status}");
            }
            if TcpStream::connect(("127.0.0.1", port)).is_ok() {
                return server;
            }
            if Instant::now() >= deadline {
                panic!("core-studio did not listen on port {port}");
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

impl Drop for ServerProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct HttpResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
    json: Option<Json>,
}

impl HttpResponse {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

fn body_json(response: &HttpResponse) -> Json {
    response
        .json
        .clone()
        .unwrap_or_else(|| panic!("expected a JSON body, got: {:?}", response.body))
}

/// One HTTP/1.1 request over loopback. Reads the body by `Content-Length`.
fn http_request(port: u16, method: &str, path: &str, body: Option<&str>) -> HttpResponse {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect to core-studio");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let payload = body.unwrap_or("");
    let mut request = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAccept: application/json\r\nConnection: close\r\n"
    );
    if body.is_some() {
        request.push_str("Content-Type: application/json\r\n");
    }
    if !payload.is_empty() {
        request.push_str(&format!("Content-Length: {}\r\n", payload.len()));
    }
    request.push_str("\r\n");
    request.push_str(payload);
    stream
        .write_all(request.as_bytes())
        .expect("write the HTTP request");

    let mut data = Vec::new();
    let mut buffer = [0u8; 4096];
    let mut head_end: Option<usize> = None;
    let mut content_length: Option<usize> = None;
    let mut headers = Vec::new();
    let mut status = 0u16;
    loop {
        if head_end.is_none() {
            if let Some(position) = data.windows(4).position(|window| window == b"\r\n\r\n") {
                let end = position + 4;
                head_end = Some(end);
                let head = String::from_utf8_lossy(&data[..position]);
                let mut lines = head.lines();
                let status_line = lines.next().expect("an HTTP status line");
                status = status_line
                    .split_whitespace()
                    .nth(1)
                    .and_then(|code| code.parse().ok())
                    .unwrap_or_else(|| panic!("bad HTTP status line: {status_line}"));
                for line in lines {
                    if let Some((name, value)) = line.split_once(':') {
                        headers.push((name.trim().to_string(), value.trim().to_string()));
                    }
                }
                content_length = headers.iter().find_map(|(name, value)| {
                    if name.eq_ignore_ascii_case("content-length") {
                        value.parse::<usize>().ok()
                    } else {
                        None
                    }
                });
            }
        }
        if let Some(end) = head_end {
            match content_length {
                Some(length) if data.len() >= end + length => break,
                None if status == 204 || status == 304 || (100..200).contains(&status) => break,
                _ => {}
            }
        }
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => data.extend_from_slice(&buffer[..read]),
            Err(error) => panic!("read the HTTP response: {error}"),
        }
    }
    let end = head_end.expect("an HTTP response has a header block");
    let body = String::from_utf8_lossy(&data[end..]).into_owned();
    let json = if body.trim().is_empty() {
        None
    } else {
        Some(
            serde_json::from_str(&body)
                .unwrap_or_else(|error| panic!("invalid JSON body: {error}\n{body}")),
        )
    };
    HttpResponse {
        status,
        headers,
        body,
        json,
    }
}

#[test]
fn durable_store_survives_a_restart_and_keeps_next_id() {
    let dir = temp_dir("restart");
    let data = dir.join("data.json");

    let first_port = free_port();
    let first = ServerProcess::start(first_port, Some(&data));
    let created = http_request(
        first_port,
        "POST",
        "/posts",
        Some(r#"{"title":"First post","published":false}"#),
    );
    assert_eq!(created.status, 201, "{}", created.body);
    assert_eq!(
        body_json(&created),
        json!({"id": 1, "title": "First post", "published": false})
    );
    let created = http_request(
        first_port,
        "POST",
        "/posts",
        Some(r#"{"title":"Second post","published":false}"#),
    );
    assert_eq!(created.status, 201, "{}", created.body);
    assert_eq!(body_json(&created)["id"], 2);
    let updated = http_request(
        first_port,
        "PATCH",
        "/posts/1",
        Some(r#"{"title":"First post edited","published":false}"#),
    );
    assert_eq!(updated.status, 200, "{}", updated.body);
    let deleted = http_request(first_port, "DELETE", "/posts/2", None);
    assert_eq!(deleted.status, 204, "{}", deleted.body);

    // Every write saved the whole store: next_id and records are on disk.
    let saved: Json = serde_json::from_str(
        &std::fs::read_to_string(&data).expect("the store file is written after a write"),
    )
    .expect("the store file is JSON");
    assert_eq!(saved["next_id"], 3, "{saved}");
    assert_eq!(
        saved["records"],
        json!([{"id": 1, "title": "First post edited", "published": false}]),
        "{saved}"
    );
    // The rename leaves no temporary file beside the target; only the lock
    // file that serialises writers stays.
    let leftovers: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name != "data.json" && !name.ends_with(".lock"))
        .collect();
    assert!(
        leftovers.is_empty(),
        "temporary files left behind: {leftovers:?}"
    );
    assert!(
        dir.join(".data.json.lock").is_file(),
        "the store lock file is made beside the store"
    );
    drop(first);

    // A new process on the same file keeps the records and next_id.
    let second_port = free_port();
    let second = ServerProcess::start(second_port, Some(&data));
    let list = http_request(second_port, "GET", "/posts", None);
    assert_eq!(list.status, 200, "{}", list.body);
    assert_eq!(
        body_json(&list),
        json!([{"id": 1, "title": "First post edited", "published": false}])
    );
    let created = http_request(
        second_port,
        "POST",
        "/posts",
        Some(r#"{"title":"Third post","published":true}"#),
    );
    assert_eq!(created.status, 201, "{}", created.body);
    assert_eq!(
        body_json(&created),
        json!({"id": 3, "title": "Third post", "published": true})
    );
    let saved: Json = serde_json::from_str(&std::fs::read_to_string(&data).unwrap()).expect("JSON");
    assert_eq!(saved["next_id"], 4, "{saved}");
    assert_eq!(saved["records"].as_array().unwrap().len(), 2, "{saved}");
    let shown = http_request(second_port, "GET", "/posts/1", None);
    assert_eq!(shown.status, 200, "{}", shown.body);
    assert_eq!(body_json(&shown)["title"], "First post edited");
    drop(second);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn corrupt_store_file_answers_500_and_leaves_bytes_untouched() {
    let dir = temp_dir("corrupt");
    let cases: [(&str, &[u8]); 7] = [
        ("syntax.json", b"{not json\n"),
        ("empty.json", b""),
        ("shape.json", br#"{"next_id": 1}"#),
        (
            "next-id.json",
            br#"{"next_id": 1, "records": [{"id": 1, "title": "Old", "published": false}]}"#,
        ),
        (
            "zero-id.json",
            br#"{"next_id": 2, "records": [{"id": 0, "title": "Old", "published": false}]}"#,
        ),
        (
            "wrong-type.json",
            br#"{"next_id": 2, "records": [{"id": 1, "title": 7, "published": false}]}"#,
        ),
        (
            "unknown-field.json",
            br#"{"next_id": 2, "records": [{"id": 1, "title": "Old", "published": false, "extra": 1}]}"#,
        ),
    ];
    for (name, bytes) in cases {
        let data = dir.join(name);
        std::fs::write(&data, bytes).unwrap();
        let port = free_port();
        let server = ServerProcess::start(port, Some(&data));

        for (method, path, body) in [
            ("GET", "/posts", None),
            (
                "POST",
                "/posts",
                Some(r#"{"title":"Valid","published":false}"#),
            ),
            ("GET", "/posts/1", None),
            ("DELETE", "/posts/1", None),
        ] {
            let response = http_request(port, method, path, body);
            assert_eq!(
                response.status, 500,
                "{name}: {method} {path}: {}",
                response.body
            );
            let error = body_json(&response)["error"]
                .as_str()
                .unwrap_or_else(|| panic!("{name}: no error string: {}", response.body))
                .to_string();
            assert!(
                error.starts_with("core store: "),
                "{name}: unexpected error text: {error}"
            );
            assert!(
                error.contains(&data.display().to_string()),
                "{name}: the error must name the file: {error}"
            );
        }

        // The corrupt file is never rewritten or replaced, and no temp file is left.
        assert_eq!(std::fs::read(&data).unwrap(), bytes, "{name}");
        let leftovers: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|file| file != name && !file.ends_with(".lock"))
            .collect();
        assert!(leftovers.is_empty(), "{name}: extra files: {leftovers:?}");

        // Once the file is repaired, the running process recovers on its next
        // request without a restart and serves the repaired records.
        let repaired =
            br#"{"next_id": 2, "records": [{"id": 1, "title": "Fixed", "published": false}]}"#;
        std::fs::write(&data, repaired).unwrap();
        let list = http_request(port, "GET", "/posts", None);
        assert_eq!(list.status, 200, "{name}: {}", list.body);
        assert_eq!(
            body_json(&list),
            json!([{ "id": 1, "title": "Fixed", "published": false }]),
            "{name}"
        );
        let revision = iron_up::revision(&program()).unwrap();
        assert_eq!(list.header("x-iron-core-revision"), Some(revision.as_str()));
        assert!(
            list.header("x-iron-core-revision").is_some(),
            "{name}: the revision header is on JSON answers"
        );
        let missing = http_request(port, "GET", "/posts/2", None);
        assert_eq!(missing.status, 404, "{name}: {}", missing.body);
        assert_eq!(
            missing.header("x-iron-core-revision"),
            Some(revision.as_str())
        );
        drop(server);
        std::fs::remove_file(&data).unwrap();
    }

    // A path that cannot be read (a directory) also answers 500 and is left alone.
    let folder = dir.join("as-directory");
    std::fs::create_dir_all(&folder).unwrap();
    let port = free_port();
    let server = ServerProcess::start(port, Some(&folder));
    let response = http_request(port, "GET", "/posts", None);
    assert_eq!(response.status, 500, "{}", response.body);
    let error = body_json(&response)["error"].as_str().unwrap().to_string();
    assert!(error.starts_with("core store: "), "{error}");
    assert!(
        error.contains(&folder.display().to_string()),
        "the error must name the path: {error}"
    );
    assert!(
        std::fs::read_dir(&folder).unwrap().next().is_none(),
        "the directory stays empty"
    );
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_failed_write_leaves_the_store_file_and_reads_unchanged() {
    let dir = temp_dir("save-failure");
    let folder = dir.join("store");
    let data = folder.join("data.json");
    let lock = folder.join(".data.json.lock");
    let port = free_port();
    let server = ServerProcess::start(port, Some(&data));

    // A missing file (and folder) starts empty.
    let list = http_request(port, "GET", "/posts", None);
    assert_eq!(list.status, 200, "{}", list.body);
    assert_eq!(body_json(&list), json!([]));

    // The first create cannot save because the folder is missing.
    let failed = http_request(
        port,
        "POST",
        "/posts",
        Some(r#"{"title":"Not saved","published":false}"#),
    );
    assert_eq!(failed.status, 500, "{}", failed.body);
    let error = body_json(&failed)["error"].as_str().unwrap().to_string();
    assert!(error.starts_with("core store: "), "{error}");
    assert!(!data.exists());

    // After the folder exists the store is still empty and next_id is 1.
    std::fs::create_dir_all(&folder).unwrap();
    let list = http_request(port, "GET", "/posts", None);
    assert_eq!(body_json(&list), json!([]));
    let created = http_request(
        port,
        "POST",
        "/posts",
        Some(r#"{"title":"Saved","published":false}"#),
    );
    assert_eq!(created.status, 201, "{}", created.body);
    assert_eq!(
        body_json(&created),
        json!({"id": 1, "title": "Saved", "published": false})
    );

    // A failed update writes nothing: a folder where the lock file goes makes
    // the lock fail. The store file is still readable, so reads keep showing
    // the saved record and the file on disk is unchanged.
    std::fs::remove_file(&lock).unwrap();
    std::fs::create_dir(&lock).unwrap();
    let failed = http_request(
        port,
        "PATCH",
        "/posts/1",
        Some(r#"{"title":"Updated but not saved","published":true}"#),
    );
    assert_eq!(failed.status, 500, "{}", failed.body);
    let error = body_json(&failed)["error"].as_str().unwrap().to_string();
    assert!(error.starts_with("core store: "), "{error}");
    let shown = http_request(port, "GET", "/posts/1", None);
    assert_eq!(shown.status, 200, "{}", shown.body);
    assert_eq!(
        body_json(&shown),
        json!({"id": 1, "title": "Saved", "published": false})
    );
    let on_disk: Json = serde_json::from_str(&std::fs::read_to_string(&data).unwrap()).unwrap();
    assert_eq!(
        on_disk["records"],
        json!([{"id": 1, "title": "Saved", "published": false}]),
        "{on_disk}"
    );

    // A failed destroy also leaves the record and the file in place.
    let failed = http_request(port, "DELETE", "/posts/1", None);
    assert_eq!(failed.status, 500, "{}", failed.body);
    let shown = http_request(port, "GET", "/posts/1", None);
    assert_eq!(shown.status, 200, "{}", shown.body);
    assert_eq!(body_json(&shown)["title"], "Saved");

    // Remove the blocking folder: the lock file works again and writes resume
    // from the state on disk, with no temporary file left behind.
    std::fs::remove_dir(&lock).unwrap();
    let created = http_request(
        port,
        "POST",
        "/posts",
        Some(r#"{"title":"Second","published":false}"#),
    );
    assert_eq!(created.status, 201, "{}", created.body);
    assert_eq!(
        body_json(&created),
        json!({"id": 2, "title": "Second", "published": false})
    );
    let saved: Json = serde_json::from_str(&std::fs::read_to_string(&data).unwrap()).unwrap();
    assert_eq!(saved["next_id"], 3, "{saved}");
    assert_eq!(
        saved["records"],
        json!([
            {"id": 1, "title": "Saved", "published": false},
            {"id": 2, "title": "Second", "published": false}
        ]),
        "{saved}"
    );
    let leftovers: Vec<String> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name != "data.json" && name != ".data.json.lock")
        .collect();
    assert!(leftovers.is_empty(), "extra files: {leftovers:?}");

    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn exhausted_record_id_space_answers_500_and_keeps_the_store() {
    let dir = temp_dir("id-space");
    let data = dir.join("data.json");
    // i64::MAX - 1 is the last id that can be assigned and saved with a valid next_id.
    std::fs::write(&data, br#"{"next_id": 9223372036854775806, "records": []}"#).unwrap();
    let port = free_port();
    let server = ServerProcess::start(port, Some(&data));
    let created = http_request(
        port,
        "POST",
        "/posts",
        Some(r#"{"title":"Last id","published":false}"#),
    );
    assert_eq!(created.status, 201, "{}", created.body);
    assert_eq!(body_json(&created)["id"].as_i64(), Some(i64::MAX - 1));
    let saved: Json = serde_json::from_str(&std::fs::read_to_string(&data).unwrap()).unwrap();
    assert_eq!(saved["next_id"].as_i64(), Some(i64::MAX), "{saved}");

    // The next create cannot advance next_id: 500, no state change, no write.
    let before = std::fs::read(&data).unwrap();
    let failed = http_request(
        port,
        "POST",
        "/posts",
        Some(r#"{"title":"Overflow","published":false}"#),
    );
    assert_eq!(failed.status, 500, "{}", failed.body);
    let error = body_json(&failed)["error"].as_str().unwrap().to_string();
    assert_eq!(error, "core store: record id space is exhausted");
    let list = http_request(port, "GET", "/posts", None);
    assert_eq!(list.status, 200, "{}", list.body);
    let body = body_json(&list);
    let records = body.as_array().unwrap();
    assert_eq!(records.len(), 1, "{body}");
    assert_eq!(records[0]["id"].as_i64(), Some(i64::MAX - 1));
    assert_eq!(records[0]["title"], "Last id");
    assert_eq!(
        std::fs::read(&data).unwrap(),
        before,
        "the file stays as it was"
    );
    drop(server);

    // A restart still loads next_id = i64::MAX and refuses another create.
    let second_port = free_port();
    let second = ServerProcess::start(second_port, Some(&data));
    let failed = http_request(
        second_port,
        "POST",
        "/posts",
        Some(r#"{"title":"Overflow again","published":false}"#),
    );
    assert_eq!(failed.status, 500, "{}", failed.body);
    let list = http_request(second_port, "GET", "/posts", None);
    assert_eq!(list.status, 200, "{}", list.body);
    assert_eq!(body_json(&list).as_array().unwrap().len(), 1);
    drop(second);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn query_parameters_paginate_and_bad_queries_are_refused() {
    let port = free_port();
    let server = ServerProcess::start(port, None);
    let revision = iron_up::revision(&program()).unwrap();
    for title in ["One", "Two", "Three"] {
        let created = http_request(
            port,
            "POST",
            "/posts",
            Some(&format!("{{\"title\":\"{title}\",\"published\":false}}")),
        );
        assert_eq!(created.status, 201, "{}", created.body);
        assert_eq!(
            created.header("x-iron-core-revision"),
            Some(revision.as_str())
        );
    }

    let ids = |path: &str| -> Vec<i64> {
        let response = http_request(port, "GET", path, None);
        assert_eq!(response.status, 200, "{path}: {}", response.body);
        assert_eq!(
            response.header("x-iron-core-revision"),
            Some(revision.as_str())
        );
        body_json(&response)
            .as_array()
            .unwrap()
            .iter()
            .map(|record| record["id"].as_i64().unwrap())
            .collect()
    };
    assert_eq!(ids("/posts"), vec![1, 2, 3]);
    assert_eq!(ids("/posts?limit=2&offset=0"), vec![1, 2]);
    assert_eq!(ids("/posts?limit=2&offset=2"), vec![3]);
    assert_eq!(ids("/posts?limit=1&offset=1"), vec![2]);
    assert_eq!(ids("/posts?offset=3"), Vec::<i64>::new());
    assert_eq!(ids("/posts?limit=100"), vec![1, 2, 3]);

    // Unknown, repeated, missing or out-of-range parameters are refused with
    // 400 and never touch the store.
    for query in [
        "limit=0",
        "limit=101",
        "limit=abc",
        "limit=-1",
        "limit=",
        "offset=-1",
        "offset=abc",
        "offset=",
        "unknown=1",
        "limit=1&limit=2",
        "offset=0&offset=1",
        "limit",
        "limit=2&extra=3",
    ] {
        let path = format!("/posts?{query}");
        let response = http_request(port, "GET", &path, None);
        assert_eq!(response.status, 400, "{path}: {}", response.body);
        let error = body_json(&response)["error"].as_str().unwrap().to_string();
        assert!(
            error.starts_with("invalid query: "),
            "{path}: unexpected error: {error}"
        );
        assert_eq!(
            response.header("x-iron-core-revision"),
            Some(revision.as_str())
        );
    }
    assert_eq!(ids("/posts"), vec![1, 2, 3]);

    // Member routes answer 400 with the same revision header.
    let bad_id = http_request(port, "GET", "/posts/abc", None);
    assert_eq!(bad_id.status, 400, "{}", bad_id.body);
    assert_eq!(body_json(&bad_id), json!({"error": "invalid id"}));
    assert_eq!(
        bad_id.header("x-iron-core-revision"),
        Some(revision.as_str())
    );
    drop(server);
}

#[test]
fn two_processes_share_one_store_file_and_reload_under_the_lock() {
    let dir = temp_dir("two-process");
    let data = dir.join("data.json");
    let port_a = free_port();
    let port_b = free_port();
    let a = ServerProcess::start(port_a, Some(&data));
    let b = ServerProcess::start(port_b, Some(&data));

    // B reads first, while the file does not exist yet.
    let list = http_request(port_b, "GET", "/posts", None);
    assert_eq!(list.status, 200, "{}", list.body);
    assert_eq!(body_json(&list), json!([]));
    let created = http_request(
        port_a,
        "POST",
        "/posts",
        Some(r#"{"title":"From A","published":false}"#),
    );
    assert_eq!(created.status, 201, "{}", created.body);
    assert_eq!(body_json(&created)["id"], 1);

    // B's read reloads the file from disk, so it sees the record A wrote
    // without a write of its own.
    let list = http_request(port_b, "GET", "/posts", None);
    assert_eq!(list.status, 200, "{}", list.body);
    assert_eq!(
        body_json(&list),
        json!([{"id": 1, "title": "From A", "published": false}])
    );
    let shown = http_request(port_b, "GET", "/posts/1", None);
    assert_eq!(shown.status, 200, "{}", shown.body);
    assert_eq!(body_json(&shown)["title"], "From A");

    // B's write reloads the file under the lock first, so it gets id 2 and
    // keeps the record A wrote.
    let created = http_request(
        port_b,
        "POST",
        "/posts",
        Some(r#"{"title":"From B","published":false}"#),
    );
    assert_eq!(created.status, 201, "{}", created.body);
    assert_eq!(
        body_json(&created),
        json!({"id": 2, "title": "From B", "published": false})
    );

    // A's next write reloads too: id 3, never a reused id.
    let created = http_request(
        port_a,
        "POST",
        "/posts",
        Some(r#"{"title":"From A again","published":false}"#),
    );
    assert_eq!(created.status, 201, "{}", created.body);
    assert_eq!(body_json(&created)["id"], 3);

    let titles = |port: u16| -> Vec<String> {
        let list = http_request(port, "GET", "/posts", None);
        assert_eq!(list.status, 200, "{}", list.body);
        body_json(&list)
            .as_array()
            .unwrap()
            .iter()
            .map(|record| record["title"].as_str().unwrap().to_string())
            .collect()
    };
    // A wrote last, so its memory and the file agree on three records.
    assert_eq!(titles(port_a), vec!["From A", "From B", "From A again"]);
    let saved: Json = serde_json::from_str(&std::fs::read_to_string(&data).unwrap()).unwrap();
    assert_eq!(saved["next_id"], 4, "{saved}");
    assert_eq!(saved["records"].as_array().unwrap().len(), 3, "{saved}");

    // B has not written since its own create: its next read still reloads the
    // file and shows A's third record.
    assert_eq!(titles(port_b), vec!["From A", "From B", "From A again"]);
    // A one-record read reloads too: B wrote last.
    let shown = http_request(port_a, "GET", "/posts/3", None);
    assert_eq!(shown.status, 200, "{}", shown.body);
    assert_eq!(body_json(&shown)["title"], "From A again");
    let created = http_request(
        port_b,
        "POST",
        "/posts",
        Some(r#"{"title":"From B again","published":false}"#),
    );
    assert_eq!(created.status, 201, "{}", created.body);
    assert_eq!(body_json(&created)["id"], 4);
    assert_eq!(
        titles(port_b),
        vec!["From A", "From B", "From A again", "From B again"]
    );
    // A reads B's fourth record right away, with no write in between.
    assert_eq!(
        titles(port_a),
        vec!["From A", "From B", "From A again", "From B again"]
    );

    // An update in B is visible to A on its next read, without a write from A.
    let updated = http_request(
        port_b,
        "PATCH",
        "/posts/2",
        Some(r#"{"title":"From B edited","published":false}"#),
    );
    assert_eq!(updated.status, 200, "{}", updated.body);
    assert_eq!(body_json(&updated)["title"], "From B edited");
    assert_eq!(
        titles(port_a),
        vec!["From A", "From B edited", "From A again", "From B again"]
    );

    // A delete in A is visible to B on its next read and one-record lookup.
    let deleted = http_request(port_a, "DELETE", "/posts/3", None);
    assert_eq!(deleted.status, 204, "{}", deleted.body);
    let gone = http_request(port_b, "GET", "/posts/3", None);
    assert_eq!(gone.status, 404, "{}", gone.body);
    assert_eq!(body_json(&gone), json!({"error": "Post not found"}));
    assert_eq!(
        titles(port_b),
        vec!["From A", "From B edited", "From B again"]
    );

    // The store on disk agrees and the lock file sits beside it.
    let saved: Json = serde_json::from_str(&std::fs::read_to_string(&data).unwrap()).unwrap();
    assert_eq!(saved["next_id"], 5, "{saved}");
    assert_eq!(saved["records"].as_array().unwrap().len(), 3, "{saved}");
    assert!(
        dir.join(".data.json.lock").is_file(),
        "the store lock file is made beside the store"
    );
    let leftovers: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name != "data.json" && !name.ends_with(".lock"))
        .collect();
    assert!(leftovers.is_empty(), "extra files: {leftovers:?}");
    drop(a);
    drop(b);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn concurrent_writers_share_one_store_file_without_lost_records() {
    let dir = temp_dir("concurrent-writers");
    let data = dir.join("data.json");
    let port_a = free_port();
    let port_b = free_port();
    let a = ServerProcess::start(port_a, Some(&data));
    let b = ServerProcess::start(port_b, Some(&data));

    // Two processes write at the same time. The file lock must serialize them
    // so every id is distinct and no record is lost.
    let barrier = Arc::new(Barrier::new(2));
    let mut handles = Vec::new();
    for (port, label) in [(port_a, "A"), (port_b, "B")] {
        let barrier = Arc::clone(&barrier);
        handles.push(std::thread::spawn(move || {
            barrier.wait();
            let mut ids = Vec::new();
            for index in 1..=5 {
                let body = format!(r#"{{"title":"{label}-{index}","published":false}}"#);
                let response = http_request(port, "POST", "/posts", Some(&body));
                assert_eq!(response.status, 201, "{}", response.body);
                ids.push(body_json(&response)["id"].as_i64().unwrap());
            }
            ids
        }));
    }
    let mut ids: Vec<i64> = handles
        .into_iter()
        .flat_map(|handle| handle.join().unwrap())
        .collect();
    ids.sort_unstable();
    assert_eq!(ids, (1..=10).collect::<Vec<i64>>());

    let mut expected: Vec<String> = (1..=5)
        .flat_map(|index| [format!("A-{index}"), format!("B-{index}")])
        .collect();
    expected.sort();
    for port in [port_a, port_b] {
        let list = http_request(port, "GET", "/posts", None);
        assert_eq!(list.status, 200, "{}", list.body);
        let body = body_json(&list);
        let records = body.as_array().unwrap();
        assert_eq!(records.len(), 10, "{body}");
        let mut titles: Vec<String> = records
            .iter()
            .map(|record| record["title"].as_str().unwrap().to_string())
            .collect();
        titles.sort();
        assert_eq!(titles, expected);
    }
    let saved: Json = serde_json::from_str(&std::fs::read_to_string(&data).unwrap()).unwrap();
    assert_eq!(saved["next_id"], 11, "{saved}");
    assert_eq!(saved["records"].as_array().unwrap().len(), 10, "{saved}");
    let leftovers: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name != "data.json" && !name.ends_with(".lock"))
        .collect();
    assert!(leftovers.is_empty(), "extra files: {leftovers:?}");
    drop(a);
    drop(b);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_held_store_lock_times_out_with_500_and_the_next_write_succeeds() {
    let dir = temp_dir("lock-timeout");
    let data = dir.join("data.json");
    let lock_path = dir.join(".data.json.lock");
    let port = free_port();
    let server = ServerProcess::start(port, Some(&data));
    let seeded = http_request(
        port,
        "POST",
        "/posts",
        Some(r#"{"title":"Existing","published":false}"#),
    );
    assert_eq!(seeded.status, 201, "{}", seeded.body);
    let before_lock = std::fs::read(&data).unwrap();
    let lock_file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .unwrap();
    lock_file.lock().unwrap();
    // A read does not need the write lock and still sees the saved record.
    let listed = http_request(port, "GET", "/posts", None);
    assert_eq!(listed.status, 200, "{}", listed.body);
    assert_eq!(
        body_json(&listed),
        json!([{"id": 1, "title": "Existing", "published": false}])
    );
    let timed_out_write = |method: &str, path: &str, body: Option<&str>| {
        let started = Instant::now();
        let response = http_request(port, method, path, body);
        let waited = started.elapsed();
        assert_eq!(response.status, 500, "{method} {path}: {}", response.body);
        assert!(
            response
                .body
                .contains("the store lock is still held after 2000 ms; try again"),
            "{method} {path}: {}",
            response.body
        );
        assert!(
            waited >= Duration::from_millis(1900) && waited < Duration::from_secs(10),
            "{method} {path}: the wait is bounded: {waited:?}"
        );
    };
    // Create, update and destroy all use the same bounded lock wait.
    timed_out_write(
        "POST",
        "/posts",
        Some(r#"{"title":"Blocked","published":false}"#),
    );
    timed_out_write(
        "PATCH",
        "/posts/1",
        Some(r#"{"title":"Blocked edit","published":false}"#),
    );
    timed_out_write("DELETE", "/posts/1", None);
    // The refused writes changed nothing: the store bytes are unchanged.
    assert_eq!(
        std::fs::read(&data).unwrap(),
        before_lock,
        "a timed-out write must not change the store file"
    );
    // Once the lock is free, the next write works and uses the next id.
    lock_file.unlock().unwrap();
    drop(lock_file);
    let created = http_request(
        port,
        "POST",
        "/posts",
        Some(r#"{"title":"After unlock","published":false}"#),
    );
    assert_eq!(created.status, 201, "{}", created.body);
    assert_eq!(body_json(&created)["id"], 2);
    let saved: Json = serde_json::from_str(&std::fs::read_to_string(&data).unwrap()).unwrap();
    assert_eq!(saved["next_id"], 3, "{saved}");
    assert_eq!(saved["records"].as_array().unwrap().len(), 2, "{saved}");
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}
