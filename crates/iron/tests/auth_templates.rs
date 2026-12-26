//! Application install uses views/auth templates before built-in auth pages.

use iron::auth::AuthConfig;
use iron::{Application, Config, Request, Status};

fn temp_dir(name: &str) -> std::path::PathBuf {
    let root =
        std::env::temp_dir().join(format!("iron-auth-app-views-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
}

#[tokio::test]
async fn install_auth_reads_templates_from_the_views_path() {
    let root = temp_dir("default");
    let views = root.join("views");
    std::fs::create_dir_all(views.join("auth")).unwrap();
    std::fs::write(
        views.join("auth/login.html"),
        "<!-- app override --><html><body data-app=\"{{app_name}}\">{{content}}</body></html>",
    )
    .unwrap();
    let mut config = Config::new("templates");
    config.views_path = views.clone();
    let mut app = Application::with_config(config).unwrap();
    app.install_auth(AuthConfig {
        app_name: "Template App".to_string(),
        ..AuthConfig::default()
    })
    .unwrap();

    let response = app.call(Request::get("/auth/login")).await;
    assert_eq!(response.status, Status::OK);
    let body = response.body_string();
    assert!(body.starts_with("<!-- app override -->"), "{body}");
    assert!(body.contains("data-app=\"Template App\""), "{body}");
    assert!(body.contains("Welcome back"), "{body}");
    assert!(!body.contains("<!doctype html>"), "{body}");

    let _ = std::fs::remove_dir_all(&root);
}
