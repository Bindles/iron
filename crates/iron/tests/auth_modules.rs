#![cfg(feature = "auth")]

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use iron::auth::{migrations, totp_code, Auth, AuthConfig, AuthModules, MemoryMailer};
use iron::http::{Request, Status};
use iron::orm::Database;
use iron::session::SessionStore;

const PASSWORD: &str = "correct horse battery staple";

#[tokio::test]
async fn deleting_an_account_removes_iron_store_rows_and_credentials() {
    let db = Database::sqlite_memory().unwrap();
    db.migrate(&migrations()).await.unwrap();
    let mailer = Arc::new(MemoryMailer::new());
    let auth = Auth::new_with_mailer(
        db,
        Arc::new(SessionStore::new("_delete_session", 3600)),
        AuthConfig::default(),
        mailer,
    )
    .unwrap();
    let ada = auth
        .register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let grace = auth
        .register("grace@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut session = auth.sessions().load(&Request::get("/"));
    let sign_in = auth
        .sign_in("ada@example.com", PASSWORD, true, None, &mut session)
        .await
        .unwrap();
    let remember = sign_in.remember_token.unwrap();
    let issued = auth
        .issue_api_token(ada.id, "cli", Duration::from_secs(3600))
        .await
        .unwrap();
    auth.request_password_reset("ada@example.com")
        .await
        .unwrap();
    let (secret, _) = auth.begin_totp(ada.id).await.unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    auth.confirm_totp(ada.id, &totp_code(&secret, now).unwrap())
        .await
        .unwrap();

    let wrong = auth
        .delete_account(ada.id, "wrong password", &mut session)
        .await
        .unwrap_err();
    assert_eq!(wrong.status(), Status::UNPROCESSABLE_ENTITY);
    assert!(auth
        .authenticate_api_token(&issued.raw)
        .await
        .unwrap()
        .is_some());

    auth.delete_account(ada.id, PASSWORD, &mut session)
        .await
        .unwrap();
    assert!(auth.current_user(&session).await.unwrap().is_none());
    assert!(auth
        .authenticate_api_token(&issued.raw)
        .await
        .unwrap()
        .is_none());
    assert!(auth
        .resume(&remember, &mut auth.sessions().load(&Request::get("/")))
        .await
        .unwrap()
        .is_none());
    assert!(auth
        .sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .is_err());

    // The email can be registered again: the old row is gone.
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    // The other account was not touched.
    let mut grace_session = auth.sessions().load(&Request::get("/"));
    auth.sign_in(
        "grace@example.com",
        PASSWORD,
        false,
        None,
        &mut grace_session,
    )
    .await
    .unwrap();
    assert_eq!(
        auth.current_user(&grace_session).await.unwrap().unwrap().id,
        grace.id
    );
}

#[tokio::test]
async fn facade_modules_are_independent_per_scope() {
    let db = Database::sqlite_memory().unwrap();
    db.migrate(&migrations()).await.unwrap();
    let sessions = Arc::new(SessionStore::new("_scope_modules", 3600));
    let admin = Auth::new(
        db.clone(),
        sessions.clone(),
        AuthConfig {
            scope: "admin".to_string(),
            modules: AuthModules::all().set("registerable", false),
            ..AuthConfig::default()
        },
    )
    .unwrap();
    let user = Auth::new(db, sessions, AuthConfig::default()).unwrap();
    assert!(!admin.config().modules.registerable);
    assert!(user.config().modules.registerable);
    assert_eq!(
        admin
            .register("ada@example.com", PASSWORD, PASSWORD)
            .await
            .unwrap_err()
            .status(),
        Status::NOT_FOUND
    );
    user.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
}
