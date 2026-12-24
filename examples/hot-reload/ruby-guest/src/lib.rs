mod generated;
use axum::{extract::Query, http::StatusCode, routing::get, Json, Router};
use serde_json::{json, Value};
use std::collections::HashMap;

async fn total(Query(q): Query<HashMap<String, String>>) -> Result<Json<Value>, StatusCode> {
    let values: Vec<i32> = serde_json::from_str(q.get("nums").ok_or(StatusCode::BAD_REQUEST)?)
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    if values.len() > 1024 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let result = generated::solve(&values).ok_or(StatusCode::BAD_REQUEST)?;
    Ok(Json(
        json!({"result":result, "revision":generated::REVISION}),
    ))
}

hotreload_axum::export!(
    Router::new().route("/total", get(total)),
    manifest = hotreload_axum::hotreload::WorkerManifest {
        schema_version: hotreload_axum::hotreload::MANIFEST_SCHEMA_VERSION,
        routes: vec![hotreload_axum::hotreload::ManifestRoute::new(
            "GET", "/total",
        )],
        health: None,
        migrations: Vec::new(),
        capabilities: hotreload_axum::hotreload::ManifestCapabilities {
            stream: true,
            styles: true,
            ..Default::default()
        },
    }
);
