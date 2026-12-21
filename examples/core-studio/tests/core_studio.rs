//! Core Studio tests: the checked-in Iron file matches the emitter, and the
//! real HTTP app behaves like the core interpreter.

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
    assert_eq!(program.model.name, "Post");
    assert_eq!(program.resource.segment, "posts");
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
    for (field, value) in program.model.fields.iter().zip(&record.fields) {
        if field.name == "id" {
            continue;
        }
        object.insert(field.name.clone(), value_json(value));
    }
    Json::Object(object).to_string()
}

fn record_value(program: &Program, record: &Record) -> Json {
    let mut object = serde_json::Map::new();
    for (field, value) in program.model.fields.iter().zip(&record.fields) {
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
    let program = program();
    let app = app();
    let script =
        iron_up::compiled::behavior_script(&program).expect("the blog tree has a behavior script");
    let mut interpreter = Interpreter::new(program.clone()).expect("the interpreter starts");
    for (step, request) in script.iter().enumerate() {
        let expected = interpreter.handle(request);
        let response = match request {
            CoreRequest::Index => app.call(Request::get("/posts")).await,
            CoreRequest::Show { id } => app.call(Request::get(format!("/posts/{id}"))).await,
            CoreRequest::Create { record } => {
                app.call(Request::post("/posts").json(record_json(&program, record)))
                    .await
            }
            CoreRequest::Update { id, record } => {
                app.call(Request::patch(format!("/posts/{id}")).json(record_json(&program, record)))
                    .await
            }
            CoreRequest::Destroy { id } => app.call(Request::delete(format!("/posts/{id}"))).await,
        };
        assert_eq!(
            response.status.code(),
            expected.status,
            "step {step} {request:?}: {}",
            response.body_string()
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
