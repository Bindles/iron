//! `iron-view` in a plain Axum app.
//!
//! The crate has no `iron` dependency: the handler builds a [`ViewEngine`],
//! fills the assigns and returns the rendered page as HTML.

use std::path::PathBuf;

use axum::response::Html;
use axum::Router;
use iron_view::{assigns, ViewEngine};
use serde_json::json;

/// The templates this example ships.
pub fn views_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("views")
}

/// The router with the example page at `/`.
pub fn app() -> Router {
    Router::new().route("/", axum::routing::get(home))
}

/// `GET /` — a page and its layout, rendered by `iron-view`.
pub async fn home() -> Html<String> {
    let engine = ViewEngine::new(views_root(), true);
    let mut data = assigns();
    data.insert("title".to_string(), json!("Views without Iron"));
    data.insert(
        "body".to_string(),
        json!("A plain Axum handler uses the standalone view engine."),
    );
    let html = engine
        .render_layout("home/index", Some("application"), &data)
        .expect("the example templates parse");
    Html(html)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{to_bytes, Body};
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    #[tokio::test]
    async fn the_handler_renders_the_page_through_the_view_engine() {
        let response = app()
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);

        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let html = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(html.contains("<title>Views without Iron</title>"), "{html}");
        assert!(html.contains("<h1>Views without Iron</h1>"), "{html}");
        assert!(html.contains("<main>"), "{html}");
    }
}
