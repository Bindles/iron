//! Audit coverage for the core auth flows.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use iron_auth_core::{
    totp_code, AuditResult, Auth, AuthAuditEvent, AuthConfig, CookieConfig, MemoryAuditSink,
    MemoryMailer, MemorySession, MemoryStore,
};

const PASSWORD: &str = "correct horse battery staple";
const NEW_PASSWORD: &str = "a different correct horse battery";

fn fixture(config: AuthConfig) -> (Auth, Arc<MemoryAuditSink>, MemoryMailer) {
    let store = Arc::new(MemoryStore::new());
    let sink = Arc::new(MemoryAuditSink::new());
    let mailer = MemoryMailer::new();
    let auth = Auth::new_with_mailer_and_audit(
        store,
        config,
        CookieConfig::default(),
        Arc::new(mailer.clone()),
        sink.clone(),
    )
    .unwrap();
    (auth, sink, mailer)
}

fn token(mail: &iron_auth_core::Email) -> String {
    mail.body
        .rsplit_once("token=")
        .expect("mail contains a token link")
        .1
        .split_whitespace()
        .next()
        .unwrap()
        .to_string()
}

fn has(events: &[AuthAuditEvent], action: &str, result: AuditResult) -> bool {
    events
        .iter()
        .any(|event| event.action == action && event.result == result)
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

#[tokio::test]
async fn register_sign_in_sign_out_and_failure_emit_redacted_events() {
    let (auth, sink, _) = fixture(AuthConfig::default());
    auth.register("Ada@Example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();

    let mut session = MemorySession::new();
    let sign_in = auth
        .sign_in(
            "ada@example.com",
            PASSWORD,
            false,
            Some("203.0.113.9"),
            &mut session,
        )
        .await
        .unwrap();
    auth.sign_out(Some(&sign_in.user), &mut session)
        .await
        .unwrap();

    let mut failed = MemorySession::new();
    let error = auth
        .sign_in(
            "ada@example.com",
            "wrong password",
            false,
            Some("203.0.113.9"),
            &mut failed,
        )
        .await
        .unwrap_err();
    assert_eq!(error.status(), http::StatusCode::UNAUTHORIZED);

    let events = sink.events();
    assert!(has(&events, "auth.register", AuditResult::Success));
    assert!(has(&events, "auth.sign_in", AuditResult::Success));
    assert!(has(&events, "auth.sign_in", AuditResult::Failure));
    assert!(has(&events, "auth.logout", AuditResult::Success));

    let register = events
        .iter()
        .find(|event| event.action == "auth.register")
        .unwrap();
    assert_eq!(register.user_id, Some(1));
    assert_eq!(
        register.metadata.get("email"),
        Some(&"ada@example.com".to_string())
    );
    assert_eq!(register.result.as_str(), "success");

    let sign_in_event = events
        .iter()
        .find(|event| event.action == "auth.sign_in" && event.result == AuditResult::Success)
        .unwrap();
    assert_eq!(sign_in_event.ip.as_deref(), Some("203.0.113.9"));
    assert_eq!(
        sign_in_event.metadata.get("method"),
        Some(&"password".to_string())
    );

    let failure = events
        .iter()
        .find(|event| event.action == "auth.sign_in" && event.result == AuditResult::Failure)
        .unwrap();
    assert_eq!(
        failure.metadata.get("reason"),
        Some(&"invalid_credentials".to_string())
    );

    let all = format!("{events:?}");
    assert!(!all.contains(PASSWORD));
    assert!(!all.contains("wrong password"));
    assert!(!all.contains("remember"));
}

#[tokio::test]
async fn lockout_emits_a_lockout_event() {
    let (auth, sink, _) = fixture(AuthConfig {
        maximum_attempts: 2,
        throttle_attempts: 100,
        ..AuthConfig::default()
    });
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();

    for _ in 0..2 {
        let mut session = MemorySession::new();
        let _ = auth
            .sign_in(
                "ada@example.com",
                "wrong password",
                false,
                None,
                &mut session,
            )
            .await;
    }

    let events = sink.events();
    assert!(has(&events, "auth.lockout", AuditResult::Success));
    let lockout = events
        .iter()
        .find(|event| event.action == "auth.lockout")
        .unwrap();
    assert_eq!(lockout.user_id, Some(1));
    assert_eq!(
        lockout.metadata.get("reason"),
        Some(&"maximum_attempts".to_string())
    );
    assert!(!format!("{events:?}").contains(PASSWORD));
}

#[tokio::test]
async fn confirmation_reset_and_unlock_emit_events() {
    let (auth, sink, mailer) = fixture(AuthConfig {
        confirmable: true,
        ..AuthConfig::default()
    });
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let confirmation = token(&mailer.last_for("confirmation").expect("confirmation mail"));
    auth.confirm(&confirmation).await.unwrap();

    auth.request_password_reset("ada@example.com")
        .await
        .unwrap();
    let reset = token(&mailer.last_for("reset_password").expect("reset mail"));
    let mut session = MemorySession::new();
    auth.reset_password(&reset, NEW_PASSWORD, NEW_PASSWORD, &mut session)
        .await
        .unwrap();

    let events = sink.events();
    assert!(has(&events, "auth.confirm", AuditResult::Success));
    assert!(has(&events, "auth.password_reset", AuditResult::Success));
    assert!(!format!("{events:?}").contains(PASSWORD));
    assert!(!format!("{events:?}").contains(NEW_PASSWORD));
}

#[tokio::test]
async fn unlock_emits_an_unlock_event() {
    let (auth, sink, mailer) = fixture(AuthConfig {
        maximum_attempts: 1,
        throttle_attempts: 100,
        ..AuthConfig::default()
    });
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut session = MemorySession::new();
    let _ = auth
        .sign_in(
            "ada@example.com",
            "wrong password",
            false,
            None,
            &mut session,
        )
        .await;

    let unlock = token(&mailer.last_for("unlock").expect("unlock mail"));
    auth.unlock(&unlock).await.unwrap();

    let events = sink.events();
    assert!(has(&events, "auth.lockout", AuditResult::Success));
    assert!(has(&events, "auth.unlock", AuditResult::Success));
}

#[tokio::test]
async fn totp_enable_disable_and_recovery_revoke_emit_events() {
    let (auth, sink, _) = fixture(AuthConfig::default());
    let user = auth
        .register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let (secret, _) = auth.begin_totp(user.id).await.unwrap();
    let codes = auth
        .confirm_totp(user.id, &totp_code(&secret, now()).unwrap())
        .await
        .unwrap();
    sink.clear();

    let mut session = MemorySession::new();
    let pending = auth
        .sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();
    assert!(pending.totp_required);
    let signed = auth
        .sign_in_totp(&codes[0], None, &mut session)
        .await
        .unwrap();
    assert!(!signed.totp_required && signed.user.totp_enabled);

    let events = sink.events();
    assert!(has(&events, "auth.session_revoke", AuditResult::Success));
    let revoke = events
        .iter()
        .find(|event| event.action == "auth.session_revoke")
        .unwrap();
    assert_eq!(
        revoke.metadata.get("reason"),
        Some(&"recovery_code".to_string())
    );

    auth.disable_totp(user.id, &totp_code(&secret, now()).unwrap())
        .await
        .unwrap();
    assert!(has(
        &sink.events(),
        "auth.totp_disable",
        AuditResult::Success
    ));
    assert!(!format!("{:?}", sink.events()).contains(&secret));
}
