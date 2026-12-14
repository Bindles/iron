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
