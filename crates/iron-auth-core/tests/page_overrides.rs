//! Auth page templates override built-in pages and missing files fall back.

use std::sync::Arc;

use http::{Method, StatusCode};
use iron_auth_core::{
    Auth, AuthConfig, Body, CookieConfig, MemorySession, MemoryStore, RequestData, Session,
};

fn temp_dir(name: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!(
        "iron-auth-page-overrides-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
}

#[tokio::test]
async fn login_template_override_renders_escaped_values_and_other_pages_fall_back() {
    let directory = temp_dir("login");
    std::fs::write(
        directory.join("login.html"),
        "<!-- custom login --><html><body data-app=\"{{app_name}}\"><h1>{{title}}</h1>{{content}}<i>{{missing}}</i></body></html>",
    )
    .unwrap();
    let config = AuthConfig {
        app_name: "Over <ride> & Co".to_string(),
        views_dir: Some(directory.clone()),
        ..AuthConfig::default()
    };
    let auth = Auth::new(
        Arc::new(MemoryStore::new()),
        config,
        CookieConfig::default(),
    )
    .unwrap();
    let mut session = MemorySession::new();

    let reply = auth
        .handle(RequestData::new(Method::GET, "/login"), &mut session)
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    let Body::Html(html) = reply.body else {
        panic!("login page is HTML");
    };
    assert!(html.starts_with("<!-- custom login -->"));
    assert!(html.contains("Over &lt;ride&gt; &amp; Co"));
    assert!(html.contains("<h1>Sign in</h1>"));
    assert!(html.contains("Welcome back"));
    assert!(html.contains("{{missing}}"));
    let csrf = session.csrf_token().to_string();
    assert!(html.contains(&csrf));

    let reply = auth
        .handle(RequestData::new(Method::GET, "/register"), &mut session)
        .await;
    assert_eq!(reply.status, StatusCode::OK);
    let Body::Html(html) = reply.body else {
        panic!("register page is HTML");
    };
    assert!(html.contains("Create your account"));
    assert!(!html.contains("<!-- custom login -->"));

    let _ = std::fs::remove_dir_all(&directory);
}
