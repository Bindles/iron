//! The session routes: ownership, masking, revoke-one and revoke-others.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use iron_auth_core::{
    async_trait, Auth, AuthConfig, Body, CookieConfig, MemorySession, MemoryStore, Reply,
    RequestData, Session, SessionDirectory, SessionError, SessionSummary,
};

const PASSWORD: &str = "correct horse battery staple";

#[derive(Default)]
struct FakeDirectory {
    rows: Mutex<Vec<(i64, SessionSummary)>>,
}

impl FakeDirectory {
    fn add(&self, user_id: i64, id: &str, last_seen: &str) {
        self.rows.lock().unwrap().push((
            user_id,
            SessionSummary {
                id: id.to_string(),
                ip: Some("203.0.113.9".to_string()),
                user_agent: Some("Test browser".to_string()),
                signed_in_at: "2026-12-14 10:00:00".to_string(),
                last_seen: last_seen.to_string(),
                current: false,
            },
        ));
    }

    fn ids(&self, user_id: i64) -> Vec<String> {
        let mut ids: Vec<String> = self
            .rows
            .lock()
            .unwrap()
            .iter()
            .filter(|(owner, _)| *owner == user_id)
            .map(|(_, summary)| summary.id.clone())
            .collect();
        ids.sort();
        ids
    }
}

#[async_trait]
impl SessionDirectory for FakeDirectory {
    async fn list(&self, user_id: i64) -> Result<Vec<SessionSummary>, SessionError> {
        Ok(self
            .rows
            .lock()
            .unwrap()
            .iter()
            .filter(|(owner, _)| *owner == user_id)
            .map(|(_, summary)| summary.clone())
            .collect())
    }

    async fn revoke(&self, user_id: i64, id: &str) -> Result<bool, SessionError> {
        let mut rows = self.rows.lock().unwrap();
        let before = rows.len();
        rows.retain(|(owner, summary)| !(*owner == user_id && summary.id == id));
        Ok(rows.len() != before)
    }
}

fn service(directory: Option<Arc<FakeDirectory>>) -> Auth {
    let auth = Auth::new(
        Arc::new(MemoryStore::new()),
        AuthConfig::default(),
        CookieConfig::default(),
    )
    .unwrap();
    match directory {
        Some(directory) => auth.with_session_directory(directory),
        None => auth,
    }
}

async fn signed_in(auth: &Auth, id: &str) -> MemorySession {
    let mut session = MemorySession::with_id(id);
    auth.register("ada@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    auth.sign_in(
        "ada@example.com",
        PASSWORD,
        false,
        Some("203.0.113.9"),
        &mut session,
    )
    .await
    .unwrap();
    session
}

fn json(reply: &Reply) -> serde_json::Value {
    match &reply.body {
        Body::Json(value) => value.clone(),
        _ => panic!("expected a JSON body"),
    }
}

fn html(reply: &Reply) -> String {
    match &reply.body {
        Body::Html(body) => body.clone(),
        _ => panic!("expected an HTML body"),
    }
}

fn csrf(session: &MemorySession, mut request: RequestData) -> RequestData {
    request.csrf_submitted = Some(session.csrf_token().to_string());
    request
}

#[tokio::test]
async fn the_list_is_scoped_to_the_account_and_marks_the_current_row() {
    let directory = Arc::new(FakeDirectory::default());
    let auth = service(Some(directory.clone()));
    let mut session = signed_in(&auth, "current").await;
    directory.add(1, "current", "2026-12-14 10:05:00");
    directory.add(1, "other", "2026-12-14 09:00:00");
    directory.add(2, "someone-else", "2026-12-14 09:30:00");

    let mut request = RequestData::get("/sessions");
    request.wants_json = true;
    let reply = auth.handle(request, &mut session).await;
    assert_eq!(reply.status.as_u16(), 200);
    let value = json(&reply);
    let rows = value["sessions"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "never another account's row");
    assert_eq!(rows[0]["id"], "current", "newest activity first");
    assert_eq!(rows[0]["current"], true);
    assert_eq!(rows[1]["current"], false);
    assert_eq!(rows[0]["ip"], "203.0.113.0", "the address is masked");
    assert_eq!(rows[0]["user_agent"], "Test browser");
}

#[tokio::test]
async fn the_html_page_masks_the_address() {
    let directory = Arc::new(FakeDirectory::default());
    let auth = service(Some(directory.clone()));
    let mut session = signed_in(&auth, "current").await;
    directory.add(1, "current", "2026-12-14 10:05:00");

    let reply = auth
        .handle(RequestData::get("/sessions"), &mut session)
        .await;
    assert_eq!(reply.status.as_u16(), 200);
    let body = html(&reply);
    assert!(body.contains("Sessions"));
    assert!(body.contains("203.0.113.0"));
    assert!(
        !body.contains("203.0.113.9"),
        "the full address stays hidden"
    );
    assert!(body.contains("(this session)"));
}

#[tokio::test]
async fn revoke_one_is_owner_only() {
    let directory = Arc::new(FakeDirectory::default());
    let auth = service(Some(directory.clone()));
    let mut session = signed_in(&auth, "current").await;
    directory.add(1, "current", "2026-12-14 10:05:00");
    directory.add(1, "other", "2026-12-14 09:00:00");
    directory.add(2, "someone-else", "2026-12-14 09:30:00");

    let mut request = csrf(&session, RequestData::post("/sessions/other/revoke"));
    request.wants_json = true;
    let reply = auth.handle(request, &mut session).await;
    assert_eq!(reply.status.as_u16(), 200);
    assert_eq!(json(&reply)["revoked"].as_bool(), Some(true));
    assert_eq!(directory.ids(1), vec!["current".to_string()]);

    let mut request = csrf(&session, RequestData::post("/sessions/someone-else/revoke"));
    request.wants_json = true;
    let reply = auth.handle(request, &mut session).await;
    assert_eq!(
        reply.status.as_u16(),
        404,
        "another account's id is not found"
    );
    assert_eq!(directory.ids(2), vec!["someone-else".to_string()]);
}

#[tokio::test]
async fn revoke_others_keeps_the_current_session() {
    let directory = Arc::new(FakeDirectory::default());
    let auth = service(Some(directory.clone()));
    let mut session = signed_in(&auth, "current").await;
    directory.add(1, "current", "2026-12-14 10:05:00");
    directory.add(1, "other", "2026-12-14 09:00:00");
    directory.add(1, "third", "2026-12-14 08:00:00");

    let mut request = csrf(&session, RequestData::post("/sessions/revoke-others"));
    request.wants_json = true;
    let reply = auth.handle(request, &mut session).await;
    assert_eq!(reply.status.as_u16(), 200);
    assert_eq!(json(&reply)["revoked"], 2);
    assert_eq!(directory.ids(1), vec!["current".to_string()]);
}

#[tokio::test]
async fn revoke_others_needs_a_recent_sign_in() {
    let directory = Arc::new(FakeDirectory::default());
    // Disable the absolute timeout so the stale sign-in reaches the recent
    // check instead of failing current_user first.
    let auth = Auth::new(
        Arc::new(MemoryStore::new()),
        AuthConfig {
            timeout: Duration::ZERO,
            ..AuthConfig::default()
        },
        CookieConfig::default(),
    )
    .unwrap()
    .with_session_directory(directory.clone());
    let mut session = signed_in(&auth, "current").await;
    directory.add(1, "current", "2026-12-14 10:05:00");
    directory.add(1, "other", "2026-12-14 09:00:00");
    let mut envelope = iron_auth_core::read_session_envelope(&session)
        .await
        .unwrap();
    let user = envelope.get("user").unwrap().clone();
    let old = iron_auth_core::ScopeSession::new(
        user.user_id,
        user.session_version,
        user.csrf,
        946_684_800,
    )
    .unwrap();
    iron_auth_core::set_scope_session(&mut session, "user", old)
        .await
        .unwrap();

    let mut request = csrf(&session, RequestData::post("/sessions/revoke-others"));
    request.wants_json = true;
    let reply = auth.handle(request, &mut session).await;
    assert_eq!(reply.status.as_u16(), 403);
    assert_eq!(
        directory.ids(1),
        vec!["current".to_string(), "other".to_string()]
    );
}

#[tokio::test]
async fn a_signed_out_request_is_refused_and_no_directory_is_404() {
    let directory = Arc::new(FakeDirectory::default());
    let auth = service(Some(directory));
    let mut anonymous = MemorySession::with_id("anon");
    let mut request = RequestData::get("/sessions");
    request.wants_json = true;
    let reply = auth.handle(request, &mut anonymous).await;
    assert_eq!(reply.status.as_u16(), 401);

    let plain = service(None);
    let mut session = signed_in(&plain, "current").await;
    let reply = plain
        .handle(RequestData::get("/sessions"), &mut session)
        .await;
    assert_eq!(reply.status.as_u16(), 404, "no directory, no empty lie");
}
