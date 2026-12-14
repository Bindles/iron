//! Serve the example on <http://127.0.0.1:3000>.

use iron_orm::{Database, Model};
use orm_axum::{app, Post};

#[tokio::main]
async fn main() {
    let db = Database::memory();
    for title in ["Rails conventions", "Rust performance"] {
        let mut post = Post {
            title: title.to_string(),
            published: true,
            ..Post::default()
        };
        post.save(&db).await.expect("seed the memory database");
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:3000")
        .await
        .expect("bind 127.0.0.1:3000");
    println!("listening on http://127.0.0.1:3000/posts");
    axum::serve(listener, app(db)).await.expect("serve");
}
