#![cfg(feature = "auth")]

//! The durable auth audit sink writes redacted rows through iron's database.

use std::sync::Arc;

use iron::auth::{migrations, Auth, AuthConfig};
use iron::orm::{Database, Query};
use iron::session::SessionStore;

const PASSWORD: &str = "correct horse battery staple";

#[tokio::test]
async fn auth_events_are_written_to_the_audit_table() {
    let db = Database::memory();
    db.migrate(&migrations()).await.unwrap();
    let auth = Auth::new_with_mailer(
        db.clone(),
        Arc::new(SessionStore::new("_audit_session", 3600)),
        AuthConfig::default(),
        Arc::new(iron::auth::MemoryMailer::new()),
    )
    .unwrap();

    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut session = auth.sessions().load(&iron::http::Request::get("/"));
    let sign_in = auth
        .sign_in(
            "ada@example.com",
            PASSWORD,
            false,
            Some("203.0.113.10"),
            &mut session,
        )
        .await
        .unwrap();
    auth.sign_out(Some(&sign_in.user), &mut session)
        .await
        .unwrap();

    let rows = db
        .adapter()
        .select("audit_events", &Query::new())
        .await
        .unwrap();
    assert!(rows.iter().any(|row| row["action"] == "auth.register"));
    assert!(rows.iter().any(|row| row["action"] == "auth.sign_in"));
    assert!(rows.iter().any(|row| row["action"] == "auth.logout"));

    let register = rows
        .iter()
        .find(|row| row["action"] == "auth.register")
        .unwrap();
    assert_eq!(register["result"], "success");
    assert_eq!(register["user_id"], 1);
    let metadata = register["metadata"].as_str().unwrap_or_default();
    assert!(metadata.contains("ada@example.com"));

    let serialized = serde_json::to_string(&rows).unwrap();
    assert!(!serialized.contains(PASSWORD));
}
