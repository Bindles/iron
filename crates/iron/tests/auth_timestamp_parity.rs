//! The core and iron share one timestamp spelling.
//!
//! The iron wrapper is next, but the timestamp contract can be checked now: a
//! user created by the neutral service must parse with iron's date parser and
//! round-trip through `UtcTime::to_db`.

use std::sync::Arc;

use iron_auth_core::{Auth, AuthConfig, CookieConfig, MemorySession, MemoryStore};

#[tokio::test]
async fn core_registration_timestamps_are_iron_database_timestamps() {
    let auth = Auth::new(
        Arc::new(MemoryStore::new()),
        AuthConfig::default(),
        CookieConfig::default(),
    )
    .unwrap();
    let user = auth
        .register(
            "timestamp@example.com",
            "correct horse battery staple",
            "correct horse battery staple",
        )
        .await
        .unwrap();

    assert_eq!(user.created_at.len(), 19, "{}", user.created_at);
    let parsed = iron::time::parse(&user.created_at).expect("iron parses the core timestamp");
    assert_eq!(parsed.to_db(), user.created_at);

    let mut session = MemorySession::new();
    let signed_in = auth
        .sign_in(
            "timestamp@example.com",
            "correct horse battery staple",
            false,
            None,
            &mut session,
        )
        .await
        .unwrap();
    assert_eq!(signed_in.user.current_sign_in_at.len(), 19);
    let parsed = iron::time::parse(&signed_in.user.current_sign_in_at)
        .expect("iron parses the sign-in timestamp");
    assert_eq!(parsed.to_db(), signed_in.user.current_sign_in_at);
}
