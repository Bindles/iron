//! End-to-end checks for `iron describe --json` (card A2-01).

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

fn iron() -> Command {
    Command::new(env!("CARGO_BIN_EXE_iron"))
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "iron-describe-it-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn schema() -> Value {
    let text = std::fs::read_to_string(repo_root().join("conformance/schema/describe.schema.json"))
        .unwrap();
    serde_json::from_str(&text).unwrap()
}

fn describe_json(dir: &Path) -> Value {
    let output = iron()
        .args(["describe", "--json"])
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "describe failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n");
    serde_json::from_str(&text).expect("describe prints JSON")
}

/// A small validator for the JSON Schema keywords the describe schema uses.
fn validate(schema: &Value, value: &Value, path: &str) -> Result<(), String> {
    if let Some(expected) = schema.get("const") {
        if value != expected {
            return Err(format!("{path}: expected const {expected}, got {value}"));
        }
    }
    if let Some(types) = schema.get("type") {
        let ok = match types {
            Value::String(kind) => type_matches(kind, value),
            Value::Array(list) => list
                .iter()
                .any(|kind| kind.as_str().is_some_and(|kind| type_matches(kind, value))),
            _ => true,
        };
        if !ok {
            return Err(format!("{path}: wrong type for {value}"));
        }
    }
    if let Some(min) = schema.get("minLength").and_then(Value::as_u64) {
        if let Some(text) = value.as_str() {
            if (text.chars().count() as u64) < min {
                return Err(format!("{path}: shorter than {min}"));
            }
        }
    }
    if let Some(required) = schema.get("required").and_then(Value::as_array) {
        let object = value
            .as_object()
            .ok_or_else(|| format!("{path}: required applies to a non-object"))?;
        for key in required {
            let key = key.as_str().unwrap();
            if !object.contains_key(key) {
                return Err(format!("{path}: missing key `{key}`"));
            }
        }
    }
    if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
        if let Some(object) = value.as_object() {
            for (key, subschema) in properties {
                if let Some(child) = object.get(key) {
                    validate(subschema, child, &format!("{path}.{key}"))?;
                }
            }
        }
    }
    if let Some(items) = schema.get("items") {
        if let Some(array) = value.as_array() {
            for (index, item) in array.iter().enumerate() {
                validate(items, item, &format!("{path}[{index}]"))?;
            }
        }
    }
    Ok(())
}

fn type_matches(kind: &str, value: &Value) -> bool {
    match kind {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "number" => value.is_number(),
        "integer" => value.is_i64() || value.is_u64(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        _ => false,
    }
}

#[test]
fn reference_app_describe_matches_the_snapshot_and_schema() {
    let reference = repo_root().join("examples/reference");
    let output = iron()
        .args(["describe", "--json"])
        .current_dir(&reference)
        .output()
        .unwrap();
    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n");
    let snapshot = include_str!("snapshots/describe-reference.json").replace("\r\n", "\n");
    assert_eq!(
        text, snapshot,
        "examples/reference describe output changed; update crates/iron-cli/tests/snapshots/describe-reference.json"
    );
    let document: Value = serde_json::from_str(&text).unwrap();
    validate(&schema(), &document, "$").unwrap();
    assert_eq!(document["app"]["name"], "reference");
    assert_eq!(document["routes"][0]["path"], "/");
    assert_eq!(document["routes"][0]["controller"], "HomeController");
    let scopes: Vec<&str> = document["auth"]["scopes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|scope| scope["scope"].as_str())
        .collect();
    assert_eq!(scopes, ["admin", "user"]);
    assert_eq!(document["tables"][0]["name"], "notes");
    assert_eq!(document["models"][0]["name"], "Note");
    assert_eq!(
        document["capabilities"]["features"],
        serde_json::json!(["auth", "passkey", "sqlite"])
    );
}

#[test]
fn a_generated_scaffold_app_lists_every_route_it_mounts() {
    let root = temp_dir("scaffold");
    let app = root.join("demo");
    let iron_path = repo_root().join("crates/iron");
    let new = iron()
        .args([
            "new",
            "demo",
            app.to_str().unwrap(),
            "--iron-path",
            iron_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        new.status.success(),
        "iron new failed: {}{}",
        String::from_utf8_lossy(&new.stdout),
        String::from_utf8_lossy(&new.stderr)
    );
    let generate = iron()
        .args(["generate", "scaffold", "post", "title:string", "body:text"])
        .current_dir(&app)
        .output()
        .unwrap();
    assert!(
        generate.status.success(),
        "iron generate failed: {}{}",
        String::from_utf8_lossy(&generate.stdout),
        String::from_utf8_lossy(&generate.stderr)
    );

    let document = describe_json(&app);
    validate(&schema(), &document, "$").unwrap();
    assert_eq!(document["app"]["name"], "demo");

    let routes: Vec<(String, String, String)> = document["routes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|route| {
            (
                route["method"].as_str().unwrap().to_string(),
                route["path"].as_str().unwrap().to_string(),
                route["controller"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect();
    let expected = [
        ("GET", "/", "HomeController"),
        ("GET", "/posts", "PostsController"),
        ("GET", "/posts/new", "PostsController"),
        ("POST", "/posts", "PostsController"),
        ("GET", "/posts/:id", "PostsController"),
        ("GET", "/posts/:id/edit", "PostsController"),
        ("PATCH", "/posts/:id", "PostsController"),
        ("PUT", "/posts/:id", "PostsController"),
        ("DELETE", "/posts/:id", "PostsController"),
    ];
    assert_eq!(routes.len(), expected.len(), "{routes:?}");
    for (method, path, controller) in expected {
        assert!(
            routes
                .iter()
                .any(|(m, p, c)| m == method && p == path && c == controller),
            "missing {method} {path} ({controller}) in {routes:?}"
        );
    }

    let model_names: Vec<&str> = document["models"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|model| model["name"].as_str())
        .collect();
    assert!(model_names.contains(&"Reminder"), "{model_names:?}");
    assert!(model_names.contains(&"Post"), "{model_names:?}");
    let table_names: Vec<&str> = document["tables"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|table| table["name"].as_str())
        .collect();
    assert!(table_names.contains(&"reminders"), "{table_names:?}");
    assert!(table_names.contains(&"posts"), "{table_names:?}");
    let files: Vec<&str> = document["files"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|file| file.as_str())
        .collect();
    assert!(files.contains(&"src/models/post.rs"), "{files:?}");
    assert!(
        files.contains(&"src/controllers/posts_controller.rs"),
        "{files:?}"
    );
    assert_eq!(document["capabilities"]["models"], true);
    assert_eq!(document["capabilities"]["migrations"], true);
    // A fresh generated app enables no optional iron features.
    assert_eq!(document["capabilities"]["features"], serde_json::json!([]));

    let human = iron().arg("describe").current_dir(&app).output().unwrap();
    assert!(human.status.success());
    let text = String::from_utf8_lossy(&human.stdout);
    assert!(text.contains("demo 0.1.0"), "{text}");
    assert!(text.contains("POST /posts"), "{text}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn describe_outside_an_app_is_a_json_failure() {
    let dir = temp_dir("empty");
    let output = iron()
        .args(["describe", "--json"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let text = String::from_utf8_lossy(&output.stdout);
    let document: Value = serde_json::from_str(text.trim()).unwrap();
    assert_eq!(document["ok"], false);
    assert_eq!(document["exitCode"], 1);
    assert_eq!(document["error"]["code"], "failed");
    assert_eq!(document["error"]["where"], "iron describe");
    assert!(document["error"]["summary"]
        .as_str()
        .unwrap()
        .contains("no Cargo.toml"));
    let _ = std::fs::remove_dir_all(&dir);
}
