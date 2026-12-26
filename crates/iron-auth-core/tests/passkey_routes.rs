//! Passkey routes over the neutral core with a scripted backend.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use http::{Method, StatusCode};
use iron_auth_core::{
    totp_code, Auth, AuthConfig, AuthError, AuthModules, AuthStore, AuthUser, Body, CookieConfig,
    MemoryAuditSink, MemorySession, MemoryStore, Params, PasskeyBackend, PasskeyChallenge,
    PasskeyFactorSummary, PasskeySummary, Reply, RequestData, Session,
};

const PASSWORD: &str = "correct horse battery staple";

#[derive(Default)]
struct FakeState {
    passkeys: Vec<(i64, PasskeySummary)>,
    challenges: BTreeMap<String, (String, i64)>,
    next: u32,
    last_registration_start: Option<(i64, i64, u64)>,
}

#[derive(Clone, Default)]
struct FakeBackend {
    state: Arc<Mutex<FakeState>>,
}

impl FakeBackend {
    fn add_passkey(&self, user_id: i64, name: &str) -> String {
        let mut state = self.state.lock().unwrap();
        state.next += 1;
        let credential_id = format!("cred-{}", state.next);
        state.passkeys.push((
            user_id,
            PasskeySummary {
                credential_id: credential_id.clone(),
                name: name.to_string(),
                created_at: 1_700_000_000,
                last_used_at: None,
            },
        ));
        credential_id
    }

    fn list_for(&self, user_id: i64) -> Vec<PasskeySummary> {
        self.state
            .lock()
            .unwrap()
            .passkeys
            .iter()
            .filter(|(owner, _)| *owner == user_id)
            .map(|(_, summary)| summary.clone())
            .collect()
    }

    fn challenge(state: &mut FakeState, kind: &str, user_id: i64) -> PasskeyChallenge {
        state.next += 1;
        let state_id = format!("{kind}-{}", state.next);
        state
            .challenges
            .insert(state_id.clone(), (kind.to_string(), user_id));
        PasskeyChallenge {
            state_id,
            challenge: serde_json::json!({ "publicKey": { "challenge": "dGVzdA" } }),
        }
    }

    fn check_fresh(
        last_auth_at: i64,
        now: i64,
        maximum_age: Duration,
        last_start: &mut Option<(i64, i64, u64)>,
    ) -> iron_auth_core::AuthResult<()> {
        *last_start = Some((last_auth_at, now, maximum_age.as_secs()));
        if last_auth_at <= 0 || last_auth_at > now {
            return Err(AuthError::new(
                StatusCode::FORBIDDEN,
                "Sign in again before changing passkeys.",
            ));
        }
        if now.saturating_sub(last_auth_at) > maximum_age.as_secs() as i64 {
            return Err(AuthError::new(
                StatusCode::FORBIDDEN,
                "Sign in again before changing passkeys.",
            ));
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl PasskeyBackend for FakeBackend {
    async fn list(&self, user_id: i64) -> iron_auth_core::AuthResult<Vec<PasskeySummary>> {
        Ok(self.list_for(user_id))
    }

    async fn start_registration(
        &self,
        _scope: &str,
        user_id: i64,
        _email: &str,
        _display_name: &str,
        last_auth_at: i64,
        now: i64,
        maximum_age: Duration,
    ) -> iron_auth_core::AuthResult<PasskeyChallenge> {
        let mut state = self.state.lock().unwrap();
        let mut last = state.last_registration_start;
        Self::check_fresh(last_auth_at, now, maximum_age, &mut last)?;
        state.last_registration_start = last;
        Ok(Self::challenge(&mut state, "register", user_id))
    }

    async fn finish_registration(
        &self,
        state_id: &str,
        credential: serde_json::Value,
        name: &str,
    ) -> iron_auth_core::AuthResult<PasskeySummary> {
        let mut state = self.state.lock().unwrap();
        let Some((kind, user_id)) = state.challenges.remove(state_id) else {
            return Err(AuthError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "That passkey challenge is invalid or expired.",
            ));
        };
        if kind != "register" || credential["id"] != "ok" {
            return Err(AuthError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Passkey verification failed.",
            ));
        }
        state.next += 1;
        let summary = PasskeySummary {
            credential_id: format!("cred-{}", state.next),
            name: if name.trim().is_empty() {
                "Passkey".to_string()
            } else {
                name.trim().to_string()
            },
            created_at: 1_700_000_000,
            last_used_at: None,
        };
        state.passkeys.push((user_id, summary.clone()));
        Ok(summary)
    }

    async fn start_authentication(
        &self,
        user_id: i64,
    ) -> iron_auth_core::AuthResult<PasskeyChallenge> {
        let mut state = self.state.lock().unwrap();
        if !state.passkeys.iter().any(|(owner, _)| *owner == user_id) {
            return Err(AuthError::new(
                StatusCode::UNAUTHORIZED,
                "Passkey sign-in is not available for that account.",
            ));
        }
        Ok(Self::challenge(&mut state, "auth", user_id))
    }

    async fn finish_authentication(
        &self,
        state_id: &str,
        credential: serde_json::Value,
    ) -> iron_auth_core::AuthResult<i64> {
        let mut state = self.state.lock().unwrap();
        let Some((kind, user_id)) = state.challenges.remove(state_id) else {
            return Err(AuthError::new(
                StatusCode::UNAUTHORIZED,
                "That passkey challenge is invalid or expired.",
            ));
        };
        if kind != "auth" || credential["id"] != "ok" {
            return Err(AuthError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Passkey verification failed.",
            ));
        }
        Ok(user_id)
    }

    async fn rename(
        &self,
        user_id: i64,
        credential_id: &str,
        name: &str,
    ) -> iron_auth_core::AuthResult<PasskeySummary> {
        let mut state = self.state.lock().unwrap();
        let Some((_, summary)) = state
            .passkeys
            .iter_mut()
            .find(|(owner, summary)| *owner == user_id && summary.credential_id == credential_id)
        else {
            return Err(AuthError::new(StatusCode::NOT_FOUND, "Passkey not found."));
        };
        summary.name = name.trim().to_string();
        Ok(summary.clone())
    }

    async fn remove_with_step_up(
        &self,
        user_id: i64,
        credential_id: &str,
        summary: PasskeyFactorSummary,
        last_auth_at: i64,
        now: i64,
        maximum_age: Duration,
    ) -> iron_auth_core::AuthResult<bool> {
        let mut state = self.state.lock().unwrap();
        let mut last = None;
        Self::check_fresh(last_auth_at, now, maximum_age, &mut last)?;
        if summary.passkey_count <= 1 && !summary.has_password && !summary.totp_enabled {
            return Err(AuthError::new(
                StatusCode::CONFLICT,
                "The last sign-in factor cannot be removed.",
            ));
        }
        let Some(index) = state
            .passkeys
            .iter()
            .position(|(owner, item)| *owner == user_id && item.credential_id == credential_id)
        else {
            return Ok(false);
        };
        state.passkeys.remove(index);
        Ok(true)
    }

    async fn delete_all(&self, user_id: i64) -> iron_auth_core::AuthResult<()> {
        let mut state = self.state.lock().unwrap();
        state.passkeys.retain(|(owner, _)| *owner != user_id);
        state.challenges.retain(|_, (_, owner)| *owner != user_id);
        Ok(())
    }
}

fn auth_with(config: AuthConfig) -> (Auth, Arc<MemoryStore>, Arc<MemoryAuditSink>, FakeBackend) {
    let store = Arc::new(MemoryStore::new());
    let audit = Arc::new(MemoryAuditSink::new());
    let auth = Auth::new_with_audit(
        store.clone(),
        config,
        CookieConfig::default(),
        audit.clone(),
    )
    .unwrap();
    let backend = FakeBackend::default();
    auth.register_passkey_backend(Arc::new(backend.clone()));
    (auth, store, audit, backend)
}

fn params(pairs: &[(&str, &str)]) -> Params {
    let mut params = Params::new();
    for (key, value) in pairs {
        params.insert(*key, *value);
    }
    params
}

fn post(session: &MemorySession, path: &str, fields: &[(&str, &str)]) -> RequestData {
    let mut request = RequestData::new(Method::POST, path);
    request.params = params(fields);
    request.csrf_submitted = Some(session.csrf_token().to_string());
    request.wants_json = true;
    request
}

fn get(session: &MemorySession, path: &str, json: bool) -> RequestData {
    let mut request = RequestData::get(path);
    request.wants_json = json;
    let _ = session;
    request
}

fn html(reply: &Reply) -> String {
    match &reply.body {
        Body::Html(body) => body.clone(),
        other => panic!("expected HTML, got {other:?}"),
    }
}

fn json(reply: &Reply) -> serde_json::Value {
    match &reply.body {
        Body::Json(value) => value.clone(),
        other => panic!("expected JSON, got {other:?}"),
    }
}

async fn signed_in(auth: &Auth) -> MemorySession {
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    let mut session = MemorySession::new();
    auth.sign_in("ada@example.com", PASSWORD, false, None, &mut session)
        .await
        .unwrap();
    session
}

#[tokio::test]
async fn pages_link_when_enabled_and_routes_404_when_disabled() {
    let (plain, _, _, _) = auth_with(AuthConfig::default());
    for path in ["/passkeys", "/passkeys/sign-in"] {
        let reply = plain
            .handle(
                get(&MemorySession::new(), path, false),
                &mut MemorySession::new(),
            )
            .await;
        assert_eq!(reply.status, StatusCode::NOT_FOUND, "GET {path}");
    }
    let login = plain
        .handle(RequestData::get("/login"), &mut MemorySession::new())
        .await;
    assert!(!html(&login).contains("passkey"));

    let config = AuthConfig {
        passkey_enabled: true,
        ..AuthConfig::default()
    };
    let (auth, _, _, _) = auth_with(config);
    let login = auth
        .handle(RequestData::get("/login"), &mut MemorySession::new())
        .await;
    assert!(html(&login).contains("Sign in with a passkey"));
    assert!(html(&login).contains("/passkeys/sign-in"));

    let mut session = signed_in(&auth).await;
    let account = auth
        .handle(RequestData::get("/account"), &mut session)
        .await;
    assert!(html(&account).contains("Manage passkeys"));
    let manage = auth
        .handle(get(&session, "/passkeys", false), &mut session)
        .await;
    assert_eq!(manage.status, StatusCode::OK);
    assert!(html(&manage).contains("Add a passkey"));
    let list = auth
        .handle(get(&session, "/passkeys", true), &mut session)
        .await;
    assert_eq!(json(&list)["passkeys"], serde_json::json!([]));

    let disabled = AuthConfig {
        passkey_enabled: true,
        modules: AuthModules::all().set("passkeys", false),
        ..AuthConfig::default()
    };
    let (auth, _, _, _) = auth_with(disabled);
    let mut session = signed_in(&auth).await;
    let reply = auth
        .handle(get(&session, "/passkeys", false), &mut session)
        .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    let login = auth
        .handle(RequestData::get("/login"), &mut MemorySession::new())
        .await;
    assert!(!html(&login).contains("passkey"));
}

#[tokio::test]
async fn passkey_html_challenge_form_has_state_credential_and_csrf() {
    let config = AuthConfig {
        passkey_enabled: true,
        ..AuthConfig::default()
    };
    let (auth, _, _, _) = auth_with(config);
    let mut session = signed_in(&auth).await;
    let mut start = RequestData::new(Method::POST, "/passkeys/register/start");
    start.csrf_submitted = Some(session.csrf_token().to_string());
    start.wants_json = false;

    let reply = auth.handle(start, &mut session).await;
    assert_eq!(reply.status, StatusCode::OK);
    let body = html(&reply);
    assert!(body.contains("action=\"/auth/passkeys/register/finish\""));
    assert!(body.contains("name=\"state_id\" value=\"register-1\""));
    assert!(body.contains("name=\"credential\""));
    assert!(body.contains("name=\"name\""));
    assert!(body.contains("name=\"authenticity_token\""));
}

#[tokio::test]
async fn enrollment_lists_renames_and_removes_passkeys() {
    let config = AuthConfig {
        passkey_enabled: true,
        ..AuthConfig::default()
    };
    let (auth, _, _, backend) = auth_with(config);
    let mut session = signed_in(&auth).await;

    let mut anonymous = MemorySession::new();
    let unauthenticated_request = post(&anonymous, "/passkeys/register/start", &[]);
    let unauthenticated = auth.handle(unauthenticated_request, &mut anonymous).await;
    assert_eq!(unauthenticated.status, StatusCode::UNAUTHORIZED);

    let mut missing_csrf = post(&session, "/passkeys/register/start", &[]);
    missing_csrf.csrf_submitted = None;
    assert_eq!(
        auth.handle(missing_csrf, &mut session).await.status,
        StatusCode::FORBIDDEN
    );

    let start = auth
        .handle(
            post(&session, "/passkeys/register/start", &[]),
            &mut session,
        )
        .await;
    assert_eq!(start.status, StatusCode::OK);
    let body = json(&start);
    assert_eq!(body["state_id"], "register-1");
    assert!(body["challenge"]["publicKey"]["challenge"].is_string());

    let finish = auth
        .handle(
            post(
                &session,
                "/passkeys/register/finish",
                &[
                    ("state_id", "register-1"),
                    ("credential", r#"{"id":"ok"}"#),
                    ("name", "Laptop"),
                ],
            ),
            &mut session,
        )
        .await;
    assert_eq!(finish.status, StatusCode::CREATED);
    assert_eq!(json(&finish)["passkey"]["name"], "Laptop");
    let credential_id = json(&finish)["passkey"]["credential_id"]
        .as_str()
        .unwrap()
        .to_string();

    let replay = auth
        .handle(
            post(
                &session,
                "/passkeys/register/finish",
                &[("state_id", "register-1"), ("credential", r#"{"id":"ok"}"#)],
            ),
            &mut session,
        )
        .await;
    assert_eq!(replay.status, StatusCode::UNPROCESSABLE_ENTITY);

    let list = auth
        .handle(get(&session, "/passkeys", true), &mut session)
        .await;
    assert_eq!(json(&list)["passkeys"].as_array().unwrap().len(), 1);

    let rename = auth
        .handle(
            post(
                &session,
                &format!("/passkeys/{credential_id}/rename"),
                &[("name", "Work laptop")],
            ),
            &mut session,
        )
        .await;
    assert_eq!(rename.status, StatusCode::OK);
    assert_eq!(json(&rename)["passkey"]["name"], "Work laptop");
    assert_eq!(backend.list_for(1)[0].name, "Work laptop");

    let remove = auth
        .handle(
            post(&session, &format!("/passkeys/{credential_id}/remove"), &[]),
            &mut session,
        )
        .await;
    assert_eq!(remove.status, StatusCode::OK);
    assert_eq!(json(&remove)["removed"], true);
    assert!(backend.list_for(1).is_empty());
    let missing = auth
        .handle(
            post(&session, &format!("/passkeys/{credential_id}/remove"), &[]),
            &mut session,
        )
        .await;
    assert_eq!(missing.status, StatusCode::OK);
    assert_eq!(json(&missing)["removed"], false);
}

#[tokio::test]
async fn passkey_sign_in_start_is_throttled_per_account() {
    let config = AuthConfig {
        passkey_enabled: true,
        throttle_attempts: 2,
        ..AuthConfig::default()
    };
    let (auth, _, _, backend) = auth_with(config);
    let user = auth
        .register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    backend.add_passkey(user.id, "Laptop");
    let mut anonymous = MemorySession::new();
    for _ in 0..2 {
        let start = auth
            .handle(
                post(
                    &anonymous,
                    "/passkeys/sign-in/start",
                    &[("email", "ada@example.com")],
                ),
                &mut anonymous,
            )
            .await;
        assert_eq!(start.status, StatusCode::OK);
    }
    let throttled = auth
        .handle(
            post(
                &anonymous,
                "/passkeys/sign-in/start",
                &[("email", "ada@example.com")],
            ),
            &mut anonymous,
        )
        .await;
    assert_eq!(throttled.status, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn passkey_sign_in_issues_a_session_and_records_the_method() {
    let config = AuthConfig {
        passkey_enabled: true,
        ..AuthConfig::default()
    };
    let (auth, _, audit, backend) = auth_with(config);
    let user = auth
        .register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    backend.add_passkey(user.id, "Laptop");
    let mut anonymous = MemorySession::new();

    let unknown = auth
        .handle(
            post(
                &anonymous,
                "/passkeys/sign-in/start",
                &[("email", "nobody@example.com")],
            ),
            &mut anonymous,
        )
        .await;
    assert_eq!(unknown.status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        json(&unknown)["error"]["message"],
        "Passkey sign-in is not available for that account."
    );

    let start = auth
        .handle(
            post(
                &anonymous,
                "/passkeys/sign-in/start",
                &[("email", "Ada@Example.com")],
            ),
            &mut anonymous,
        )
        .await;
    assert_eq!(start.status, StatusCode::OK);
    let state_id = json(&start)["state_id"].as_str().unwrap().to_string();

    let wire = auth
        .handle(
            post(
                &anonymous,
                "/passkeys/sign-in/finish",
                &[
                    ("state_id", &state_id),
                    ("credential", r#"{"id":"ok"}"#),
                    ("remember_me", "1"),
                ],
            ),
            &mut anonymous,
        )
        .await;
    assert_eq!(wire.status, StatusCode::OK);
    let body = json(&wire);
    assert_eq!(body["user"]["email"], "ada@example.com");
    assert_eq!(body["totp_required"], false);
    assert_eq!(body["remember"], true);
    assert!(wire
        .cookies
        .iter()
        .any(|cookie| cookie.name.contains("remember")));
    assert!(auth.current_user(&anonymous).await.unwrap().is_some());

    let event = audit
        .events()
        .into_iter()
        .find(|event| event.action == "auth.sign_in")
        .expect("sign-in audit event");
    assert!(event
        .metadata
        .iter()
        .any(|(key, value)| key == "method" && value == "passkey"));

    let replay = auth
        .handle(
            post(
                &anonymous,
                "/passkeys/sign-in/finish",
                &[("state_id", &state_id), ("credential", r#"{"id":"ok"}"#)],
            ),
            &mut anonymous,
        )
        .await;
    assert_eq!(replay.status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn passkey_sign_in_stops_at_totp_for_an_enabled_account() {
    let config = AuthConfig {
        passkey_enabled: true,
        ..AuthConfig::default()
    };
    let store = Arc::new(MemoryStore::new());
    let auth = Auth::new(store.clone(), config, CookieConfig::default()).unwrap();
    let backend = FakeBackend::default();
    auth.register_passkey_backend(Arc::new(backend.clone()));
    let user = auth
        .register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    backend.add_passkey(user.id, "Laptop");
    let (secret, _) = auth.begin_totp(user.id).await.unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    auth.confirm_totp(user.id, &totp_code(&secret, now).unwrap())
        .await
        .unwrap();

    let mut session = MemorySession::new();
    let start = auth
        .handle(
            post(
                &session,
                "/passkeys/sign-in/start",
                &[("email", "ada@example.com")],
            ),
            &mut session,
        )
        .await;
    let state_id = json(&start)["state_id"].as_str().unwrap().to_string();
    let pending = auth
        .handle(
            post(
                &session,
                "/passkeys/sign-in/finish",
                &[("state_id", &state_id), ("credential", r#"{"id":"ok"}"#)],
            ),
            &mut session,
        )
        .await;
    assert_eq!(pending.status, StatusCode::OK);
    assert_eq!(json(&pending)["totp_required"], true);
    assert!(auth.current_user(&session).await.unwrap().is_none());
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    auth.sign_in_totp(&totp_code(&secret, now).unwrap(), None, &mut session)
        .await
        .unwrap();
    assert!(auth.current_user(&session).await.unwrap().is_some());
}

#[tokio::test]
async fn step_up_refreshes_freshness_for_passkey_changes() {
    let config = AuthConfig {
        passkey_enabled: true,
        passkey_step_up_within: Duration::from_secs(1),
        ..AuthConfig::default()
    };
    let (auth, _, _, backend) = auth_with(config);
    let mut session = signed_in(&auth).await;
    let user_id = 1;
    backend.add_passkey(user_id, "Laptop");
    tokio::time::sleep(Duration::from_millis(2_100)).await;

    let stale = auth
        .handle(
            post(&session, "/passkeys/register/start", &[]),
            &mut session,
        )
        .await;
    assert_eq!(stale.status, StatusCode::FORBIDDEN);

    let start = auth
        .handle(post(&session, "/passkeys/step-up/start", &[]), &mut session)
        .await;
    assert_eq!(start.status, StatusCode::OK);
    let state_id = json(&start)["state_id"].as_str().unwrap().to_string();
    let finish = auth
        .handle(
            post(
                &session,
                "/passkeys/step-up/finish",
                &[("state_id", &state_id), ("credential", r#"{"id":"ok"}"#)],
            ),
            &mut session,
        )
        .await;
    assert_eq!(finish.status, StatusCode::OK);
    assert_eq!(json(&finish)["stepped_up"], true);

    let fresh = auth
        .handle(
            post(&session, "/passkeys/register/start", &[]),
            &mut session,
        )
        .await;
    assert_eq!(fresh.status, StatusCode::OK);
}

#[tokio::test]
async fn last_factor_guard_and_account_deletion_cleanup() {
    let config = AuthConfig {
        passkey_enabled: true,
        ..AuthConfig::default()
    };
    let store = Arc::new(MemoryStore::new());
    let auth = Auth::new(store.clone(), config.clone(), CookieConfig::default()).unwrap();
    let backend = FakeBackend::default();
    auth.register_passkey_backend(Arc::new(backend.clone()));
    let oauth = store
        .insert_user(AuthUser {
            email: "oauth@example.com".to_string(),
            confirmed_at: "2026-01-01 00:00:00".to_string(),
            created_at: "2026-01-01 00:00:00".to_string(),
            updated_at: "2026-01-01 00:00:00".to_string(),
            ..AuthUser::default()
        })
        .await
        .unwrap();
    let credential = backend.add_passkey(oauth.id.unwrap(), "Only");
    let mut session = MemorySession::new();
    let start = auth
        .handle(
            post(
                &session,
                "/passkeys/sign-in/start",
                &[("email", "oauth@example.com")],
            ),
            &mut session,
        )
        .await;
    let state_id = json(&start)["state_id"].as_str().unwrap().to_string();
    let signed = auth
        .handle(
            post(
                &session,
                "/passkeys/sign-in/finish",
                &[("state_id", &state_id), ("credential", r#"{"id":"ok"}"#)],
            ),
            &mut session,
        )
        .await;
    assert_eq!(signed.status, StatusCode::OK);
    let remove = auth
        .handle(
            post(&session, &format!("/passkeys/{credential}/remove"), &[]),
            &mut session,
        )
        .await;
    assert_eq!(remove.status, StatusCode::CONFLICT);

    let (auth, store, _, backend) = auth_with(config);
    let mut session = signed_in(&auth).await;
    let user = store
        .find_user_by_email("ada@example.com")
        .await
        .unwrap()
        .unwrap();
    backend.add_passkey(user.id.unwrap(), "Laptop");
    let delete = auth
        .handle(
            post(
                &session,
                "/account/delete",
                &[("current_password", PASSWORD)],
            ),
            &mut session,
        )
        .await;
    assert_eq!(delete.status, StatusCode::OK);
    assert!(backend.list_for(user.id.unwrap()).is_empty());
}
