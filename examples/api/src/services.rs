//! Shared runtime services and helpers: token auth, throttle, search and
//! notification fan-out.
//!
//! The auth service, database and runtime services (inbox, mail transport,
//! rate limiter and cable server) are owned by each `Application`. The runtime
//! is keyed by the application's session store, so two apps in one process do
//! not share inboxes, mail, broadcasts or throttle budgets.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use iron::prelude::*;
use iron_cable::{Bus, BusMessage, Server};
use iron_cache::MemoryStore as CacheStore;
use iron_mail::{Mail, MemoryTransport};
use iron_notifications::{
    CableRealtime, MailChannel, MemoryStore as InboxStore, Notification, Notifier,
};
use iron_search::{Document, MemorySearch, SearchAdapter};
use iron_throttle::{Limit, Throttle};
use serde_json::{json, Value};

use crate::models::ApiDocument;

/// The sender address on notification mail.
pub const FROM_ADDRESS: &str = "no-reply@api.iron.test";

/// Maximum document creations per token per minute on `POST /documents`.
pub const WRITE_LIMIT_PER_MINUTE: u32 = 2;

/// The maximum title length accepted by the API.
pub const MAX_TITLE_CHARS: usize = 160;

/// The maximum body length accepted by the API, in characters.
pub const MAX_BODY_CHARS: usize = 100_000;

/// The authenticated request identity resolved from a bearer token.
#[derive(Debug, Clone)]
pub struct Identity {
    /// The auth user id.
    pub user_id: i64,
    /// The normalized account email, also used as the inbox recipient key.
    pub email: String,
    /// A non-secret fingerprint of the raw token, used in throttle keys.
    pub token_fingerprint: String,
}

/// The result of a notification fan-out for one document event.
#[derive(Debug, Clone)]
pub struct NotificationSummary {
    /// The notification id shared by every channel.
    pub id: String,
    /// True only when every requested channel succeeded.
    pub delivered: bool,
    /// The requested channels in delivery order.
    pub channels: Vec<String>,
    /// Failed channels and their messages, empty on success.
    pub failures: Vec<String>,
}

impl NotificationSummary {
    /// The JSON representation returned from `POST /documents`.
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "delivered": self.delivered,
            "channels": self.channels,
            "failures": self.failures,
        })
    }
}

/// The outcome of one throttle check.
#[derive(Debug, Clone)]
pub struct RateLimit {
    /// Whether the request may continue.
    pub allowed: bool,
    /// The configured limit for the window.
    pub limit: i64,
    /// Requests left after this check, never below zero.
    pub remaining: i64,
    /// Whole seconds until reset when refused.
    pub retry_after_seconds: Option<u64>,
}

impl RateLimit {
    /// Build the `429` response when the request was refused.
    pub fn denial_response(&self) -> Result<Option<Response>> {
        if self.allowed {
            return Ok(None);
        }
        let retry = self.retry_after_seconds.unwrap_or(1);
        let response = Response::json(&json!({
            "error": "too_many_requests",
            "message": "rate limit exceeded for this token and route",
            "limit": self.limit,
            "retry_after": retry,
        }))?
        .with_status(Status::TOO_MANY_REQUESTS)
        .with_header("retry-after", retry.to_string())
        .with_header("x-ratelimit-limit", self.limit.to_string())
        .with_header("x-ratelimit-remaining", "0");
        Ok(Some(response))
    }

    /// Add the limit headers to an allowed response.
    pub fn apply_headers(&self, response: Response) -> Response {
        response
            .with_header("x-ratelimit-limit", self.limit.to_string())
            .with_header("x-ratelimit-remaining", self.remaining.to_string())
    }
}

/// Proof services owned by one application.
pub struct Runtime {
    throttle: Throttle,
    inbox: InboxStore,
    mail: Arc<MemoryTransport>,
    bus: Arc<RecordingBus>,
    #[allow(dead_code)]
    server: Arc<Server>,
    notifier: Notifier,
}

impl Runtime {
    fn new() -> Runtime {
        let inbox = InboxStore::new();
        let mail = Arc::new(MemoryTransport::new());
        let bus = Arc::new(RecordingBus::default());
        let bus_dyn: Arc<dyn Bus> = bus.clone();
        let server = Arc::new(Server::new().with_bus(bus_dyn));
        let notifier = Notifier::new(inbox.clone())
            .with_mail(MailChannel::new(mail.clone(), FROM_ADDRESS))
            .with_realtime(CableRealtime::new(server.clone()));
        Runtime {
            throttle: Throttle::new(CacheStore::new()),
            inbox,
            mail,
            bus,
            server,
            notifier,
        }
    }

    /// The rate limiter.
    pub fn throttle(&self) -> &Throttle {
        &self.throttle
    }

    /// The in-app notification store.
    pub fn inbox(&self) -> &InboxStore {
        &self.inbox
    }

    /// The notifier configured with in-app, mail and realtime channels.
    pub fn notifier(&self) -> &Notifier {
        &self.notifier
    }

    /// A snapshot of every message captured by the memory mail transport.
    pub fn mail_deliveries(&self) -> Vec<Mail> {
        self.mail.deliveries()
    }

    /// A snapshot of every broadcast published to the cable bus.
    pub fn cable_messages(&self) -> Vec<BusMessage> {
        self.bus.messages()
    }
}

struct RuntimeEntry {
    sessions: Weak<iron::session::SessionStore>,
    runtime: Arc<Runtime>,
}

type RuntimeRegistry = Mutex<HashMap<usize, RuntimeEntry>>;

fn registry() -> &'static RuntimeRegistry {
    static RUNTIMES: OnceLock<RuntimeRegistry> = OnceLock::new();
    RUNTIMES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn runtime_for_sessions(sessions: &Arc<iron::session::SessionStore>) -> Arc<Runtime> {
    let key = Arc::as_ptr(sessions) as usize;
    let mut map = registry()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    map.retain(|_, entry| entry.sessions.strong_count() > 0);
    if let Some(entry) = map.get(&key) {
        return Arc::clone(&entry.runtime);
    }
    let runtime = Arc::new(Runtime::new());
    map.insert(
        key,
        RuntimeEntry {
            sessions: Arc::downgrade(sessions),
            runtime: Arc::clone(&runtime),
        },
    );
    runtime
}

/// Register and return the runtime owned by `app`.
pub fn register_runtime(app: &Application) -> Arc<Runtime> {
    runtime_for_sessions(app.sessions())
}

/// The runtime owned by `app`.
pub fn runtime_for(app: &Application) -> Arc<Runtime> {
    register_runtime(app)
}

pub(crate) fn runtime_for_context(ctx: &Context) -> Arc<Runtime> {
    runtime_for_sessions(&ctx.state().sessions)
}

/// A bus that records every broadcast, so the cable path is observable in tests
/// and by an application health check. A deployment replaces it with `FileBus`
/// or a broker implementing `iron_cable::Bus`.
#[derive(Debug, Default)]
struct RecordingBus {
    records: Mutex<Vec<BusMessage>>,
}

impl RecordingBus {
    fn messages(&self) -> Vec<BusMessage> {
        self.records
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

impl Bus for RecordingBus {
    fn publish(&self, stream: &str, message: &Value) -> iron_cable::Result<()> {
        self.records
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(BusMessage {
                stream: stream.to_string(),
                message: message.clone(),
            });
        Ok(())
    }

    fn poll(&self, cursor: u64) -> iron_cable::Result<(u64, Vec<BusMessage>)> {
        let records = self
            .records
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let next = records.len() as u64;
        let start = usize::try_from(cursor)
            .unwrap_or(usize::MAX)
            .min(records.len());
        Ok((next, records[start..].to_vec()))
    }

    fn end(&self) -> iron_cable::Result<u64> {
        Ok(self
            .records
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len() as u64)
    }
}

/// Convert an auth failure into an iron error while preserving its status.
pub fn auth_error(error: iron::auth::AuthError) -> Error {
    match error.status() {
        Status::UNAUTHORIZED => Error::unauthorized(error.message()),
        Status::FORBIDDEN => Error::forbidden(error.message()),
        Status::NOT_FOUND => Error::not_found(error.message()),
        Status::UNPROCESSABLE_ENTITY => Error::unprocessable(error.message()),
        _ => Error::internal(error.message()),
    }
}

/// Authenticate a request with a scoped bearer token.
///
/// `iron::auth::bearer_token` parses the header. The token is looked up through
/// the real `iron-auth-core` service: first for a valid, unexpired, unrevoked
/// token (`401` when not), then for the exact required scope (`403` when the
/// token is valid but lacks it).
pub async fn authenticate(ctx: &Context, scope: &str) -> Result<Identity> {
    let auth = ctx
        .auth()
        .ok_or_else(|| Error::internal("authentication is not installed"))?;
    let raw = iron::auth::bearer_token(ctx.headers())
        .ok_or_else(|| Error::unauthorized("a bearer token is required"))?
        .to_string();
    let user = auth
        .authenticate_api_token(&raw)
        .await
        .map_err(auth_error)?
        .ok_or_else(|| Error::unauthorized("the bearer token is invalid, expired or revoked"))?;
    let scoped = auth
        .authenticate_api_token_with_scope(&raw, scope)
        .await
        .map_err(auth_error)?;
    if scoped.is_none() {
        return Err(Error::forbidden(format!(
            "the bearer token lacks the required scope `{scope}`"
        )));
    }
    Ok(Identity {
        user_id: user.id,
        email: user.email,
        token_fingerprint: token_fingerprint(&raw),
    })
}

/// A stable non-secret fingerprint of a raw token for in-memory keys. The raw
/// value is never stored in the limiter or emitted in responses or traces.
pub fn token_fingerprint(raw: &str) -> String {
    let mut hasher = DefaultHasher::new();
    raw.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// Check the per-token, per-route write limit.
pub async fn check_write_limit(
    ctx: &Context,
    identity: &Identity,
    route: &str,
) -> Result<RateLimit> {
    let key = format!(
        "api:{route}:{}:{}",
        identity.user_id, identity.token_fingerprint
    );
    let verdict = runtime_for_context(ctx)
        .throttle()
        .attempt(&key, Limit::per_minute(WRITE_LIMIT_PER_MINUTE))
        .await
        .map_err(|error| Error::internal(format!("the rate-limit store failed: {error}")))?;
    Ok(RateLimit {
        allowed: verdict.allowed(),
        limit: verdict.limit(),
        remaining: verdict.remaining(),
        retry_after_seconds: verdict.retry_after_seconds(),
    })
}

/// The search document id for one row.
pub fn search_document_id(id: i64) -> String {
    format!("document-{id}")
}

fn search_error(error: iron_search::Error) -> Error {
    Error::internal(format!("the search index failed: {error}"))
}

/// Add one document to a `MemorySearch` index.
pub fn index_document(search: &MemorySearch, doc: &ApiDocument) -> Result<()> {
    let id = doc
        .id
        .ok_or_else(|| Error::internal("cannot index an unsaved document"))?;
    let indexed = Document::new(search_document_id(id))
        .map_err(search_error)?
        .with_field("title", doc.title.clone())
        .map_err(search_error)?
        .with_field("body", doc.body.clone())
        .map_err(search_error)?
        .with_field("owner_id", doc.owner_id)
        .map_err(search_error)?
        .with_field("visibility", doc.visibility.clone())
        .map_err(search_error)?;
    search.index(indexed).map_err(search_error)
}

/// Replace an existing document's search entry after an update.
pub fn reindex_document(search: &MemorySearch, doc: &ApiDocument) -> Result<()> {
    let id = doc
        .id
        .ok_or_else(|| Error::internal("cannot reindex an unsaved document"))?;
    let _ = search.remove(&search_document_id(id));
    index_document(search, doc)
}

/// Remove a document from the search index, ignoring a missing entry.
pub fn remove_search_document(search: &MemorySearch, id: i64) {
    let _ = search.remove(&search_document_id(id));
}

/// Deliver a `document.created` notification to all three channels.
pub async fn deliver_document_created(
    ctx: &Context,
    identity: &Identity,
    doc: &ApiDocument,
) -> Result<NotificationSummary> {
    let id = doc.id.unwrap_or_default();
    let notification = Notification::new(
        identity.email.clone(),
        "document.created",
        format!("Document created: {}", doc.title),
        format!(
            "Document #{} ({}) was created with {} visibility.",
            id, doc.title, doc.visibility
        ),
    )
    .to_email(identity.email.clone())
    .with_data(json!({
        "document_id": id,
        "visibility": doc.visibility,
    }))
    .in_app()
    .via_mail()
    .via_realtime();
    let report = runtime_for_context(ctx)
        .notifier()
        .notify(notification)
        .await?;
    let failures = report
        .failures()
        .map(|(channel, message)| format!("{channel}: {message}"))
        .collect();
    Ok(NotificationSummary {
        id: report.notification_id().to_string(),
        delivered: report.is_success(),
        channels: report
            .deliveries()
            .iter()
            .map(|delivery| delivery.channel().to_string())
            .collect(),
        failures,
    })
}
