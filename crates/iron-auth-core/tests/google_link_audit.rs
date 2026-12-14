//! Google link and unlink audit events: one record per change, no secrets.

use std::sync::Arc;

use iron_auth_core::{
    AuditResult, Auth, AuthAuditEvent, AuthConfig, AuthStore, CookieConfig, GoogleApi, GoogleOAuth,
    GoogleProfile, MemoryAuditSink, MemoryMailer, MemorySession, MemoryStore,
};

const PASSWORD: &str = "correct horse battery staple";

struct FakeGoogle {
    profile: GoogleProfile,
}

#[async_trait::async_trait]
impl GoogleApi for FakeGoogle {
    async fn profile(
        &self,
        _code: &str,
        verifier: &str,
    ) -> Result<GoogleProfile, iron_auth_core::AuthError> {
        assert!(!verifier.is_empty());
        Ok(self.profile.clone())
    }
}

fn profile(subject: &str, email: &str) -> GoogleProfile {
    GoogleProfile {
        subject: subject.to_string(),
        email: email.to_string(),
        email_verified: true,
    }
}

fn setup(profile: GoogleProfile) -> (Auth, Arc<MemoryAuditSink>, Arc<MemoryStore>) {
    let store = Arc::new(MemoryStore::new());
    let sink = Arc::new(MemoryAuditSink::new());
    let config = AuthConfig {
        google: Some(GoogleOAuth::new("client-id", "client-secret")),
        ..AuthConfig::default()
    };
    let auth = Auth::new_with_google_and_audit(
        store.clone(),
        config,
        CookieConfig::default(),
        Arc::new(MemoryMailer::new()),
        Some(Arc::new(FakeGoogle { profile })),
        sink.clone(),
    )
    .unwrap();
    (auth, sink, store)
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

async fn sign_in(auth: &Auth, email: &str) -> MemorySession {
    let mut session = MemorySession::new();
    auth.sign_in(email, PASSWORD, false, None, &mut session)
        .await
        .unwrap();
    session
}

fn matching(sink: &MemoryAuditSink, action: &str, result: AuditResult) -> Vec<AuthAuditEvent> {
    sink.events()
        .into_iter()
        .filter(|event| event.action == action && event.result == result)
        .collect()
}

fn one(sink: &MemoryAuditSink, action: &str, result: AuditResult) -> AuthAuditEvent {
    let events = matching(sink, action, result);
    assert_eq!(
        events.len(),
        1,
        "expected one {action} {result:?} event, got {events:?}"
    );
    events.into_iter().next().unwrap()
}

fn assert_no_secrets(sink: &MemoryAuditSink) {
    // Registration records the address on purpose; this card owns the two
    // Google events, so the redaction rule is checked where it applies.
    for event in sink
        .events()
        .into_iter()
        .filter(|event| event.action == "auth.google_link" || event.action == "auth.google_unlink")
    {
        for (key, value) in event.metadata {
            assert!(
                !value.contains('@')
                    && !value.contains("google-subject")
                    && !value.contains(PASSWORD)
                    && !value.contains("code"),
                "event {action} leaked {key}={value}",
                action = event.action
            );
        }
    }
}

#[tokio::test]
async fn a_new_link_is_recorded_once_without_secrets() {
    let (auth, sink, store) = setup(profile("google-subject-1", "ada@example.com"));
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut session = sign_in(&auth, "ada@example.com").await;

    let url = auth.google_authorize_url(&mut session).await.unwrap();
    let sign_in = auth
        .google_sign_in("code", &state(&url), None, &mut session)
        .await
        .unwrap();
    assert_eq!(sign_in.user.id, 1);

    let stored = store
        .find_user_by_email("ada@example.com")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.oauth_subject.as_deref(), Some("google-subject-1"));

    let event = one(&sink, "auth.google_link", AuditResult::Success);
    assert_eq!(event.user_id, Some(1));
    assert!(event.metadata.is_empty(), "success stays quiet");
    assert_no_secrets(&sink);
}

#[tokio::test]
async fn an_unlink_is_recorded_once_without_secrets() {
    let (auth, sink, store) = setup(profile("google-subject-1", "ada@example.com"));
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut session = sign_in(&auth, "ada@example.com").await;
    let url = auth.google_authorize_url(&mut session).await.unwrap();
    auth.google_sign_in("code", &state(&url), None, &mut session)
        .await
        .unwrap();

    auth.disconnect_google(1).await.unwrap();
    let stored = store
        .find_user_by_email("ada@example.com")
        .await
        .unwrap()
        .unwrap();
    assert!(stored.oauth_subject.is_none());

    let event = one(&sink, "auth.google_unlink", AuditResult::Success);
    assert_eq!(event.user_id, Some(1));
    assert_no_secrets(&sink);
}

#[tokio::test]
async fn an_address_mismatch_is_a_refused_link() {
    let (auth, sink, store) = setup(profile("google-subject-1", "grace@example.com"));
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut session = sign_in(&auth, "ada@example.com").await;

    let url = auth.google_authorize_url(&mut session).await.unwrap();
    let error = auth
        .google_sign_in("code", &state(&url), None, &mut session)
        .await
        .unwrap_err();
    assert_eq!(error.status().as_u16(), 409);
    assert!(store
        .find_user_by_email("ada@example.com")
        .await
        .unwrap()
        .unwrap()
        .oauth_subject
        .is_none());

    let event = one(&sink, "auth.google_link", AuditResult::Failure);
    assert_eq!(event.user_id, Some(1));
    assert_eq!(
        event.metadata.get("reason").map(String::as_str),
        Some("address_mismatch")
    );
    assert_no_secrets(&sink);
}

#[tokio::test]
async fn an_anonymous_callback_never_adopts_a_password_account() {
    let (auth, sink, _) = setup(profile("google-subject-1", "ada@example.com"));
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut session = MemorySession::new();

    let url = auth.google_authorize_url(&mut session).await.unwrap();
    let error = auth
        .google_sign_in("code", &state(&url), None, &mut session)
        .await
        .unwrap_err();
    assert_eq!(error.status().as_u16(), 409);

    let event = one(&sink, "auth.google_link", AuditResult::Failure);
    assert_eq!(event.user_id, None);
    assert_eq!(
        event.metadata.get("reason").map(String::as_str),
        Some("account_exists")
    );
    assert_no_secrets(&sink);
}

#[tokio::test]
async fn a_subject_owned_by_another_account_is_a_refused_link() {
    let (auth, sink, _) = setup(profile("google-subject-1", "ada@example.com"));
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut first = sign_in(&auth, "ada@example.com").await;
    let url = auth.google_authorize_url(&mut first).await.unwrap();
    auth.google_sign_in("code", &state(&url), None, &mut first)
        .await
        .unwrap();

    auth.register("grace@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut second = sign_in(&auth, "grace@example.com").await;
    let url = auth.google_authorize_url(&mut second).await.unwrap();
    let error = auth
        .google_sign_in("code", &state(&url), None, &mut second)
        .await
        .unwrap_err();
    assert_eq!(error.status().as_u16(), 409);

    let failures = matching(&sink, "auth.google_link", AuditResult::Failure);
    assert_eq!(failures.len(), 1);
    assert_eq!(
        failures[0].metadata.get("reason").map(String::as_str),
        Some("subject_linked_elsewhere")
    );
    assert_no_secrets(&sink);
}

#[tokio::test]
async fn an_account_without_a_password_cannot_unlink() {
    let (auth, sink, _) = setup(profile("google-subject-new", "new@example.com"));
    let mut session = MemorySession::new();
    let url = auth.google_authorize_url(&mut session).await.unwrap();
    let sign_in = auth
        .google_sign_in("code", &state(&url), None, &mut session)
        .await
        .unwrap();
    assert!(!sign_in.user.password_set);

    let error = auth.disconnect_google(sign_in.user.id).await.unwrap_err();
    assert_eq!(error.status().as_u16(), 409);

    let event = one(&sink, "auth.google_unlink", AuditResult::Failure);
    assert_eq!(
        event.metadata.get("reason").map(String::as_str),
        Some("password_required")
    );
    assert_no_secrets(&sink);
}
