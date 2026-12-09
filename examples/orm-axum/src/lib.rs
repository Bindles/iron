//! `iron-orm` in a plain Axum app.
//!
//! The crate has no `iron` dependency: it uses the ORM, the memory adapter and
//! the model derive directly. The route is a normal Axum handler; the database
//! is ordinary shared state.

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use iron_orm::{Database, Model};
use serde::{Deserialize, Serialize};

/// A post. The derive supplies `Model`; the table is `posts` by convention.
#[derive(Debug, Clone, Default, Serialize, Deserialize, Model)]
#[model(crate = "iron_orm")]
pub struct Post {
    pub id: Option<i64>,
    pub title: String,
    pub published: bool,
}

/// The router, with the database as its state.
pub fn app(db: Database) -> Router {
    Router::new().route("/posts", get(list)).with_state(db)
}

/// `GET /posts` — every post, newest id first.
async fn list(State(db): State<Database>) -> Json<Vec<Post>> {
    let posts = Post::query(&db)
        .order_desc("id")
        .all()
        .await
        .expect("the memory adapter does not fail a read");
    Json(posts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{to_bytes, Body};
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    #[tokio::test]
    async fn the_route_lists_posts_through_the_orm() {
        let db = Database::memory();
        let mut post = Post {
            title: "Off the Rails".to_string(),
            published: true,
            ..Post::default()
        };
        post.save(&db).await.unwrap();

        let response = app(db)
            .oneshot(
                Request::builder()
                    .uri("/posts")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);

        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let posts: Vec<Post> = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].title, "Off the Rails");
    }
}
