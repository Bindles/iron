//! Rehash-on-login is best effort: it never changes the answer, and it never
//! touches a hash that is already current.

use std::sync::Arc;

use iron_auth_core::{Auth, AuthConfig, AuthStore, CookieConfig, MemorySession, MemoryStore};

const PASSWORD: &str = "correct horse battery staple";

fn fixture() -> (Auth, Arc<MemoryStore>) {
    let store = Arc::new(MemoryStore::new());
    let auth = Auth::new(
        store.clone(),
        AuthConfig::default(),
        CookieConfig::default(),
    )
    .unwrap();
    (auth, store)
}

async fn stored_hash(store: &MemoryStore, id: i64) -> String {
    store
        .find_user_by_id(id)
        .await
        .unwrap()
        .unwrap()
        .encrypted_password
}

#[tokio::test]
async fn a_current_hash_is_left_byte_identical() {
    let (auth, store) = fixture();
    let user = auth
        .register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let id = user.id;
    let before = stored_hash(&store, id).await;

    let mut session = MemorySession::new();
    auth.sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();

    assert_eq!(
        stored_hash(&store, id).await,
        before,
        "a current Argon2id hash must not be rewritten"
    );
}

#[tokio::test]
async fn a_failed_sign_in_writes_no_hash() {
    let (auth, store) = fixture();
    let user = auth
        .register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let id = user.id;
    let before = stored_hash(&store, id).await;

    let mut session = MemorySession::new();
    assert!(auth
        .sign_in(
            "ada@example.com",
            "not the password",
            false,
            None,
            &mut session
        )
        .await
        .is_err());

    assert_eq!(stored_hash(&store, id).await, before);
}

#[tokio::test]
async fn a_stale_compare_and_set_is_refused() {
    let (auth, store) = fixture();
    let user = auth
        .register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let id = user.id;
    let before = stored_hash(&store, id).await;

    // A concurrent password change would make the caller's hash stale. The
    // store must refuse the write instead of resurrecting the old password.
    assert!(!store
        .rehash_password(id, "a different hash", "new".to_string())
        .await
        .unwrap());
    assert_eq!(stored_hash(&store, id).await, before);
}
