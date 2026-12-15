//! Serve the example on <http://127.0.0.1:3000>.

#[tokio::main]
async fn main() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:3000")
        .await
        .expect("bind 127.0.0.1:3000");
    println!("listening on http://127.0.0.1:3000/");
    axum::serve(listener, axum_view::app())
        .await
        .expect("serve");
}
