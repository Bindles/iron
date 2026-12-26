//! Core Catalog tests: the checked-in Iron file matches the emitter, the real
//! JSON app matches the core interpreter for the whole behavior script, SQLite
//! keeps records, migrations and foreign-key rules across restarts, nested
//! routes filter and override the parent key, and HTML is opt-in with forms,
//! escaping and 303 redirects.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use core_catalog::build_with;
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
    build_with(Config::new("core-catalog").without_csrf()).expect("the core-catalog app builds")
}

#[test]
fn checked_in_views_are_canonical_printings_of_the_tree() {
    let program = program();
    for (path, language) in [
        ("core/views/studio.rb", Language::Ruby),
        ("core/views/studio.py", Language::Python),
        ("core/views/studio.rs", Language::Rust),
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
    assert_eq!(program, iron_up::demo::studio_program());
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
}

fn value_json(value: &Value) -> Json {
    match value {
        Value::Integer(number) => json!(number),
        Value::String(text) => json!(text),
        Value::Bool(flag) => json!(flag),
    }
}

fn record_json(program: &Program, resource: &str, record: &Record) -> String {
    let model = &program
        .units
        .iter()
        .find(|unit| unit.resource.segment == resource)
        .unwrap_or_else(|| panic!("resource `{resource}` exists"))
        .model;
    let mut object = serde_json::Map::new();
    for (field, value) in model.fields.iter().zip(&record.fields) {
        if field.name == "id" {
            continue;
        }
        object.insert(field.name.clone(), value_json(value));
    }
    Json::Object(object).to_string()
}

fn expected_body(program: &Program, resource: &str, response: &iron_up::Response) -> Option<Json> {
    let model = &program
        .units
        .iter()
        .find(|unit| unit.resource.segment == resource)
        .unwrap()
        .model;
    if let Some(message) = &response.error {
        return Some(json!({ "error": message }));
    }
    let record_value = |record: &Record| {
        let mut object = serde_json::Map::new();
        for (field, value) in model.fields.iter().zip(&record.fields) {
            object.insert(field.name.clone(), value_json(value));
        }
        Json::Object(object)
    };
    match &response.body {
        ResponseBody::Empty => None,
        ResponseBody::Record(record) => Some(record_value(record)),
        ResponseBody::Records(records) => {
            Some(Json::Array(records.iter().map(record_value).collect()))
        }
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

fn query_value(value: &Value) -> String {
    match value {
        Value::Integer(number) => number.to_string(),
        Value::String(text) => text.clone(),
        Value::Bool(flag) => flag.to_string(),
    }
}

fn query_escape(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[tokio::test]
async fn http_app_matches_the_interpreter_for_the_behavior_script() {
    assert!(
        std::env::var_os("IRON_CORE_DATA").is_none(),
        "unset IRON_CORE_DATA before running the in-memory parity test"
    );
    let program = program();
    let app = app();
    let revision = iron_up::revision(&program).expect("the tree has a revision");
    let script = iron_up::compiled::behavior_script(&program).expect("the tree has a script");
    let mut interpreter = Interpreter::new(program.clone()).expect("the interpreter starts");
    for (step, request) in script.iter().enumerate() {
        let expected = interpreter.handle(request);
        let resource = match request {
            CoreRequest::Index { resource, .. }
            | CoreRequest::Show { resource, .. }
            | CoreRequest::Create { resource, .. }
            | CoreRequest::Update { resource, .. }
            | CoreRequest::Destroy { resource, .. } => resource.as_str(),
        };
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
                    query.push_str(&format!(
                        "&{}={}",
                        query_escape(name),
                        query_escape(&query_value(value))
                    ));
                }
                if let Some(sort) = sort {
                    query.push_str(&format!(
                        "&sort={}&order={}",
                        query_escape(&sort.field),
                        if sort.descending { "desc" } else { "asc" }
                    ));
                }
                app.call(
                    Request::get(format!("/{resource}?{query}"))
                        .header("accept", "application/json"),
                )
                .await
            }
            CoreRequest::Show { resource, id } => {
                app.call(
                    Request::get(format!("/{resource}/{id}")).header("accept", "application/json"),
                )
                .await
            }
            CoreRequest::Create { resource, record } => {
                app.call(
                    Request::post(format!("/{resource}"))
                        .header("accept", "application/json")
                        .json(record_json(&program, resource, record)),
                )
                .await
            }
            CoreRequest::Update {
                resource,
                id,
                record,
            } => {
                app.call(
                    Request::patch(format!("/{resource}/{id}"))
                        .header("accept", "application/json")
                        .json(record_json(&program, resource, record)),
                )
                .await
            }
            CoreRequest::Destroy { resource, id } => {
                app.call(
                    Request::delete(format!("/{resource}/{id}"))
                        .header("accept", "application/json"),
                )
                .await
            }
        };
        assert_eq!(
            response.status.code(),
            expected.status,
            "step {step} {request:?}: {}",
            response.body_string()
        );
        assert_eq!(
            response.headers.get("x-iron-core-revision"),
            Some(revision.as_str()),
            "step {step} {request:?}"
        );
        assert_eq!(
            actual_body(&response),
            expected_body(&program, resource, &expected),
            "step {step} {request:?}"
        );
    }
}

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "core-catalog-it-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn free_port() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind a free loopback port");
    listener.local_addr().unwrap().port()
}

struct ServerProcess {
    child: Child,
}

impl ServerProcess {
    fn start(port: u16, data: Option<&str>) -> ServerProcess {
        let mut command = Command::new(env!("CARGO_BIN_EXE_core-catalog"));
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
            child: command.spawn().expect("spawn core-catalog"),
        };
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Ok(Some(status)) = server.child.try_wait() {
                panic!("core-catalog exited early with {status}");
            }
            if TcpStream::connect(("127.0.0.1", port)).is_ok() {
                return server;
            }
            if Instant::now() >= deadline {
                panic!("core-catalog did not listen on port {port}");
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
}

impl HttpResponse {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    fn json(&self) -> Json {
        serde_json::from_str(&self.body)
            .unwrap_or_else(|error| panic!("invalid JSON body: {error}\n{}", self.body))
    }
}

fn http_request(
    port: u16,
    method: &str,
    path: &str,
    accept: Option<&str>,
    content_type: Option<&str>,
    body: Option<&str>,
) -> HttpResponse {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect to core-catalog");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let payload = body.unwrap_or("");
    let mut request =
        format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
    if let Some(accept) = accept {
        request.push_str(&format!("Accept: {accept}\r\n"));
    }
    if let Some(content_type) = content_type {
        request.push_str(&format!("Content-Type: {content_type}\r\n"));
    }
    if body.is_some() {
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
    HttpResponse {
        status,
        headers,
        body: String::from_utf8_lossy(&data[end..]).into_owned(),
    }
}

fn post_json(port: u16, path: &str, body: &str) -> HttpResponse {
    http_request(
        port,
        "POST",
        path,
        Some("application/json"),
        Some("application/json"),
        Some(body),
    )
}

fn get_json(port: u16, path: &str) -> HttpResponse {
    http_request(port, "GET", path, Some("application/json"), None, None)
}

fn form_post(port: u16, path: &str, body: &str) -> HttpResponse {
    http_request(
        port,
        "POST",
        path,
        Some("text/html"),
        Some("application/x-www-form-urlencoded"),
        Some(body),
    )
}

#[test]
fn sqlite_store_keeps_records_migrations_filters_and_relations() {
    let dir = temp_dir("sqlite");
    let db = dir.join("core.sqlite3");
    let data = format!("sqlite://{}", db.display());
    let port = free_port();
    let server = ServerProcess::start(port, Some(&data));

    let created = post_json(
        port,
        "/posts",
        r#"{"title":"Alpha","published":true,"views":5}"#,
    );
    assert_eq!(created.status, 201, "{}", created.body);
    assert_eq!(created.json()["id"], 1);
    let duplicate = post_json(
        port,
        "/posts",
        r#"{"title":"Alpha","published":false,"views":6}"#,
    );
    assert_eq!(duplicate.status, 422);
    assert_eq!(
        duplicate.json(),
        json!({"error": "A post with that title already exists"})
    );
    let too_small = post_json(
        port,
        "/posts",
        r#"{"title":"Beta","published":false,"views":-1}"#,
    );
    assert_eq!(too_small.status, 422);
    assert_eq!(
        too_small.json(),
        json!({"error": "Views is too small (minimum is 0)"})
    );
    let too_long = post_json(
        port,
        "/posts",
        r#"{"title":"Beta","published":false,"views":10001}"#,
    );
    assert_eq!(too_long.status, 422);
    assert_eq!(
        too_long.json(),
        json!({"error": "Views is too large (maximum is 10000)"})
    );
    let short = post_json(
        port,
        "/posts",
        r#"{"title":"A","published":false,"views":1}"#,
    );
    assert_eq!(short.status, 422);
    assert_eq!(
        short.json(),
        json!({"error": "Title is too short (minimum is 2 characters)"})
    );
    let beta = post_json(
        port,
        "/posts",
        r#"{"title":"Beta","published":false,"views":20}"#,
    );
    assert_eq!(beta.status, 201, "{}", beta.body);
    assert_eq!(beta.json()["id"], 2);
    let gamma = post_json(
        port,
        "/posts",
        r#"{"title":"Gamma","published":true,"views":10}"#,
    );
    assert_eq!(gamma.status, 201, "{}", gamma.body);
    assert_eq!(gamma.json()["id"], 3);

    // Filters, sorts, errors and typed query checks.
    let filtered = get_json(port, "/posts?published=true&sort=views&order=desc");
    assert_eq!(filtered.status, 200);
    let ids: Vec<i64> = filtered
        .json()
        .as_array()
        .unwrap()
        .iter()
        .map(|record| record["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, vec![3, 1]);
    let ascending = get_json(port, "/posts?sort=views&order=asc");
    let ids: Vec<i64> = ascending
        .json()
        .as_array()
        .unwrap()
        .iter()
        .map(|record| record["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, vec![1, 3, 2]);
    let titled = get_json(port, "/posts?title=Alpha");
    assert_eq!(
        titled.json(),
        json!([{"id": 1, "title": "Alpha", "published": true, "views": 5}])
    );
    for (path, error) in [
        ("/posts?views=5", "invalid query: unknown filter `views`"),
        (
            "/posts?published=maybe",
            "invalid query: filter `published` needs a boolean value",
        ),
        (
            "/posts?limit=abc",
            "invalid query: `limit` must be an integer from 1 to 100",
        ),
        (
            "/posts?published=true&published=true",
            "invalid query: duplicate `published` parameter",
        ),
        (
            "/posts?sort=published",
            "invalid query: `sort` must be one of: title, views",
        ),
        ("/posts?order=desc", "invalid query: `order` needs `sort`"),
    ] {
        let response = get_json(port, path);
        assert_eq!(response.status, 400, "{path}: {}", response.body);
        assert_eq!(response.json(), json!({"error": error}), "{path}");
    }

    // Nested routes filter by the parent id and override the body key.
    let nested_create = post_json(
        port,
        "/posts/2/comments",
        r#"{"body":"Hello","pinned":false,"post_id":999}"#,
    );
    assert_eq!(nested_create.status, 201, "{}", nested_create.body);
    assert_eq!(nested_create.json()["post_id"], 2);
    let orphan = post_json(
        port,
        "/posts/999/comments",
        r#"{"body":"Orphan","pinned":false,"post_id":999}"#,
    );
    assert_eq!(orphan.status, 422, "{}", orphan.body);
    assert_eq!(orphan.json(), json!({"error": "Post must exist"}));
    let note = post_json(
        port,
        "/posts/2/notes",
        r#"{"text":"Keep","archived":false,"post_id":2}"#,
    );
    assert_eq!(note.status, 201, "{}", note.body);
    assert_eq!(note.json()["post_id"], 2);
    assert_eq!(
        get_json(port, "/posts/2/comments")
            .json()
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(get_json(port, "/posts/1/comments")
        .json()
        .as_array()
        .unwrap()
        .is_empty());
    let nested_update = http_request(
        port,
        "PATCH",
        "/posts/2/comments/1",
        Some("application/json"),
        Some("application/json"),
        Some(r#"{"body":"Edited","pinned":false,"post_id":1}"#),
    );
    assert_eq!(nested_update.status, 200, "{}", nested_update.body);
    assert_eq!(nested_update.json()["post_id"], 2);

    // Member actions under a nested route stay scoped to that parent: a child
    // of post 2 is not visible, movable or deletable under post 1.
    let wrong_parent_show = get_json(port, "/posts/1/comments/1");
    assert_eq!(wrong_parent_show.status, 404, "{}", wrong_parent_show.body);
    assert_eq!(
        wrong_parent_show.json(),
        json!({"error": "Comment not found"})
    );
    let direct_show = get_json(port, "/comments/1");
    assert_eq!(direct_show.status, 200, "{}", direct_show.body);
    let wrong_parent_update = http_request(
        port,
        "PATCH",
        "/posts/1/comments/1",
        Some("application/json"),
        Some("application/json"),
        Some(r#"{"body":"Moved","pinned":false,"post_id":1}"#),
    );
    assert_eq!(
        wrong_parent_update.status, 404,
        "{}",
        wrong_parent_update.body
    );
    assert_eq!(
        wrong_parent_update.json(),
        json!({"error": "Comment not found"})
    );
    let wrong_parent_delete = http_request(
        port,
        "DELETE",
        "/posts/1/comments/1",
        Some("application/json"),
        None,
        None,
    );
    assert_eq!(
        wrong_parent_delete.status, 404,
        "{}",
        wrong_parent_delete.body
    );
    let still_there = get_json(port, "/posts/2/comments");
    assert_eq!(still_there.json()[0]["body"], "Edited");
    let bad_parent_key = get_json(port, "/posts/abc/comments");
    assert_eq!(bad_parent_key.status, 400, "{}", bad_parent_key.body);
    assert_eq!(
        bad_parent_key.json(),
        json!({"error": "invalid query: `post_id` must be an integer"})
    );

    // Guards, restrict and cascade.
    let published_guard = http_request(
        port,
        "DELETE",
        "/posts/1",
        Some("application/json"),
        None,
        None,
    );
    assert_eq!(published_guard.status, 409);
    assert_eq!(
        published_guard.json(),
        json!({"error": "Published posts cannot be deleted"})
    );
    let restricted = http_request(
        port,
        "DELETE",
        "/posts/2",
        Some("application/json"),
        None,
        None,
    );
    assert_eq!(restricted.status, 409, "{}", restricted.body);
    assert_eq!(
        restricted.json(),
        json!({"error": "Cannot delete Post while Note records reference it"})
    );
    let delete_note = http_request(
        port,
        "DELETE",
        "/notes/1",
        Some("application/json"),
        None,
        None,
    );
    assert_eq!(delete_note.status, 204, "{}", delete_note.body);
    let deleted = http_request(
        port,
        "DELETE",
        "/posts/2",
        Some("application/json"),
        None,
        None,
    );
    assert_eq!(deleted.status, 204, "{}", deleted.body);
    let gone = get_json(port, "/comments/1");
    assert_eq!(gone.status, 404);
    assert_eq!(gone.json(), json!({"error": "Comment not found"}));

    // The write went through a transaction and the schema has version 1,
    // foreign keys, unique and index constraints.
    {
        let conn = iron::rusqlite::Connection::open(&db).expect("open the sqlite file");
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, 1);
        let posts: i64 = conn
            .query_row("SELECT COUNT(*) FROM posts", [], |row| row.get(0))
            .unwrap();
        assert_eq!(posts, 2);
        let comments_sql: String = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'comments'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(comments_sql.contains("ON DELETE CASCADE"), "{comments_sql}");
        let notes_sql: String = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'notes'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(notes_sql.contains("ON DELETE RESTRICT"), "{notes_sql}");
        let indexes: Vec<String> = conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'index' AND tbl_name = 'posts'")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(|row| row.unwrap())
            .collect();
        for index in ["idx_posts_published", "idx_posts_title", "idx_posts_views"] {
            assert!(indexes.iter().any(|name| name == index), "{indexes:?}");
        }
    }

    // A restart sees the same rows and continues the id sequence.
    drop(server);
    let restarted = ServerProcess::start(port, Some(&data));
    let listed = get_json(port, "/posts");
    assert_eq!(listed.status, 200);
    let ids: Vec<i64> = listed
        .json()
        .as_array()
        .unwrap()
        .iter()
        .map(|record| record["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, vec![1, 3]);
    let delta = post_json(
        port,
        "/posts",
        r#"{"title":"Delta","published":false,"views":3}"#,
    );
    assert_eq!(delta.status, 201, "{}", delta.body);
    assert_eq!(delta.json()["id"], 4);
    drop(restarted);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn html_is_opt_in_with_forms_escaping_and_redirects() {
    let dir = temp_dir("html");
    let db = dir.join("html.sqlite3");
    let data = format!("sqlite://{}", db.display());
    let port = free_port();
    let server = ServerProcess::start(port, Some(&data));

    // JSON stays the default for a missing or explicit JSON Accept.
    let default = get_json(port, "/posts");
    assert_eq!(default.status, 200);
    assert_eq!(default.json(), json!([]));
    let no_accept = http_request(port, "GET", "/posts", None, None, None);
    assert_eq!(no_accept.status, 200);
    assert_eq!(no_accept.json(), json!([]));
    let mixed = http_request(
        port,
        "GET",
        "/posts",
        Some("text/html, application/json"),
        None,
        None,
    );
    assert_eq!(mixed.status, 200);
    assert_eq!(mixed.json(), json!([]));

    // Query errors negotiate HTML too: HTML Accept gets an HTML error page,
    // JSON Accept keeps the JSON error object.
    let html_bad_query = http_request(port, "GET", "/posts?bogus=1", Some("text/html"), None, None);
    assert_eq!(html_bad_query.status, 400, "{}", html_bad_query.body);
    assert!(
        html_bad_query
            .header("content-type")
            .unwrap_or("")
            .contains("text/html"),
        "{}",
        html_bad_query.body
    );
    assert!(
        html_bad_query.body.contains("<h1>Error</h1>"),
        "{}",
        html_bad_query.body
    );
    assert!(
        html_bad_query
            .body
            .contains("invalid query: unknown filter `bogus`"),
        "{}",
        html_bad_query.body
    );
    let json_bad_query = get_json(port, "/posts?bogus=1");
    assert_eq!(json_bad_query.status, 400, "{}", json_bad_query.body);
    assert_eq!(
        json_bad_query.json(),
        json!({"error": "invalid query: unknown filter `bogus`"})
    );

    let index = http_request(port, "GET", "/posts", Some("text/html"), None, None);
    assert_eq!(index.status, 200, "{}", index.body);
    assert!(index
        .header("content-type")
        .unwrap_or("")
        .contains("text/html"));
    assert!(index.body.contains("<h1>Post</h1>"), "{}", index.body);
    assert!(index.body.contains("href=\"/posts/new\""), "{}", index.body);

    let new_form = http_request(port, "GET", "/posts/new", Some("text/html"), None, None);
    assert_eq!(new_form.status, 200, "{}", new_form.body);
    for needle in [
        "<form method=\"post\" action=\"/posts\">",
        "name=\"title\"",
        "name=\"published\"",
        "name=\"views\"",
        ">Create</button>",
    ] {
        assert!(
            new_form.body.contains(needle),
            "missing {needle}: {}",
            new_form.body
        );
    }

    let created = form_post(port, "/posts", "title=Hello+World&published=false&views=5");
    assert_eq!(created.status, 303, "{}", created.body);
    assert_eq!(created.header("location"), Some("/posts/1"));
    let stored = get_json(port, "/posts/1");
    assert_eq!(
        stored.json(),
        json!({"id": 1, "title": "Hello World", "published": false, "views": 5})
    );

    let show = http_request(port, "GET", "/posts/1", Some("text/html"), None, None);
    assert_eq!(show.status, 200, "{}", show.body);
    assert!(show.body.contains("Hello World"), "{}", show.body);
    assert!(
        show.body.contains("href=\"/posts/1/edit\""),
        "{}",
        show.body
    );
    assert!(
        show.body.contains("name=\"_method\" value=\"delete\""),
        "{}",
        show.body
    );

    let edit = http_request(port, "GET", "/posts/1/edit", Some("text/html"), None, None);
    assert_eq!(edit.status, 200, "{}", edit.body);
    assert!(edit.body.contains("value=\"Hello World\""), "{}", edit.body);
    assert!(
        edit.body.contains("name=\"_method\" value=\"patch\""),
        "{}",
        edit.body
    );

    let updated = form_post(
        port,
        "/posts/1",
        "_method=patch&title=Changed&published=false&views=7",
    );
    assert_eq!(updated.status, 303, "{}", updated.body);
    assert_eq!(updated.header("location"), Some("/posts/1"));
    assert_eq!(get_json(port, "/posts/1").json()["title"], "Changed");

    // Validation and bad forms answer HTML errors for an HTML client.
    let invalid = form_post(port, "/posts", "title=A&published=false&views=1");
    assert_eq!(invalid.status, 422, "{}", invalid.body);
    assert!(
        invalid.body.contains("Title is too short"),
        "{}",
        invalid.body
    );
    assert!(invalid.body.contains("<h1>Error</h1>"), "{}", invalid.body);
    let incomplete = form_post(port, "/posts", "title=Missing+views&published=false");
    assert_eq!(incomplete.status, 400, "{}", incomplete.body);
    assert!(
        incomplete.body.contains("missing field `views`"),
        "{}",
        incomplete.body
    );
    let duplicate = form_post(port, "/posts", "title=Changed&published=false&views=2");
    assert_eq!(duplicate.status, 422, "{}", duplicate.body);
    assert!(
        duplicate
            .body
            .contains("A post with that title already exists"),
        "{}",
        duplicate.body
    );

    // A controller without `respond html` stays JSON even for text/html.
    let comments = http_request(port, "GET", "/comments", Some("text/html"), None, None);
    assert_eq!(comments.status, 200);
    assert_eq!(comments.json(), json!([]));

    // Escaping applies to record values.
    let escaped = post_json(
        port,
        "/posts",
        r#"{"title":"<b>&\"quote\"","published":false,"views":1}"#,
    );
    assert_eq!(escaped.status, 201, "{}", escaped.body);
    let escaped_id = escaped.json()["id"].as_i64().unwrap();
    let escaped_show = http_request(
        port,
        "GET",
        &format!("/posts/{escaped_id}"),
        Some("text/html"),
        None,
        None,
    );
    assert_eq!(escaped_show.status, 200, "{}", escaped_show.body);
    assert!(
        escaped_show
            .body
            .contains("&lt;b&gt;&amp;&quot;quote&quot;"),
        "{}",
        escaped_show.body
    );
    assert!(!escaped_show.body.contains("<b>&"), "{}", escaped_show.body);

    // HTML delete uses the hidden `_method` override and redirects to the list.
    let deleted = form_post(port, "/posts/1", "_method=delete");
    assert_eq!(deleted.status, 303, "{}", deleted.body);
    assert_eq!(deleted.header("location"), Some("/posts"));
    assert_eq!(get_json(port, "/posts/1").status, 404);
    let index_after = http_request(port, "GET", "/posts", Some("text/html"), None, None);
    assert!(
        !index_after.body.contains("Changed"),
        "{}",
        index_after.body
    );
    assert!(
        index_after.body.contains("&lt;b&gt;"),
        "{}",
        index_after.body
    );

    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}
