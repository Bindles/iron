//! Tenancy adapter behavior tests: registry, resolver, isolation and reset.

use conformance_fixture::build_app;
use iron::{Application, Request, Status};
use serde_json::{json, Value};

async fn json_call(app: &Application, request: Request) -> (Status, Value) {
    let response = app.call(request).await;
    let body = serde_json::from_str(&response.body_string()).unwrap_or(Value::Null);
    (response.status, body)
}

fn json_request(method: &str, path: &str, value: Value) -> Request {
    let request = match method {
        "POST" => Request::post(path),
        "PUT" => Request::put(path),
        "DELETE" => Request::delete(path),
        _ => Request::get(path),
    };
    request
        .header("content-type", "application/json")
        .header("accept", "application/json")
        .body(value.to_string())
}

fn item_request(method: &str, path: &str, host: Option<&str>, value: Value) -> Request {
    let request = json_request(method, path, value);
    match host {
        Some(host) => request.header("host", host),
        None => request,
    }
}

#[tokio::test]
async fn tenancy_adapter_isolates_items_and_resolves_host_and_path() {
    let app = build_app(true).unwrap();

    let (status, created) = json_call(
        &app,
        json_request(
            "POST",
            "/tenants",
            json!({ "id": " Acme ", "name": " Acme Inc " }),
        ),
    )
    .await;
    assert_eq!(status, Status::CREATED);
    assert_eq!(
        created,
        json!({ "tenant": { "id": "acme", "name": "Acme Inc", "active": true } })
    );

    let (status, _) = json_call(
        &app,
        json_request(
            "POST",
            "/tenants",
            json!({ "id": "globex", "name": "Globex" }),
        ),
    )
    .await;
    assert_eq!(status, Status::CREATED);
    let (status, _) = json_call(
        &app,
        json_request(
            "POST",
            "/tenants",
            json!({ "id": "beta", "name": "Beta", "active": false }),
        ),
    )
    .await;
    assert_eq!(status, Status::CREATED);

    let (status, duplicate) = json_call(
        &app,
        json_request(
            "POST",
            "/tenants",
            json!({ "id": "acme", "name": "Duplicate" }),
        ),
    )
    .await;
    assert_eq!(status, Status::CONFLICT);
    assert_eq!(duplicate["error"], "tenant `acme` already exists");

    let (status, item) = json_call(
        &app,
        item_request(
            "PUT",
            "/tenancy/items/greeting",
            Some("acme.example.test:8080"),
            json!({ "value": "hello acme" }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(
        item,
        json!({ "item": { "tenant": "acme", "key": "greeting", "value": "hello acme" } })
    );

    let (status, item) = json_call(
        &app,
        item_request(
            "PUT",
            "/tenancy/items/greeting",
            Some("globex.example.test"),
            json!({ "value": "hello globex" }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(item["item"]["tenant"], "globex");

    let (status, item) = json_call(
        &app,
        item_request(
            "PUT",
            "/t/acme/tenancy/items/from-path",
            None,
            json!({ "value": "via path" }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(item["item"]["tenant"], "acme");

    let (status, item) = json_call(
        &app,
        item_request(
            "GET",
            "/t/acme/tenancy/items/greeting",
            Some("globex.example.test"),
            Value::Null,
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(item["item"]["value"], "hello globex");

    let (status, list) = json_call(
        &app,
        item_request(
            "GET",
            "/tenancy/items",
            Some("acme.example.test"),
            Value::Null,
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(
        list,
        json!({
            "items": [
                { "tenant": "acme", "key": "from-path", "value": "via path" },
                { "tenant": "acme", "key": "greeting", "value": "hello acme" }
            ]
        })
    );

    let (status, missing) = json_call(
        &app,
        item_request(
            "GET",
            "/tenancy/items/from-path",
            Some("globex.example.test"),
            Value::Null,
        ),
    )
    .await;
    assert_eq!(status, Status::NOT_FOUND);
    assert_eq!(missing["error"], "item `from-path` not found");

    let (status, disabled) = json_call(
        &app,
        item_request(
            "GET",
            "/tenancy/items/greeting",
            Some("beta.example.test"),
            Value::Null,
        ),
    )
    .await;
    assert_eq!(status, Status::FORBIDDEN);
    assert_eq!(disabled["error"], "tenant `beta` is disabled");

    let (status, missing_tenant) = json_call(
        &app,
        item_request(
            "GET",
            "/tenancy/items/greeting",
            Some("example.test"),
            Value::Null,
        ),
    )
    .await;
    assert_eq!(status, Status::BAD_REQUEST);
    assert_eq!(missing_tenant["error"], "a tenant is required");

    let (status, invalid) = json_call(
        &app,
        item_request(
            "GET",
            "/tenancy/items/greeting",
            Some("bad_label.example.test"),
            Value::Null,
        ),
    )
    .await;
    assert_eq!(status, Status::BAD_REQUEST);
    assert_eq!(
        invalid["error"],
        "a tenant id cannot contain '_'; use lowercase letters, digits or a single hyphen"
    );

    let (status, encoded) = json_call(
        &app,
        item_request(
            "PUT",
            "/tenancy/items/a%20b",
            Some("acme.example.test"),
            json!({ "value": "encoded key" }),
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(encoded["item"]["key"], "a%20b");

    let (status, encoded) = json_call(
        &app,
        item_request(
            "GET",
            "/tenancy/items/a%20b",
            Some("acme.example.test"),
            Value::Null,
        ),
    )
    .await;
    assert_eq!(status, Status::OK);
    assert_eq!(encoded["item"]["value"], "encoded key");

    let (status, encoded_tenant) = json_call(
        &app,
        item_request(
            "GET",
            "/t/acme%2Dco/tenancy/items/greeting",
            Some("example.test"),
            Value::Null,
        ),
    )
    .await;
    assert_eq!(status, Status::BAD_REQUEST);
    assert!(encoded_tenant["error"].is_string());

    let (status, removed) = json_call(&app, Request::delete("/tenants/globex")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(removed, json!({ "removed": true }));

    let (status, _) = json_call(&app, Request::post("/__conformance/reset")).await;
    assert_eq!(status, Status::OK);
    let (status, tenants) = json_call(&app, Request::get("/tenants")).await;
    assert_eq!(status, Status::OK);
    assert_eq!(tenants, json!({ "tenants": [] }));
    let (status, gone) = json_call(
        &app,
        item_request(
            "GET",
            "/tenancy/items",
            Some("acme.example.test"),
            Value::Null,
        ),
    )
    .await;
    assert_eq!(status, Status::NOT_FOUND);
    assert_eq!(gone["error"], "tenant `acme` does not exist");
}
