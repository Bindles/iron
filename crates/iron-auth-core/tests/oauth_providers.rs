//! Provider-neutral OAuth: GitHub and Microsoft share the Google flow seam.

use std::sync::{Arc, Mutex};

use iron_auth_core::{
    Auth, AuthConfig, AuthError, AuthModules, AuthStore, Body, CookieConfig, EmailRules,
    MemoryAuditSink, MemorySession, MemoryStore, OAuthApi, OAuthClient, OAuthProfile, Patch,
    RequestData, Session, UserPatch,
};

const PASSWORD: &str = "correct horse battery staple";

struct FakeOAuth {
    profile: OAuthProfile,
    calls: Mutex<usize>,
}

impl FakeOAuth {
    fn new(subject: &str, email: &str, verified: bool) -> Arc<FakeOAuth> {
        Arc::new(FakeOAuth {
            profile: OAuthProfile {
                subject: subject.to_string(),
                email: email.to_string(),
                email_verified: verified,
            },
            calls: Mutex::new(0),
        })
    }
}

#[async_trait::async_trait]
impl OAuthApi for FakeOAuth {
    async fn profile(&self, _code: &str, verifier: &str) -> Result<OAuthProfile, AuthError> {
        assert!(!verifier.is_empty());
        *self.calls.lock().unwrap() += 1;
        Ok(self.profile.clone())
    }
}

fn setup(config: AuthConfig) -> (Auth, Arc<MemoryStore>, Arc<MemoryAuditSink>) {
    let store = Arc::new(MemoryStore::new());
    let audit = Arc::new(MemoryAuditSink::new());
    let auth = Auth::new_with_audit(
        store.clone(),
        config,
        CookieConfig::default(),
        audit.clone(),
    )
    .unwrap();
    (auth, store, audit)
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

fn html(reply: &iron_auth_core::Reply) -> String {
    match &reply.body {
        Body::Html(body) => body.clone(),
        other => panic!("expected HTML, got {other:?}"),
    }
}

#[tokio::test]
async fn github_and_microsoft_share_the_provider_seam() {
    let config = AuthConfig {
        github: Some(OAuthClient::new("ghid", "ghsecret")),
        microsoft: Some(OAuthClient::new("msid", "mssecret")),
        ..AuthConfig::default()
    };
    let (auth, store, audit) = setup(config);
    let github = FakeOAuth::new("gh-1", "Ada@Example.com", true);
    auth.register_oauth_provider("github", github.clone());

    let mut session = MemorySession::new();
    let url = auth
        .oauth_authorize_url("github", &mut session)
        .await
        .unwrap();
    assert!(
        url.starts_with("https://github.com/login/oauth/authorize?"),
        "{url}"
    );
    assert!(url.contains("client_id=ghid"), "{url}");
    assert!(url.contains("code_challenge="), "{url}");
    assert!(url.contains("scope=read%3Auser%20user%3Aemail"), "{url}");
    let github_state = state(&url);

    let user = auth
        .oauth_callback(
            "github",
            "code",
            &github_state,
            Some("203.0.113.5"),
            &mut session,
        )
        .await
        .unwrap();
    assert_eq!(user.email, "ada@example.com");
    assert_eq!(user.oauth_provider, "github");
    assert!(!user.google_connected);
    assert!(user.confirmed);
    assert_eq!(*github.calls.lock().unwrap(), 1);
    assert!(auth.current_user(&session).await.unwrap().is_some());
    let stored = store
        .find_user_by_email("ada@example.com")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.oauth_provider, "github");
    assert_eq!(stored.oauth_subject.as_deref(), Some("gh-1"));

    // A state is single-use, including through the shared flow.
    let replay = auth
        .oauth_callback("github", "code", &github_state, None, &mut session)
        .await
        .unwrap_err();
    assert_eq!(replay.status(), http::StatusCode::UNAUTHORIZED);

    // A configured provider starts its own flow.
    let mut microsoft_session = MemorySession::new();
    let microsoft_url = auth
        .oauth_authorize_url("microsoft", &mut microsoft_session)
        .await
        .unwrap();
    assert!(
        microsoft_url
            .starts_with("https://login.microsoftonline.com/common/oauth2/v2.0/authorize?"),
        "{microsoft_url}"
    );
    assert!(microsoft_url.contains("client_id=msid"), "{microsoft_url}");

    // An unknown provider is not found.
    let unknown = auth
        .oauth_authorize_url("apple", &mut microsoft_session)
        .await
        .unwrap_err();
    assert_eq!(unknown.status(), http::StatusCode::NOT_FOUND);

    let login = auth
        .handle(RequestData::get("/login"), &mut MemorySession::new())
        .await;
    let page = html(&login);
    assert!(page.contains("Continue with GitHub"), "{page}");
    assert!(page.contains("Continue with Microsoft"), "{page}");
    assert!(!page.contains("Continue with Google"), "{page}");

    assert!(audit
        .events()
        .iter()
        .any(|event| event.action == "auth.github_link"));
}

#[tokio::test]
async fn microsoft_links_an_existing_account_and_disconnects() {
    let config = AuthConfig {
        microsoft: Some(OAuthClient::new("msid", "mssecret")),
        ..AuthConfig::default()
    };
    let (auth, store, audit) = setup(config);
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let microsoft = FakeOAuth::new("ms-1", "ada@example.com", true);
    auth.register_oauth_provider("microsoft", microsoft.clone());

    let mut session = MemorySession::new();
    auth.sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();
    let url = auth
        .oauth_authorize_url("microsoft", &mut session)
        .await
        .unwrap();
    let user = auth
        .oauth_callback("microsoft", "code", &state(&url), None, &mut session)
        .await
        .unwrap();
    assert_eq!(user.oauth_provider, "microsoft");
    assert_eq!(user.id, 1);

    let account = auth
        .handle(RequestData::get("/account"), &mut session)
        .await;
    let page = html(&account);
    assert!(page.contains("Microsoft connected."), "{page}");
    assert!(page.contains("Disconnect Microsoft"), "{page}");

    let disconnect = auth
        .handle(
            {
                let mut request =
                    RequestData::new(http::Method::POST, "/account/microsoft/disconnect");
                request.csrf_submitted = Some(session.csrf_token().to_string());
                request
            },
            &mut session,
        )
        .await;
    assert_eq!(disconnect.status, http::StatusCode::SEE_OTHER);
    let stored = store
        .find_user_by_email("ada@example.com")
        .await
        .unwrap()
        .unwrap();
    assert!(stored.oauth_subject.is_none());
    assert!(stored.oauth_provider.is_empty());
    assert!(audit
        .events()
        .iter()
        .any(|event| event.action == "auth.microsoft_unlink"));
}

#[tokio::test]
async fn provider_email_rules_unverified_email_and_state_mismatch_are_refused() {
    // Email pattern rules apply to a provider profile before account creation.
    let config = AuthConfig {
        github: Some(OAuthClient::new("ghid", "ghsecret")),
        email_rules: EmailRules::pattern("*@example.com"),
        ..AuthConfig::default()
    };
    let (auth, store, _) = setup(config);
    auth.register_oauth_provider("github", FakeOAuth::new("gh-bad", "ada@other.test", true));
    let mut session = MemorySession::new();
    let url = auth
        .oauth_authorize_url("github", &mut session)
        .await
        .unwrap();
    let error = auth
        .oauth_callback("github", "code", &state(&url), None, &mut session)
        .await
        .unwrap_err();
    assert_eq!(error.status(), http::StatusCode::UNAUTHORIZED);
    assert!(store
        .find_user_by_email("ada@other.test")
        .await
        .unwrap()
        .is_none());

    // An unverified provider address is refused.
    let config = AuthConfig {
        github: Some(OAuthClient::new("ghid", "ghsecret")),
        ..AuthConfig::default()
    };
    let (auth, store, _) = setup(config);
    auth.register_oauth_provider(
        "github",
        FakeOAuth::new("gh-unverified", "ada@example.com", false),
    );
    let mut session = MemorySession::new();
    let url = auth
        .oauth_authorize_url("github", &mut session)
        .await
        .unwrap();
    let error = auth
        .oauth_callback("github", "code", &state(&url), None, &mut session)
        .await
        .unwrap_err();
    assert_eq!(error.status(), http::StatusCode::UNAUTHORIZED);
    assert!(store
        .find_user_by_email("ada@example.com")
        .await
        .unwrap()
        .is_none());

    // State from another session does not complete this callback.
    let (auth, _, _) = setup(AuthConfig {
        github: Some(OAuthClient::new("ghid", "ghsecret")),
        ..AuthConfig::default()
    });
    auth.register_oauth_provider("github", FakeOAuth::new("gh-1", "ada@example.com", true));
    let mut first = MemorySession::new();
    let mut second = MemorySession::new();
    let state_first = state(
        &auth
            .oauth_authorize_url("github", &mut first)
            .await
            .unwrap(),
    );
    let error = auth
        .oauth_callback("github", "code", &state_first, None, &mut second)
        .await
        .unwrap_err();
    assert_eq!(error.status(), http::StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_subject_collision_with_another_provider_never_signs_in_to_that_account() {
    let config = AuthConfig {
        github: Some(OAuthClient::new("ghid", "ghsecret")),
        ..AuthConfig::default()
    };
    let (auth, store, _) = setup(config);
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let row = store
        .find_user_by_email("ada@example.com")
        .await
        .unwrap()
        .unwrap();
    store
        .update_user(
            row.id.unwrap(),
            UserPatch {
                oauth_provider: Some("microsoft".to_string()),
                oauth_subject: Patch::Set("shared-subject".to_string()),
                ..UserPatch::default()
            },
        )
        .await
        .unwrap();
    auth.register_oauth_provider(
        "github",
        FakeOAuth::new("shared-subject", "new@example.com", true),
    );
    let mut session = MemorySession::new();
    let url = auth
        .oauth_authorize_url("github", &mut session)
        .await
        .unwrap();
    let error = auth
        .oauth_callback("github", "code", &state(&url), None, &mut session)
        .await
        .unwrap_err();
    assert_eq!(error.status(), http::StatusCode::CONFLICT);
    assert!(auth.current_user(&session).await.unwrap().is_none());
    let stored = store
        .find_user_by_email("ada@example.com")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.oauth_provider, "microsoft");
    assert_eq!(stored.oauth_subject.as_deref(), Some("shared-subject"));
    assert!(store
        .find_user_by_email("new@example.com")
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn disabled_omniauthable_hides_provider_routes_and_buttons() {
    let config = AuthConfig {
        github: Some(OAuthClient::new("ghid", "ghsecret")),
        modules: AuthModules::all().set("omniauthable", false),
        ..AuthConfig::default()
    };
    let (auth, store, _) = setup(config);
    auth.register_oauth_provider("github", FakeOAuth::new("gh-1", "ada@example.com", true));
    let mut session = MemorySession::new();

    for path in ["/oauth/github/start", "/oauth/github/callback"] {
        let reply = auth.handle(RequestData::get(path), &mut session).await;
        assert_eq!(reply.status, http::StatusCode::NOT_FOUND, "GET {path}");
    }
    let error = auth
        .oauth_authorize_url("github", &mut session)
        .await
        .unwrap_err();
    assert_eq!(error.status(), http::StatusCode::NOT_FOUND);
    let login = auth.handle(RequestData::get("/login"), &mut session).await;
    let page = html(&login);
    assert!(!page.contains("GitHub"), "{page}");
    assert!(store
        .find_user_by_email("ada@example.com")
        .await
        .unwrap()
        .is_none());
}
