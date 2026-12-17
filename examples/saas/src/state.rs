//! Application state shared by the HTTP routes and the tests.
//!
//! The state owns the four live stores of the proof app: tenant-scoped
//! projects, the durable job queue, the persistent cron scheduler and the
//! webhook delivery log/replay guard. It is deliberately explicit about the
//! persistence boundary: projects and endpoints are in memory, while the job
//! queue and scheduler cursor survive a restart in JSON files on disk.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use iron::Error;
use iron_jobs::{FileAdapter, Outcome, Queue};
use iron_schedule::{
    HookError, HookResult, LeaderLease, MissedRun, ScheduleError, ScheduledRun, Scheduler,
    TickReport, TimeZone,
};
use iron_tenancy::{MemoryTenantStore, TenantContext, TenantResolver, TenantStore};
use iron_webhooks::{
    verify_header, Delivery, DeliveryAttempt, DeliveryState, Endpoint, Error as WebhookError,
    Event, InMemoryDeliveryLog, ReplayGuard, RetryPolicy, Secret,
};
use serde::Serialize;
use serde_json::{json, Value};

use crate::jobs::{read_jsonl, ProvisionProjectJob, ScheduledCleanupJob};
use crate::policy::{Actor, Project};

/// Base domain for subdomain tenant resolution (`acme.saas.test`).
pub const BASE_DOMAIN: &str = "saas.test";
/// Replay/signature acceptance window for inbound webhooks, in milliseconds.
pub const WEBHOOK_WINDOW_MS: u64 = 300_000;
/// Default leader owner for the scheduler lease.
pub const DEFAULT_LEADER_OWNER: &str = "saas-worker-1";

/// The default tenants seeded at startup. The third is disabled on purpose.
pub const DEFAULT_TENANTS: [(&str, &str, bool); 3] = [
    ("acme", "Acme Inc", true),
    ("globex", "Globex Corp", true),
    ("closed", "Closed Co", false),
];

fn tenancy_error(error: iron_tenancy::Error) -> Error {
    Error::internal(format!("tenant configuration failed: {error}"))
}

fn schedule_error(error: ScheduleError) -> Error {
    Error::internal(format!("scheduler configuration failed: {error}"))
}

fn webhook_internal(error: WebhookError) -> Error {
    Error::internal(format!("webhook store failed: {error}"))
}

/// Add the proof app's default tenants to `store`.
pub fn seed_tenants(store: &dyn TenantStore) -> iron::Result<()> {
    for (id, name, active) in DEFAULT_TENANTS {
        let id = iron_tenancy::TenantId::new(id).map_err(tenancy_error)?;
        let tenant = iron_tenancy::Tenant::new(id, name)
            .map_err(tenancy_error)?
            .with_active(active);
        if !store.contains(tenant.id()).map_err(tenancy_error)? {
            store.insert(tenant).map_err(tenancy_error)?;
        }
    }
    Ok(())
}

/// One signed outgoing webhook event kept for inspection and replay tests.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SignedEvent {
    /// Event id (`evt_<n>`).
    pub event_id: String,
    /// Event topic (`project.created`, `project.updated`, `project.deleted`).
    pub topic: String,
    /// Exact UTF-8 request body that was signed.
    pub body: String,
    /// `t=<ms>,v1=<hex>` signature header.
    pub header: String,
    /// Signing timestamp in Unix milliseconds.
    pub created_at_ms: u64,
}

/// Result of an accepted inbound webhook.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AcceptedWebhook {
    /// Resolved tenant.
    pub tenant: String,
    /// Event id from the header and payload.
    pub event_id: String,
    /// Event topic from the payload.
    pub topic: String,
}

/// Why an inbound webhook was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReceiveError {
    /// The tenant has no registered endpoint, so there is no signing secret.
    NoEndpoint,
    /// Signature, header or timestamp failed verification (401).
    Invalid(String),
    /// The body was not a matching event object (400).
    BadPayload(String),
    /// The replay guard saw this event key already (409).
    Replay,
    /// The replay guard is full or unavailable (503).
    GuardUnavailable,
    /// An unexpected internal failure (500).
    Internal(String),
}

impl fmt::Display for ReceiveError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReceiveError::NoEndpoint => formatter.write_str("no webhook endpoint for this tenant"),
            ReceiveError::Invalid(message) => formatter.write_str(message),
            ReceiveError::BadPayload(message) => formatter.write_str(message),
            ReceiveError::Replay => formatter.write_str("webhook event was already received"),
            ReceiveError::GuardUnavailable => formatter.write_str("replay guard is unavailable"),
            ReceiveError::Internal(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for ReceiveError {}

/// Why a delivery attempt was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttemptError {
    /// No delivery with this id exists for the tenant's endpoint.
    UnknownDelivery,
    /// The delivery already reached a terminal state.
    Terminal,
    /// The attempt number or store rejected the update.
    Conflict(String),
    /// An unexpected internal failure.
    Internal(String),
}

impl fmt::Display for AttemptError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AttemptError::UnknownDelivery => formatter.write_str("delivery not found"),
            AttemptError::Terminal => formatter.write_str("delivery is already terminal"),
            AttemptError::Conflict(message) | AttemptError::Internal(message) => {
                formatter.write_str(message)
            }
        }
    }
}

impl std::error::Error for AttemptError {}

/// Summary of one performed job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JobOutcome {
    /// Queue the job ran on.
    pub queue: String,
    /// Whether the final attempt succeeded.
    pub success: bool,
    /// Number of attempts made.
    pub attempts: u32,
    /// Final error text, if any.
    pub error: Option<String>,
}

/// Result of draining the app's two job queues.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DrainReport {
    /// Jobs performed.
    pub performed: usize,
    /// Jobs that succeeded.
    pub succeeded: usize,
    /// Jobs that failed or were discarded.
    pub failed: usize,
    /// One entry per performed job, in the order they ran.
    pub outcomes: Vec<JobOutcome>,
}

struct Inner {
    projects: BTreeMap<(String, i64), Project>,
    next_project_id: i64,
    endpoints: BTreeMap<String, Endpoint>,
    latest_events: BTreeMap<String, SignedEvent>,
    next_event_id: u64,
}

impl Inner {
    fn new() -> Inner {
        Inner {
            projects: BTreeMap::new(),
            next_project_id: 1,
            endpoints: BTreeMap::new(),
            latest_events: BTreeMap::new(),
            next_event_id: 1,
        }
    }
}

/// Everything the proof app's routes need.
pub struct SaasState {
    data_dir: PathBuf,
    tenants: MemoryTenantStore,
    resolver: TenantResolver,
    queue: Queue,
    scheduler: Mutex<Scheduler>,
    deliveries: InMemoryDeliveryLog,
    retry_policy: RetryPolicy,
    replay_guard: ReplayGuard,
    clock_ms: AtomicU64,
    internal_token: String,
    job_log: PathBuf,
    schedule_log: PathBuf,
    inner: Mutex<Inner>,
}

impl SaasState {
    /// Open state in `data_dir`, sharing `tenants` and `resolver` with the
    /// surrounding iron application.
    pub fn new(
        data_dir: impl Into<PathBuf>,
        tenants: MemoryTenantStore,
        resolver: TenantResolver,
    ) -> iron::Result<Arc<SaasState>> {
        let data_dir = data_dir.into();
        fs::create_dir_all(&data_dir)
            .map_err(|error| Error::internal(format!("create data dir: {error}")))?;
        let job_log = data_dir.join("job-runs.jsonl");
        let schedule_log = data_dir.join("schedule-runs.jsonl");

        let adapter = FileAdapter::open(data_dir.join("jobs.json"))?;
        adapter.register::<ProvisionProjectJob>();
        adapter.register::<ScheduledCleanupJob>();
        let queue = Queue::new(adapter);

        let lease = LeaderLease::open(data_dir.join("leader.json"), "saas-scheduler")
            .map_err(schedule_error)?;
        let leader_owner = std::env::var("SAAS_LEADER_OWNER")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_LEADER_OWNER.to_string());
        let mut scheduler = Scheduler::open(data_dir.join("schedule.json"))
            .map_err(schedule_error)?
            .with_leader(lease, leader_owner, 60)
            .map_err(schedule_error)?;

        let active_tenants: Vec<String> = tenants
            .list()
            .map_err(tenancy_error)?
            .into_iter()
            .filter(|tenant| tenant.is_active())
            .map(|tenant| tenant.id().as_str().to_string())
            .collect();
        for tenant in &active_tenants {
            // Daily cleanup uses RunOnce: two missed days become one queued
            // cleanup with the older occurrence listed in `coalesced`.
            let cleanup_name = format!("cleanup:{tenant}");
            let cleanup_queue = queue.clone();
            let cleanup_log = schedule_log.clone();
            let cleanup_job_name = cleanup_name.clone();
            let cleanup_tenant = tenant.clone();
            scheduler
                .add_job(
                    cleanup_name,
                    "0 2 * * *",
                    TimeZone::utc(),
                    MissedRun::RunOnce,
                    move |run: ScheduledRun| -> HookResult {
                        let job = ScheduledCleanupJob {
                            job: cleanup_job_name.clone(),
                            tenant: cleanup_tenant.clone(),
                            scheduled_for: run.scheduled_for,
                            ran_at: run.ran_at,
                            coalesced: run.coalesced,
                            log_path: cleanup_log.display().to_string(),
                        };
                        cleanup_queue
                            .enqueue_serialized(job)
                            .map_err(|error| Box::new(error) as HookError)
                    },
                )
                .map_err(schedule_error)?;

            // Hourly audit uses Skip: a late tick reports the missed hours as
            // skipped and queues nothing unless an occurrence is exactly now.
            let audit_name = format!("audit:{tenant}");
            let audit_queue = queue.clone();
            let audit_log = schedule_log.clone();
            let audit_job_name = audit_name.clone();
            let audit_tenant = tenant.clone();
            scheduler
                .add_job(
                    audit_name,
                    "0 * * * *",
                    TimeZone::utc(),
                    MissedRun::Skip,
                    move |run: ScheduledRun| -> HookResult {
                        let job = ScheduledCleanupJob {
                            job: audit_job_name.clone(),
                            tenant: audit_tenant.clone(),
                            scheduled_for: run.scheduled_for,
                            ran_at: run.ran_at,
                            coalesced: run.coalesced,
                            log_path: audit_log.display().to_string(),
                        };
                        audit_queue
                            .enqueue_serialized(job)
                            .map_err(|error| Box::new(error) as HookError)
                    },
                )
                .map_err(schedule_error)?;
        }

        let retry_policy = RetryPolicy::new(3, 1_000, 60_000).map_err(webhook_internal)?;
        let replay_guard = ReplayGuard::new(WEBHOOK_WINDOW_MS, 10_000).map_err(webhook_internal)?;
        let deliveries = InMemoryDeliveryLog::new(1_000).map_err(webhook_internal)?;
        // Never ship a fixed default token: an unset variable gets a random
        // per-process token that the server prints at startup.
        let internal_token = std::env::var("SAAS_INTERNAL_TOKEN")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| format!("saas-{}", uuid::Uuid::new_v4().simple()));

        Ok(Arc::new(SaasState {
            data_dir,
            tenants,
            resolver,
            queue,
            scheduler: Mutex::new(scheduler),
            deliveries,
            retry_policy,
            replay_guard,
            clock_ms: AtomicU64::new(iron_webhooks::now_ms()),
            internal_token,
            job_log,
            schedule_log,
            inner: Mutex::new(Inner::new()),
        }))
    }

    fn lock_inner(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn lock_scheduler(&self) -> MutexGuard<'_, Scheduler> {
        self.scheduler
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The data directory holding the queue, scheduler and logs.
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// The shared tenant store (the same one the iron host uses).
    pub fn tenants(&self) -> &MemoryTenantStore {
        &self.tenants
    }

    /// The shared tenant resolver.
    pub fn resolver(&self) -> &TenantResolver {
        &self.resolver
    }

    /// The token required by the `/internal/*` routes.
    pub fn internal_token(&self) -> &str {
        &self.internal_token
    }

    /// Resolve a tenant fail-closed from request headers and path.
    pub fn resolve_tenant(
        &self,
        headers: &axum::http::HeaderMap,
        path: &str,
    ) -> Result<TenantContext, iron_tenancy::Error> {
        let host = headers
            .get(axum::http::header::HOST)
            .and_then(|value| value.to_str().ok());
        TenantContext::resolve(&self.tenants, &self.resolver, host, path)
    }

    /// Current webhook/signing clock in Unix milliseconds.
    pub fn now_ms(&self) -> u64 {
        self.clock_ms.load(Ordering::SeqCst)
    }

    /// Set the deterministic clock used for signing, verification and
    /// delivery-attempt defaults. Tests use this; production starts at the
    /// system clock.
    pub fn set_clock_ms(&self, now_ms: u64) {
        self.clock_ms.store(now_ms, Ordering::SeqCst);
    }

    // ----- projects -------------------------------------------------------

    /// Create and store a project in the actor's tenant.
    pub fn insert_project(&self, actor: &Actor, name: &str) -> Project {
        let mut inner = self.lock_inner();
        let id = inner.next_project_id;
        inner.next_project_id += 1;
        let project = Project {
            id,
            tenant: actor.tenant.clone(),
            name: name.to_string(),
            owner: actor.id.clone(),
            status: "provisioning".to_string(),
        };
        inner
            .projects
            .insert((actor.tenant.clone(), id), project.clone());
        project
    }

    /// List one tenant's projects in id order.
    pub fn list_projects(&self, tenant: &str) -> Vec<Project> {
        self.lock_inner()
            .projects
            .iter()
            .filter(|((row_tenant, _), _)| row_tenant == tenant)
            .map(|(_, project)| project.clone())
            .collect()
    }

    /// Find a project scoped to `tenant`.
    pub fn get_project(&self, tenant: &str, id: i64) -> Option<Project> {
        self.lock_inner()
            .projects
            .get(&(tenant.to_string(), id))
            .cloned()
    }

    /// Rename a tenant-scoped project.
    pub fn rename_project(&self, tenant: &str, id: i64, name: &str) -> Option<Project> {
        let mut inner = self.lock_inner();
        let project = inner.projects.get_mut(&(tenant.to_string(), id))?;
        project.name = name.to_string();
        Some(project.clone())
    }

    /// Remove a tenant-scoped project and return the removed row.
    pub fn delete_project(&self, tenant: &str, id: i64) -> Option<Project> {
        self.lock_inner().projects.remove(&(tenant.to_string(), id))
    }

    /// Enqueue the durable provisioning job for `project`.
    pub fn enqueue_provision(&self, project: &Project) -> iron::Result<()> {
        self.queue.enqueue_serialized(ProvisionProjectJob {
            tenant: project.tenant.clone(),
            project_id: project.id,
            name: project.name.clone(),
            log_path: self.job_log.display().to_string(),
        })
    }

    /// Number of waiting jobs on `queue`.
    pub fn queue_len(&self, queue: &str) -> usize {
        self.queue.len(queue)
    }

    /// Perform every waiting job on the app's queues (`default`, then
    /// `maintenance`) and summarize the outcomes.
    pub async fn drain_jobs(&self) -> DrainReport {
        let mut outcomes = Vec::new();
        for queue in ["default", "maintenance"] {
            for outcome in self.queue.perform_all(queue).await {
                outcomes.push(summarize_outcome(&outcome));
            }
        }
        let succeeded = outcomes.iter().filter(|outcome| outcome.success).count();
        DrainReport {
            performed: outcomes.len(),
            succeeded,
            failed: outcomes.len() - succeeded,
            outcomes,
        }
    }

    /// Read the JSON-lines log written by performed jobs.
    pub fn job_runs(&self) -> iron::Result<Vec<Value>> {
        read_jsonl(&self.job_log)
    }

    /// Read the JSON-lines log written by scheduled maintenance jobs.
    pub fn schedule_runs(&self) -> iron::Result<Vec<Value>> {
        read_jsonl(&self.schedule_log)
    }

    // ----- schedule -------------------------------------------------------

    /// Run one deterministic scheduler tick at `now` epoch seconds.
    pub fn tick_schedules(&self, now: i64) -> iron::Result<TickReport> {
        self.lock_scheduler()
            .tick(now)
            .map_err(|error| Error::internal(format!("schedule tick failed: {error}")))
    }

    // ----- webhooks -------------------------------------------------------

    /// Register or replace the tenant's single webhook endpoint.
    ///
    /// The endpoint id is derived from the tenant (`ep_<tenant>`), so one
    /// tenant's delivery log entries can never be attributed to another.
    pub fn register_endpoint(
        &self,
        tenant: &str,
        url: &str,
        secret: &str,
    ) -> Result<Endpoint, WebhookError> {
        let secret = Secret::new(secret)?;
        let endpoint = Endpoint::new(format!("ep_{tenant}"), url, secret)?;
        self.lock_inner()
            .endpoints
            .insert(tenant.to_string(), endpoint.clone());
        Ok(endpoint)
    }

    /// The tenant's registered endpoint, if any.
    pub fn endpoint_for(&self, tenant: &str) -> Option<Endpoint> {
        self.lock_inner().endpoints.get(tenant).cloned()
    }

    /// Sign `data` as a tenant event, record a delivery and remember the
    /// signed body for inspection. Returns `None` when the tenant has no
    /// endpoint: there is nobody to deliver to.
    pub fn emit_event(
        &self,
        tenant: &str,
        topic: &str,
        data: &Value,
    ) -> iron::Result<Option<SignedEvent>> {
        let (event_id, endpoint) = {
            let mut inner = self.lock_inner();
            let Some(endpoint) = inner.endpoints.get(tenant).cloned() else {
                return Ok(None);
            };
            let seq = inner.next_event_id;
            inner.next_event_id += 1;
            (format!("evt_{seq}"), endpoint)
        };
        let now_ms = self.now_ms();
        let payload = json!({
            "id": event_id,
            "topic": topic,
            "tenant": tenant,
            "data": data,
        });
        let body = serde_json::to_string(&payload)
            .map_err(|error| Error::internal(format!("encode webhook event: {error}")))?;
        let event = Event::new(&event_id, topic, body.as_bytes().to_vec(), now_ms)
            .map_err(webhook_internal)?;
        let header = event.signature_header(&endpoint);
        self.deliveries
            .enqueue(&event, &endpoint, now_ms)
            .map_err(webhook_internal)?;
        let signed = SignedEvent {
            event_id,
            topic: topic.to_string(),
            body,
            header,
            created_at_ms: now_ms,
        };
        self.lock_inner()
            .latest_events
            .insert(tenant.to_string(), signed.clone());
        Ok(Some(signed))
    }

    /// The latest signed event emitted for `tenant`.
    pub fn latest_event(&self, tenant: &str) -> Option<SignedEvent> {
        self.lock_inner().latest_events.get(tenant).cloned()
    }

    /// List deliveries for `tenant`'s endpoint only.
    pub fn deliveries_for(&self, tenant: &str) -> Vec<Delivery> {
        let endpoint_id = self
            .lock_inner()
            .endpoints
            .get(tenant)
            .map(|endpoint| endpoint.id().to_string());
        let Some(endpoint_id) = endpoint_id else {
            return Vec::new();
        };
        self.deliveries
            .list()
            .into_iter()
            .filter(|delivery| delivery.endpoint_id == endpoint_id)
            .collect()
    }

    /// Verify and accept one inbound webhook for `tenant`.
    ///
    /// The order is deliberate: signature and timestamp first, then payload
    /// shape and tenant match, then the replay guard. A failed signature never
    /// burns a replay key.
    pub fn receive_webhook(
        &self,
        tenant: &str,
        event_id: &str,
        signature: &str,
        body: &[u8],
    ) -> Result<AcceptedWebhook, ReceiveError> {
        if event_id.trim().is_empty() {
            return Err(ReceiveError::BadPayload(
                "x-webhook-event-id is required".to_string(),
            ));
        }
        let endpoint = self
            .lock_inner()
            .endpoints
            .get(tenant)
            .cloned()
            .ok_or(ReceiveError::NoEndpoint)?;
        let now_ms = self.now_ms();
        verify_header(
            endpoint.secret(),
            signature,
            body,
            now_ms,
            WEBHOOK_WINDOW_MS,
        )
        .map_err(|error| match error {
            WebhookError::InvalidSignature
            | WebhookError::InvalidHeader
            | WebhookError::TimestampOutOfWindow { .. } => ReceiveError::Invalid(error.to_string()),
            other => ReceiveError::Internal(format!("signature check failed: {other}")),
        })?;

        let payload: Value = serde_json::from_slice(body)
            .map_err(|_| ReceiveError::BadPayload("body is not valid JSON".to_string()))?;
        let object = payload
            .as_object()
            .ok_or_else(|| ReceiveError::BadPayload("body must be a JSON object".to_string()))?;
        let payload_id = object.get("id").and_then(Value::as_str).ok_or_else(|| {
            ReceiveError::BadPayload("event body is missing string `id`".to_string())
        })?;
        if payload_id != event_id {
            return Err(ReceiveError::BadPayload(
                "event body id does not match x-webhook-event-id".to_string(),
            ));
        }
        let topic = object
            .get("topic")
            .and_then(Value::as_str)
            .filter(|topic| !topic.trim().is_empty())
            .ok_or_else(|| {
                ReceiveError::BadPayload("event body is missing string `topic`".to_string())
            })?;
        if let Some(body_tenant) = object.get("tenant").and_then(Value::as_str) {
            if body_tenant != tenant {
                return Err(ReceiveError::BadPayload(
                    "event body tenant does not match the request tenant".to_string(),
                ));
            }
        }

        let key = format!("{tenant}:{event_id}");
        self.replay_guard
            .check_and_record(&key, now_ms)
            .map_err(|error| match error {
                WebhookError::Replay => ReceiveError::Replay,
                WebhookError::ReplayCapacity | WebhookError::EmptyReplayKey => {
                    ReceiveError::GuardUnavailable
                }
                other => ReceiveError::Internal(format!("replay guard failed: {other}")),
            })?;

        Ok(AcceptedWebhook {
            tenant: tenant.to_string(),
            event_id: event_id.to_string(),
            topic: topic.to_string(),
        })
    }

    /// Record one delivery attempt for `tenant`'s endpoint and apply the
    /// retry policy. A 2xx status marks the delivery delivered; a failure
    /// schedules the next attempt or dead-letters it.
    pub fn attempt_delivery(
        &self,
        tenant: &str,
        delivery_id: &str,
        status: u16,
        now_ms: u64,
    ) -> Result<Delivery, AttemptError> {
        let endpoint_id = self
            .lock_inner()
            .endpoints
            .get(tenant)
            .map(|endpoint| endpoint.id().to_string())
            .ok_or(AttemptError::UnknownDelivery)?;
        let delivery = self
            .deliveries
            .get(delivery_id)
            .ok_or(AttemptError::UnknownDelivery)?;
        if delivery.endpoint_id != endpoint_id {
            return Err(AttemptError::UnknownDelivery);
        }
        if delivery.state.is_terminal() {
            return Err(AttemptError::Terminal);
        }
        self.deliveries
            .mark_in_flight(delivery_id)
            .map_err(|error| match error {
                WebhookError::UnknownDelivery => AttemptError::UnknownDelivery,
                WebhookError::NotReplayable => AttemptError::Terminal,
                other => AttemptError::Conflict(other.to_string()),
            })?;
        let attempt_number = delivery.attempts.len() as u32 + 1;
        let attempt = DeliveryAttempt::new(attempt_number, now_ms, Some(status), None);
        self.deliveries
            .record_attempt(delivery_id, attempt, &self.retry_policy)
            .map_err(|error| match error {
                WebhookError::UnknownDelivery => AttemptError::UnknownDelivery,
                WebhookError::NotReplayable => AttemptError::Terminal,
                WebhookError::OutOfOrderAttempt => AttemptError::Conflict(error.to_string()),
                other => AttemptError::Internal(other.to_string()),
            })
    }

    /// Retry policy used for delivery attempts.
    pub fn retry_policy(&self) -> &RetryPolicy {
        &self.retry_policy
    }
}

fn summarize_outcome(outcome: &Outcome) -> JobOutcome {
    JobOutcome {
        queue: outcome.queue().to_string(),
        success: outcome.is_success(),
        attempts: outcome.attempts(),
        error: outcome.error().map(|error| error.message().to_string()),
    }
}

/// Convert a delivery to its JSON representation.
pub fn delivery_json(delivery: &Delivery) -> Value {
    let state = match delivery.state {
        DeliveryState::Queued => "queued",
        DeliveryState::InFlight => "in_flight",
        DeliveryState::Delivered => "delivered",
        DeliveryState::Failed => "failed",
        DeliveryState::DeadLetter => "dead_letter",
    };
    json!({
        "id": delivery.id,
        "event_id": delivery.event_id,
        "endpoint_id": delivery.endpoint_id,
        "state": state,
        "attempts": delivery.attempts.iter().map(|attempt| json!({
            "number": attempt.number,
            "at_ms": attempt.at_ms,
            "status": attempt.status,
            "error": attempt.error,
        })).collect::<Vec<_>>(),
        "next_attempt_at_ms": delivery.next_attempt_at_ms,
        "created_at_ms": delivery.created_at_ms,
        "replayed": delivery.replayed,
    })
}
