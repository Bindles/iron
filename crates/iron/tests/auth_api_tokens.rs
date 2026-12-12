#![cfg(feature = "auth")]

use std::sync::Arc;
use std::time::Duration;

use iron::auth::{migrations, Auth, AuthConfig, RequestGuard};
use iron::orm::Database;
use iron::session::SessionStore;

const PASSWORD: &str = "correct horse battery staple";

#[tokio::test]
async fn api_tokens_issue_authenticate_and_revoke_through_the_iron_store() {
    let db = Database::memory();
    db.migrate(&migrations()).await.unwrap();
    let auth = Auth::new(
        db,
        Arc::new(SessionStore::new("_test_session", 3600)),
        AuthConfig::default(),
    )
    .unwrap();
    let user = auth
        .register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();

    let issued = auth
        .issue_api_token(user.id, "cli", Duration::from_secs(3600))
        .await
        .unwrap();
    assert_ne!(issued.raw, issued.token.digest);

    let found = auth
        .authenticate_api_token(&issued.raw)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.id, user.id);

    let mut headers = iron::http::HeaderMap::new();
    headers.insert("authorization", format!("Bearer {}", issued.raw));
    assert_eq!(
        RequestGuard::user(&auth, &headers)
            .await
            .unwrap()
            .unwrap()
            .id,
        user.id
    );

    // A password change is a recovery boundary; it revokes the old token.
    auth.change_password(user.id, PASSWORD, "new-password-123", "new-password-123")
        .await
        .unwrap();
    assert!(auth
        .authenticate_api_token(&issued.raw)
        .await
        .unwrap()
        .is_none());

    let issued = auth
        .issue_api_token(user.id, "cli", Duration::from_secs(3600))
        .await
        .unwrap();
    let other = auth
        .register("bob@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    assert!(!auth
        .revoke_api_token(other.id, issued.token.id.unwrap())
        .await
        .unwrap());
    assert!(auth
        .revoke_api_token(user.id, issued.token.id.unwrap())
        .await
        .unwrap());
    assert!(auth
        .authenticate_api_token(&issued.raw)
        .await
        .unwrap()
        .is_none());
}
