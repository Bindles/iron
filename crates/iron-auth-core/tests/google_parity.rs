//! The Google half of the old iron auth suite, ported to the neutral core.

use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use http::{Method, StatusCode};
use iron_auth_core::{
    totp_code, Auth, AuthConfig, AuthStore, Body, CookieConfig, GoogleApi, GoogleOAuth,
    GoogleProfile, MemoryMailer, MemorySession, MemoryStore, Patch, Reply, RequestData,
    TokenPurpose, UserPatch,
};

const PASSWORD: &str = "correct horse battery staple";

struct FakeGoogle {
    profile: GoogleProfile,
    calls: Mutex<usize>,
}

#[async_trait::async_trait]
impl GoogleApi for FakeGoogle {
    async fn profile(
        &self,
        _code: &str,
        verifier: &str,
    ) -> Result<GoogleProfile, iron_auth_core::AuthError> {
        assert!(!verifier.is_empty());
        *self.calls.lock().unwrap() += 1;
        Ok(self.profile.clone())
    }
}

fn setup(profile: GoogleProfile) -> (Auth, Arc<FakeGoogle>, MemoryMailer, Arc<MemoryStore>) {
    let store = Arc::new(MemoryStore::new());
    let mailer = MemoryMailer::new();
    let fake = Arc::new(FakeGoogle {
        profile,
        calls: Mutex::new(0),
    });
    let config = AuthConfig {
        google: Some(GoogleOAuth::new("client-id", "client-secret")),
        ..AuthConfig::default()
    };
    let auth = Auth::new_with_google(
        store.clone(),
        config,
        CookieConfig::default(),
        Arc::new(mailer.clone()),
        Some(fake.clone()),
    )
    .unwrap();
    (auth, fake, mailer, store)
}

fn profile(subject: &str, email: &str, verified: bool) -> GoogleProfile {
    GoogleProfile {
        subject: subject.to_string(),
        email: email.to_string(),
        email_verified: verified,
    }
}

fn state(url: &str) -> String {
    url.split("state=")
        .nth(1)
        .unwrap()
        .split('&')
        .next()
        .unwrap()
        .to_string()
}

fn request(method: Method, path: &str) -> RequestData {
    RequestData::new(method, path)
}

fn html(reply: &Reply) -> &str {
    match &reply.body {
        Body::Html(html) => html,
        other => panic!("expected HTML, got {other:?}"),
    }
}

async fn register(auth: &Auth) {
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
}

async fn enable_totp(auth: &Auth, store: &MemoryStore) -> (String, Vec<String>) {
    let user = store
        .find_user_by_email("ada@example.com")
        .await
        .unwrap()
        .unwrap();
    let id = user.id.unwrap();
    let (secret, _) = auth.begin_totp(id).await.unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let codes = auth
        .confirm_totp(id, &totp_code(&secret, now).unwrap())
        .await
        .unwrap();
    (secret, codes)
}

async fn link_subject(store: &MemoryStore, email: &str, subject: &str) {
    let user = store.find_user_by_email(email).await.unwrap().unwrap();
    store
        .update_user(
            user.id.unwrap(),
            UserPatch {
                oauth_provider: Some("google".to_string()),
                oauth_subject: Patch::Set(subject.to_string()),
                ..UserPatch::default()
            },
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn google_sign_in_stops_at_totp_and_a_google_account_can_set_a_password() {
    let (auth, _, _, store) = setup(profile("google-totp", "ada@example.com", true));
    let mut first = MemorySession::new();
    let url = auth.google_authorize_url(&mut first).await.unwrap();
    let sign_in = auth
        .google_sign_in("code", &state(&url), None, &mut first)
        .await
        .unwrap();
    assert!(!sign_in.totp_required);
    assert!(!sign_in.user.password_set);
    let (secret, _) = enable_totp(&auth, &store).await;
    auth.sign_out(Some(&sign_in.user), &mut first)
        .await
        .unwrap();

    let mut second = MemorySession::new();
    let url = auth.google_authorize_url(&mut second).await.unwrap();
    let pending = auth
        .google_sign_in("code", &state(&url), None, &mut second)
        .await
        .unwrap();
    assert!(pending.totp_required);
    assert!(auth.current_user(&second).await.unwrap().is_none());
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    auth.sign_in_totp(&totp_code(&secret, now).unwrap(), None, &mut second)
        .await
        .unwrap();
    assert!(auth.current_user(&second).await.unwrap().is_some());

    let id = pending.user.id;
    auth.change_password(
        id,
        "",
        "a google account password",
        "a google account password",
    )
    .await
    .unwrap();
    auth.sign_in(
        "ada@example.com",
        "a google account password",
        false,
        None,
        &mut MemorySession::new(),
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn one_click_creates_a_verified_account_and_rejects_replay() {
    let (auth, fake, _, store) = setup(profile("google-123", "Ada@Example.com", true));
    let mut session = MemorySession::new();
    let url = auth.google_authorize_url(&mut session).await.unwrap();
    assert!(url.contains("client_id=client"));
    assert!(url.contains("code_challenge="));
    let state = state(&url);
    let user = auth
        .google_callback("code", &state, Some("203.0.113.9"), &mut session)
        .await
        .unwrap();
    assert_eq!(user.email, "ada@example.com");
    assert!(user.confirmed);
    let stored = store
        .find_user_by_email("ada@example.com")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.current_sign_in_ip, "203.0.113.9");
    assert_eq!(*fake.calls.lock().unwrap(), 1);
    assert!(auth.current_user(&session).await.unwrap().is_some());
    assert!(auth
        .google_callback("code", &state, None, &mut session)
        .await
        .is_err());
}

#[tokio::test]
async fn concurrent_first_google_logins_share_one_account() {
    let (auth, _, _, _) = setup(profile("google-race", "race@example.com", true));
    let mut first = MemorySession::new();
    let mut second = MemorySession::new();
    let first_state = state(&auth.google_authorize_url(&mut first).await.unwrap());
    let second_state = state(&auth.google_authorize_url(&mut second).await.unwrap());
    let (one, two) = tokio::join!(
        auth.google_callback("code", &first_state, None, &mut first),
        auth.google_callback("code", &second_state, None, &mut second),
    );
    let one = one.expect("first concurrent callback");
    let two = two.expect("second concurrent callback");
    assert_eq!(one.id, two.id);
    assert_eq!(one.email, "race@example.com");
    assert!(auth.current_user(&first).await.unwrap().is_some());
    assert!(auth.current_user(&second).await.unwrap().is_some());
}

#[tokio::test]
async fn one_click_refuses_to_adopt_a_password_account() {
    let (auth, _, _, store) = setup(profile("google-new", "ada@example.com", true));
    register(&auth).await;
    link_subject(&store, "ada@example.com", "google-old").await;
    let mut session = MemorySession::new();
    let url = auth.google_authorize_url(&mut session).await.unwrap();
    let error = auth
        .google_callback("code", &state(&url), None, &mut session)
        .await
        .unwrap_err();
    assert_eq!(error.status(), StatusCode::CONFLICT);
    assert!(auth.current_user(&session).await.unwrap().is_none());
    assert_eq!(
        store
            .find_user_by_email("ada@example.com")
            .await
            .unwrap()
            .unwrap()
            .oauth_subject
            .as_deref(),
        Some("google-old")
    );
}

#[tokio::test]
async fn one_click_reuses_and_rehomes_the_account_when_google_changes_the_email() {
    let (auth, _, _, store) = setup(profile("google-123", "ada.new@example.com", true));
    register(&auth).await;
    link_subject(&store, "ada@example.com", "google-123").await;
    let mut session = MemorySession::new();
    let url = auth.google_authorize_url(&mut session).await.unwrap();
    let user = auth
        .google_callback("code", &state(&url), None, &mut session)
        .await
        .unwrap();
    assert_eq!(user.email, "ada.new@example.com");
    assert!(store
        .find_user_by_email("ada@example.com")
        .await
        .unwrap()
        .is_none());
    assert!(store
        .find_user_by_email("ada.new@example.com")
        .await
        .unwrap()
        .is_some());
    assert!(auth.current_user(&session).await.unwrap().is_some());
}

#[tokio::test]
async fn signed_in_user_can_connect_google_to_their_account() {
    let (auth, _, _, store) = setup(profile("google-123", "ada@example.com", true));
    register(&auth).await;
    let mut session = MemorySession::new();
    auth.sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();
    let before = auth
        .handle(request(Method::GET, "/account"), &mut session)
        .await;
    assert!(html(&before).contains("Connect Google"));
    let url = auth.google_authorize_url(&mut session).await.unwrap();
    let user = auth
        .google_callback("code", &state(&url), None, &mut session)
        .await
        .unwrap();
    assert_eq!(user.email, "ada@example.com");
    assert!(user.google_connected);
    assert_eq!(
        store
            .find_user_by_email("ada@example.com")
            .await
            .unwrap()
            .unwrap()
            .oauth_subject
            .as_deref(),
        Some("google-123")
    );
    let after = auth
        .handle(request(Method::GET, "/account"), &mut session)
        .await;
    assert!(html(&after).contains("Google connected"));
}

#[tokio::test]
async fn signed_in_link_refuses_a_different_address() {
    let (auth, _, _, _) = setup(profile("google-other", "grace@example.com", true));
    register(&auth).await;
    let mut session = MemorySession::new();
    auth.sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();
    let url = auth.google_authorize_url(&mut session).await.unwrap();
    let error = auth
        .google_callback("code", &state(&url), None, &mut session)
        .await
        .unwrap_err();
    assert_eq!(error.status(), StatusCode::CONFLICT);
    assert_eq!(
        auth.current_user(&session).await.unwrap().unwrap().email,
        "ada@example.com"
    );
}

#[tokio::test]
async fn signed_in_link_refuses_another_accounts_subject() {
    let (auth, _, _, store) = setup(profile("google-grace", "grace@example.com", true));
    register(&auth).await;
    auth.register("grace@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    link_subject(&store, "grace@example.com", "google-grace").await;
    let mut session = MemorySession::new();
    auth.sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();
    let url = auth.google_authorize_url(&mut session).await.unwrap();
    let error = auth
        .google_callback("code", &state(&url), None, &mut session)
        .await
        .unwrap_err();
    assert_eq!(error.status(), StatusCode::CONFLICT);
    assert_eq!(
        auth.current_user(&session).await.unwrap().unwrap().email,
        "ada@example.com"
    );
    assert_eq!(
        store
            .find_user_by_email("grace@example.com")
            .await
            .unwrap()
            .unwrap()
            .oauth_subject
            .as_deref(),
        Some("google-grace")
    );
}

#[tokio::test]
async fn email_rehome_and_password_change_do_not_overwrite_each_other() {
    let (auth, _, _, store) = setup(profile("google-123", "ada@example.com", true));
    register(&auth).await;
    let row = store
        .find_user_by_email("ada@example.com")
        .await
        .unwrap()
        .unwrap();
    let id = row.id.unwrap();
    store
        .update_user(
            id,
            UserPatch {
                email: Some("ada.new@example.com".to_string()),
                ..UserPatch::default()
            },
        )
        .await
        .unwrap();
    store
        .set_password(
            id,
            UserPatch {
                encrypted_password: Some("new-password-hash".to_string()),
                session_version: Some(row.session_version + 1),
                ..UserPatch::default()
            },
        )
        .await
        .unwrap();
    let fresh = store
        .find_user_by_email("ada.new@example.com")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(fresh.encrypted_password, "new-password-hash");
    assert_eq!(fresh.session_version, row.session_version + 1);
    let _ = auth.config();
}

#[tokio::test]
async fn a_refused_google_callback_page_offers_password_reset() {
    let (auth, _, _, _) = setup(profile("google-attacker", "victim@example.com", true));
    auth.register("victim@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut session = MemorySession::new();
    let start = auth
        .handle(request(Method::GET, "/oauth/google/start"), &mut session)
        .await;
    assert_eq!(start.status, StatusCode::SEE_OTHER);
    let location = start.headers[0].1.to_str().unwrap().to_string();
    let state = state(&location);
    let mut callback = request(Method::GET, "/oauth/google/callback");
    callback.params.insert("code", "code");
    callback.params.insert("state", &state);
    let callback = auth.handle(callback, &mut session).await;
    assert_eq!(callback.status, StatusCode::CONFLICT);
    assert!(html(&callback).contains("Reset your password"));
    assert!(html(&callback).contains("reset it if you do not know it"));
}

#[tokio::test]
async fn changing_the_google_email_revokes_links_for_the_old_address() {
    let (auth, _, _, store) = setup(profile("google-123", "ada.new@example.com", true));
    register(&auth).await;
    link_subject(&store, "ada@example.com", "google-123").await;
    auth.request_password_reset("ada@example.com")
        .await
        .unwrap();
    let id = store
        .find_user_by_email("ada@example.com")
        .await
        .unwrap()
        .unwrap()
        .id
        .unwrap();
    assert_eq!(
        store
            .count_tokens(id, TokenPurpose::ResetPassword)
            .await
            .unwrap(),
        1
    );
    let mut session = MemorySession::new();
    let url = auth.google_authorize_url(&mut session).await.unwrap();
    auth.google_callback("code", &state(&url), None, &mut session)
        .await
        .unwrap();
    assert_eq!(
        store
            .count_tokens(id, TokenPurpose::ResetPassword)
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn a_changed_google_email_cannot_collide_with_another_account() {
    let (auth, _, _, store) = setup(profile("google-123", "grace@example.com", true));
    register(&auth).await;
    auth.register("grace@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    link_subject(&store, "ada@example.com", "google-123").await;
    let mut session = MemorySession::new();
    let url = auth.google_authorize_url(&mut session).await.unwrap();
    let error = auth
        .google_callback("code", &state(&url), None, &mut session)
        .await
        .unwrap_err();
    assert_eq!(error.status(), StatusCode::CONFLICT);
    assert_eq!(
        store
            .find_user_by_email("ada@example.com")
            .await
            .unwrap()
            .unwrap()
            .email,
        "ada@example.com"
    );
}

#[tokio::test]
async fn one_click_does_not_bypass_a_lockout() {
    let (auth, _, _, store) = setup(profile("google-123", "ada@example.com", true));
    register(&auth).await;
    let id = store
        .find_user_by_email("ada@example.com")
        .await
        .unwrap()
        .unwrap()
        .id
        .unwrap();
    store
        .update_user(
            id,
            UserPatch {
                locked_at: Some("2999-01-01 00:00:00".to_string()),
                ..UserPatch::default()
            },
        )
        .await
        .unwrap();
    let mut session = MemorySession::new();
    let url = auth.google_authorize_url(&mut session).await.unwrap();
    let error = auth
        .google_callback("code", &state(&url), None, &mut session)
        .await
        .unwrap_err();
    assert_eq!(error.status(), StatusCode::CONFLICT);
    assert!(auth.current_user(&session).await.unwrap().is_none());
}

#[tokio::test]
async fn one_click_requires_a_client_id_and_secret() {
    let config = AuthConfig {
        google: Some(GoogleOAuth::new("", "secret")),
        ..AuthConfig::default()
    };
    let error = Auth::new(
        Arc::new(MemoryStore::new()),
        config,
        CookieConfig::default(),
    )
    .unwrap_err();
    assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn one_click_rejects_an_unverified_email() {
    let (auth, _, _, _) = setup(profile("google-123", "ada@example.com", false));
    let mut session = MemorySession::new();
    let url = auth.google_authorize_url(&mut session).await.unwrap();
    assert!(auth
        .google_callback("code", &state(&url), None, &mut session)
        .await
        .is_err());
}

#[tokio::test]
async fn google_routes_are_absent_by_default() {
    let auth = Auth::new(
        Arc::new(MemoryStore::new()),
        AuthConfig::default(),
        CookieConfig::default(),
    )
    .unwrap();
    let mut session = MemorySession::new();
    let page = auth
        .handle(request(Method::GET, "/login"), &mut session)
        .await;
    assert!(!html(&page).contains("Continue with Google"));
    let start = auth
        .handle(request(Method::GET, "/oauth/google/start"), &mut session)
        .await;
    assert_eq!(start.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_login_page_and_routes_only_appear_when_configured() {
    let (auth, _, _, _) = setup(profile("google-123", "ada@example.com", true));
    let mut session = MemorySession::new();
    let page = auth
        .handle(request(Method::GET, "/login"), &mut session)
        .await;
    assert!(html(&page).contains("Continue with Google"));
    let start = auth
        .handle(request(Method::GET, "/oauth/google/start"), &mut session)
        .await;
    assert_eq!(start.status, StatusCode::SEE_OTHER);
    assert!(start.headers[0]
        .1
        .to_str()
        .unwrap()
        .starts_with("https://accounts.google.com/"));
}
