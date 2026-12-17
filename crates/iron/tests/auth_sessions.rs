//! The session inventory over iron's own session store.

use std::sync::Arc;

use iron::http::{Request, Response};
use iron::session::{SessionStore, StoreSessionDirectory};
use iron_auth_core::SessionDirectory;

fn seed(store: &Arc<SessionStore>, user_id: &str, ip: &str) -> String {
    let mut session = store.load(&Request::get("/"));
    session.set("auth.user_id", user_id);
    session.set("auth.ip", ip);
    session.set("auth.user_agent", "Test browser");
    session.set("auth.signed_in_at", "2026-12-14 10:00:00");
    let mut response = Response::default();
    store.commit(&mut session, &mut response);
    session.id().to_string()
}

#[tokio::test]
async fn the_store_lists_and_revokes_only_the_owner() {
    let store = Arc::new(SessionStore::new("_sessions", 3600));
    let first = seed(&store, "1", "203.0.113.9");
    let second = seed(&store, "1", "203.0.113.10");
    let other = seed(&store, "2", "198.51.100.7");
    let directory = StoreSessionDirectory::new(store.clone());

    let rows = directory.list(1).await.unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().any(|row| row.id == first));
    assert!(rows.iter().any(|row| row.id == second));
    assert!(rows.iter().all(|row| row.id != other));
    assert!(rows.iter().all(|row| row.ip.is_some()));
    assert!(rows.iter().all(|row| !row.current));

    assert!(
        !directory.revoke(1, &other).await.unwrap(),
        "another account's id is not revocable"
    );
    assert!(directory
        .list(2)
        .await
        .unwrap()
        .iter()
        .any(|row| row.id == other));
    assert!(directory.revoke(1, &second).await.unwrap());
    assert_eq!(directory.list(1).await.unwrap().len(), 1);

    assert!(
        !directory.revoke(1, "not-a-session").await.unwrap(),
        "an unknown id is not found"
    );
}

fn seed_envelope(
    store: &Arc<SessionStore>,
    scopes: &[(&str, &str, &str)],
    metadata: &[(&str, &str)],
) -> String {
    let mut session = store.load(&Request::get("/"));
    let raw = format!(
        r#"{{"v":2,"scopes":{{{}}}}}"#,
        scopes
            .iter()
            .map(|(scope, user_id, csrf)| format!(
                r#""{scope}":{{"user_id":"{user_id}","session_version":0,"csrf":"{csrf}","started_at":1700000000}}"#
            ))
            .collect::<Vec<_>>()
            .join(",")
    );
    session.set("auth.v2", raw);
    for (key, value) in metadata {
        session.set(*key, *value);
    }
    let mut response = Response::default();
    store.commit(&mut session, &mut response);
    session.id().to_string()
}

#[tokio::test]
async fn envelope_sessions_are_listed_and_revoked_per_scope() {
    let store = Arc::new(SessionStore::new("_sessions", 3600));
    let shared = seed_envelope(
        &store,
        &[("user", "7", "csrf-user"), ("admin", "7", "csrf-admin")],
        &[
            ("auth.ip.user", "203.0.113.7"),
            ("auth.user_agent.user", "User browser"),
            ("auth.ip.admin", "203.0.113.8"),
            ("auth.user_agent.admin", "Admin browser"),
        ],
    );
    let admin_only = seed_envelope(
        &store,
        &[("admin", "7", "csrf-admin")],
        &[("auth.ip.admin", "198.51.100.7")],
    );
    let other_user = seed_envelope(
        &store,
        &[("admin", "8", "csrf-other")],
        &[("auth.ip.admin", "198.51.100.8")],
    );

    let user_directory = StoreSessionDirectory::for_scope(store.clone(), "user");
    let admin_directory = StoreSessionDirectory::for_scope(store.clone(), "admin");
    let user_rows = user_directory.list(7).await.unwrap();
    assert_eq!(user_rows.len(), 1);
    assert_eq!(user_rows[0].id, shared);
    assert_eq!(user_rows[0].ip.as_deref(), Some("203.0.113.7"));
    assert_eq!(user_rows[0].user_agent.as_deref(), Some("User browser"));
    assert_ne!(user_rows[0].signed_in_at, "");

    let admin_rows = admin_directory.list(7).await.unwrap();
    assert_eq!(admin_rows.len(), 2);
    assert!(admin_rows.iter().any(|row| row.id == shared));
    assert!(admin_rows.iter().any(|row| row.id == admin_only));
    assert!(admin_rows.iter().all(|row| row.id != other_user));

    // A wrong scope or account cannot revoke the id.
    assert!(!user_directory.revoke(7, &other_user).await.unwrap());
    assert!(!user_directory.revoke(7, &admin_only).await.unwrap());
    assert!(!admin_directory.revoke(8, &admin_only).await.unwrap());

    // Revoking admin on the shared host session keeps user signed in.
    assert!(admin_directory.revoke(7, &shared).await.unwrap());
    let admin_rows = admin_directory.list(7).await.unwrap();
    assert_eq!(admin_rows.len(), 1);
    assert_eq!(admin_rows[0].id, admin_only);
    let user_rows = user_directory.list(7).await.unwrap();
    assert_eq!(user_rows.len(), 1);
    assert_eq!(user_rows[0].id, shared);
    assert_eq!(user_rows[0].ip.as_deref(), Some("203.0.113.7"));

    // Removing the last scope drops the whole host session.
    assert!(user_directory.revoke(7, &shared).await.unwrap());
    assert!(user_directory.list(7).await.unwrap().is_empty());
    assert!(admin_only != shared);
}
