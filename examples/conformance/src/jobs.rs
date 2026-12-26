//! Jobs and scheduler host adapter routes for fixture spec v7.
//!
//! The queue routes expose `iron_jobs::FileAdapter` records, retries,
//! discard, unknown-kind failures and file persistence across a reopen. The
//! scheduler routes expose `iron_schedule` cron occurrences, fixed and DST
//! zones, missed-run policies, persisted cursors, hook failures and the
//! leader lease. The scheduled queue hook uses `ScheduledJobHook` to enqueue
//! durable `scheduled` jobs on the same `FileAdapter` queue.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use iron_jobs::{
    Adapter, FileAdapter, Job, JobCodec, Outcome, Queue, ScheduledJob, ScheduledJobHook,
};
use iron_schedule::{
    HookError, HookResult, JobHook, JobState, LeaderLease, Leadership, MissedRun, RunOutcome,
    Schedule, ScheduledRun, Scheduler, TickReport, TimeZone, TransitionRule, WeekOfMonth,
};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::fixture::{
    check_allowed_fields, json_error, json_response, lock_fixture, parse_json_object, AppState,
};

type ApiError = (StatusCode, String);
type ApiResult<T> = Result<T, ApiError>;

static NEXT_JOBS_DIR: AtomicU64 = AtomicU64::new(1);

const QUEUE_NAME: &str = "default";

fn bad(message: impl Into<String>) -> ApiError {
    (StatusCode::BAD_REQUEST, message.into())
}

fn conflict(message: impl Into<String>) -> ApiError {
    (StatusCode::CONFLICT, message.into())
}

fn internal(message: impl Into<String>) -> ApiError {
    (StatusCode::INTERNAL_SERVER_ERROR, message.into())
}

fn required_string(object: &Map<String, Value>, name: &str) -> ApiResult<String> {
    match object.get(name) {
        Some(Value::String(text)) => Ok(text.clone()),
        Some(_) => Err(bad(format!("`{name}` must be a string"))),
        None => Err(bad(format!("`{name}` is required"))),
    }
}

fn required_non_negative_i64(object: &Map<String, Value>, name: &str) -> ApiResult<i64> {
    match object.get(name) {
        Some(value) => match value.as_i64() {
            Some(number) if number >= 0 => Ok(number),
            _ => Err(bad(format!("`{name}` must be a non-negative integer"))),
        },
        None => Err(bad(format!("`{name}` is required"))),
    }
}

fn bounded_u64(
    object: &Map<String, Value>,
    name: &str,
    min: u64,
    max: u64,
) -> ApiResult<Option<u64>> {
    match object.get(name) {
        None => Ok(None),
        Some(value) => match value.as_u64() {
            Some(number) if (min..=max).contains(&number) => Ok(Some(number)),
            _ => Err(bad(format!(
                "`{name}` must be an integer from {min} to {max}"
            ))),
        },
    }
}

fn valid_identifier(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 64
        && text.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'_' | b'-')
        })
}

fn parse_identifier(object: &Map<String, Value>, field: &str) -> ApiResult<String> {
    let text = required_string(object, field)?;
    if !valid_identifier(&text) {
        return Err(bad(format!(
            "`{field}` must be 1 to 64 lowercase letters, digits, `.`, `_` or `-`"
        )));
    }
    Ok(text)
}

// ---------------------------------------------------------------------------
// Queue jobs
// ---------------------------------------------------------------------------

struct EchoJob {
    payload: Value,
}

impl Job for EchoJob {
    fn perform(&mut self) -> iron::Result<()> {
        Ok(())
    }
}

impl JobCodec for EchoJob {
    fn kind() -> &'static str {
        "echo"
    }

    fn encode(&self) -> Value {
        self.payload.clone()
    }

    fn decode(payload: &Value) -> iron::Result<Self> {
        Ok(EchoJob {
            payload: payload.clone(),
        })
    }
}

#[derive(Clone)]
struct WorkJob {
    fail_times: u32,
    max_attempts: u32,
    discard: bool,
    message: String,
    calls: u32,
}

impl Job for WorkJob {
    fn perform(&mut self) -> iron::Result<()> {
        self.calls += 1;
        if self.calls <= self.fail_times {
            Err(iron::Error::internal(self.message.clone()))
        } else {
            Ok(())
        }
    }

    fn max_attempts(&self) -> u32 {
        self.max_attempts
    }

    fn discard_on(&self, _error: &iron::Error) -> bool {
        self.discard
    }
}

impl JobCodec for WorkJob {
    fn kind() -> &'static str {
        "work"
    }

    fn encode(&self) -> Value {
        json!({
            "fail_times": self.fail_times,
            "max_attempts": self.max_attempts,
            "discard": self.discard,
            "message": self.message,
        })
    }

    fn decode(payload: &Value) -> iron::Result<Self> {
        let fail_times = payload
            .get("fail_times")
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32;
        let max_attempts = payload
            .get("max_attempts")
            .and_then(Value::as_u64)
            .unwrap_or(1) as u32;
        let discard = payload
            .get("discard")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let message = payload
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("job failed")
            .to_string();
        Ok(WorkJob {
            fail_times,
            max_attempts,
            discard,
            message,
            calls: 0,
        })
    }
}

struct ScheduledRecordJob {
    payload: Value,
}

impl Job for ScheduledRecordJob {
    fn perform(&mut self) -> iron::Result<()> {
        Ok(())
    }
}

impl JobCodec for ScheduledRecordJob {
    fn kind() -> &'static str {
        "scheduled"
    }

    fn encode(&self) -> Value {
        self.payload.clone()
    }

    fn decode(payload: &Value) -> iron::Result<Self> {
        Ok(ScheduledRecordJob {
            payload: payload.clone(),
        })
    }
}

impl ScheduledJob for ScheduledRecordJob {
    fn from_scheduled_run(run: &ScheduledRun) -> Self {
        ScheduledRecordJob {
            payload: json!({
                "job": run.job,
                "schedule": run.schedule,
                "timezone": run.timezone,
                "scheduled_for": run.scheduled_for,
                "ran_at": run.ran_at,
                "coalesced": run.coalesced,
            }),
        }
    }
}

#[derive(Deserialize)]
struct StoredJob {
    id: u64,
    queue: String,
    kind: String,
    payload: Value,
    #[serde(default)]
    attempts: u32,
}

#[derive(Deserialize)]
struct StoredFile {
    version: u32,
    jobs: Vec<StoredJob>,
}

fn stored_job_json(job: &StoredJob) -> Value {
    json!({
        "id": job.id,
        "queue": job.queue,
        "kind": job.kind,
        "payload": job.payload,
        "attempts": job.attempts,
    })
}

fn read_stored_file(path: &Path) -> ApiResult<StoredFile> {
    match fs::read_to_string(path) {
        Ok(text) => {
            let file: StoredFile = serde_json::from_str(&text)
                .map_err(|error| internal(format!("job queue file is invalid: {error}")))?;
            if file.version != 1 {
                return Err(internal(format!(
                    "job queue file has unsupported version {}",
                    file.version
                )));
            }
            Ok(file)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(StoredFile {
            version: 1,
            jobs: Vec::new(),
        }),
        Err(error) => Err(internal(format!("could not read job queue file: {error}"))),
    }
}

fn outcome_json(outcome: &Outcome) -> Value {
    match outcome {
        Outcome::Succeeded { queue, attempts } => json!({
            "status": "succeeded",
            "queue": queue,
            "attempts": attempts,
            "error": null,
        }),
        Outcome::Failed {
            queue,
            attempts,
            error,
        } => json!({
            "status": "failed",
            "queue": queue,
            "attempts": attempts,
            "error": error.to_string(),
        }),
        Outcome::Discarded {
            queue,
            attempts,
            error,
        } => json!({
            "status": "discarded",
            "queue": queue,
            "attempts": attempts,
            "error": error.to_string(),
        }),
    }
}

fn validate_work_payload(payload: &Map<String, Value>) -> ApiResult<Value> {
    check_allowed_fields(
        payload,
        &["fail_times", "max_attempts", "discard", "message"],
    )?;
    let fail_times = bounded_u64(payload, "fail_times", 0, 1000)?.unwrap_or(0);
    let max_attempts = bounded_u64(payload, "max_attempts", 1, 1000)?.unwrap_or(1);
    let discard = match payload.get("discard") {
        None => false,
        Some(Value::Bool(value)) => *value,
        Some(_) => return Err(bad("`discard` must be a boolean")),
    };
    let message = match payload.get("message") {
        None => "job failed".to_string(),
        Some(Value::String(text)) if !text.is_empty() && text.len() <= 200 => text.clone(),
        Some(_) => {
            return Err(bad(
                "`message` must be a non-empty string of at most 200 bytes",
            ))
        }
    };
    Ok(json!({
        "fail_times": fail_times,
        "max_attempts": max_attempts,
        "discard": discard,
        "message": message,
    }))
}

// ---------------------------------------------------------------------------
// Scheduler adapter
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum HookKind {
    Queue,
    FailOnce,
}

impl HookKind {
    fn as_str(self) -> &'static str {
        match self {
            HookKind::Queue => "queue",
            HookKind::FailOnce => "fail_once",
        }
    }
}

#[derive(Clone)]
struct JobDef {
    name: String,
    cron: String,
    missed: MissedRun,
    timezone: TimeZone,
    hook: HookKind,
    remaining_failures: Arc<AtomicU64>,
}

impl JobDef {
    fn hook_json(&self) -> &'static str {
        self.hook.as_str()
    }
}

#[derive(Clone)]
struct LeaderConfig {
    owner: String,
    ttl_seconds: i64,
}

struct FailOnceHook {
    inner: ScheduledJobHook<ScheduledRecordJob>,
    remaining: Arc<AtomicU64>,
}

impl JobHook for FailOnceHook {
    fn run(&self, run: ScheduledRun) -> HookResult {
        loop {
            let current = self.remaining.load(Ordering::SeqCst);
            if current == 0 {
                break;
            }
            if self
                .remaining
                .compare_exchange(current, current - 1, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
            {
                let error: HookError = Box::new(std::io::Error::other("scheduler hook failed"));
                return Err(error);
            }
        }
        self.inner.run(run)
    }
}

fn build_hook(queue: &Queue, def: &JobDef) -> Arc<dyn JobHook> {
    let inner = ScheduledJobHook::<ScheduledRecordJob>::new(queue.clone());
    match def.hook {
        HookKind::Queue => Arc::new(inner),
        HookKind::FailOnce => Arc::new(FailOnceHook {
            inner,
            remaining: def.remaining_failures.clone(),
        }),
    }
}

fn open_queue(path: &Path) -> ApiResult<(Arc<FileAdapter>, Queue)> {
    let adapter = Arc::new(FileAdapter::open(path).map_err(|error| internal(error.to_string()))?);
    adapter.register::<EchoJob>();
    adapter.register::<WorkJob>();
    adapter.register::<ScheduledRecordJob>();
    let dyn_adapter: Arc<dyn Adapter> = adapter.clone();
    let queue = Queue::with_adapter(dyn_adapter);
    Ok((adapter, queue))
}

struct JobsInner {
    adapter: Arc<FileAdapter>,
    queue: Queue,
    scheduler: Scheduler,
    defs: BTreeMap<String, JobDef>,
    leader: Option<LeaderConfig>,
    held_lease: Option<iron_schedule::LeaseGuard>,
}

impl JobsInner {
    fn new(dir: &Path) -> ApiResult<Self> {
        let (adapter, queue) = open_queue(&dir.join("queue.json"))?;
        let scheduler = Scheduler::open(dir.join("schedule.json"))
            .map_err(|error| internal(error.to_string()))?;
        Ok(JobsInner {
            adapter,
            queue,
            scheduler,
            defs: BTreeMap::new(),
            leader: None,
            held_lease: None,
        })
    }
}

fn rebuild_scheduler(inner: &mut JobsInner, dir: &Path) -> ApiResult<()> {
    let queue = inner.queue.clone();
    let mut scheduler =
        Scheduler::open(dir.join("schedule.json")).map_err(|error| internal(error.to_string()))?;
    if let Some(leader) = &inner.leader {
        let lease = LeaderLease::open(dir.join("leader.json"), "scheduler")
            .map_err(|error| internal(error.to_string()))?;
        scheduler = scheduler
            .with_leader(lease, leader.owner.clone(), leader.ttl_seconds)
            .map_err(|error| internal(error.to_string()))?;
    }
    for def in inner.defs.values() {
        let hook = build_hook(&queue, def);
        scheduler
            .add_job_hook(
                def.name.clone(),
                def.cron.clone(),
                def.timezone.clone(),
                def.missed,
                hook,
            )
            .map_err(|error| internal(error.to_string()))?;
    }
    inner.scheduler = scheduler;
    Ok(())
}

fn rebuild_queue(inner: &mut JobsInner, dir: &Path) -> ApiResult<()> {
    let (adapter, queue) = open_queue(&dir.join("queue.json"))?;
    inner.adapter = adapter;
    inner.queue = queue;
    rebuild_scheduler(inner, dir)
}

/// Host-owned job queue, scheduler definitions, cursors and fixture lease.
pub(crate) struct JobsState {
    dir: PathBuf,
    inner: Mutex<JobsInner>,
    run_guard: tokio::sync::Mutex<()>,
}

impl JobsState {
    /// Create a fresh temporary directory, queue and scheduler state.
    pub fn new() -> Result<Self, String> {
        let counter = NEXT_JOBS_DIR.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "iron-conformance-jobs-{}-{counter}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).map_err(|error| {
            format!(
                "could not create the jobs fixture directory {}: {error}",
                dir.display()
            )
        })?;
        let inner = JobsInner::new(&dir).map_err(|(_, message)| {
            format!(
                "could not create the jobs fixture state in {}: {message}",
                dir.display()
            )
        })?;
        Ok(JobsState {
            dir,
            inner: Mutex::new(inner),
            run_guard: tokio::sync::Mutex::new(()),
        })
    }

    /// Delete all queue, schedule and lease files and start empty.
    pub fn clear(&self) -> Result<(), String> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for name in [
            "queue.json",
            "queue.json.tmp",
            "schedule.json",
            "leader.json",
        ] {
            let path = self.dir.join(name);
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(format!(
                        "could not remove the jobs fixture file {}: {error}",
                        path.display()
                    ))
                }
            }
        }
        // Remove any lease lock sidecar files left in the directory.
        if let Ok(entries) = fs::read_dir(&self.dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file() {
                    let _ = fs::remove_file(&path);
                }
            }
        }
        *guard = JobsInner::new(&self.dir).map_err(|(_, message)| message)?;
        Ok(())
    }

    fn lock(&self) -> MutexGuard<'_, JobsInner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn queue_path(&self) -> PathBuf {
        self.dir.join("queue.json")
    }
}

impl Drop for JobsState {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// The `/jobs/queue/*` and `/scheduler/*` adapter routes.
pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/jobs/queue", get(queue_list))
        .route("/jobs/queue/enqueue", post(queue_enqueue))
        .route("/jobs/queue/run", post(queue_run))
        .route("/jobs/queue/reopen", post(queue_reopen))
        .route("/scheduler/next", post(scheduler_next))
        .route(
            "/scheduler/jobs",
            get(scheduler_jobs_list).post(scheduler_job_add),
        )
        .route("/scheduler/tick", post(scheduler_tick))
        .route(
            "/scheduler/leader",
            axum::routing::put(scheduler_leader_put).delete(scheduler_leader_delete),
        )
        .route("/scheduler/lease/acquire", post(scheduler_lease_acquire))
        .route(
            "/scheduler/lease",
            axum::routing::delete(scheduler_lease_release),
        )
}

async fn queue_list(State(state): State<Arc<AppState>>) -> Response {
    let path = state.fixture.jobs.queue_path();
    match read_stored_file(&path) {
        Ok(file) => {
            let jobs: Vec<Value> = file.jobs.iter().map(stored_job_json).collect();
            json_response(StatusCode::OK, json!({ "jobs": jobs }))
        }
        Err((status, message)) => json_error(status, message),
    }
}

async fn queue_enqueue(State(state): State<Arc<AppState>>, body: Bytes) -> Response {
    let result = (|| {
        let object = parse_json_object(&body)?;
        check_allowed_fields(&object, &["kind", "payload"])?;
        let kind = parse_identifier(&object, "kind")?;
        if kind == "work" {
            let empty = Map::new();
            let map = match object.get("payload") {
                None => &empty,
                Some(Value::Object(map)) => map,
                Some(_) => return Err(bad("`payload` must be a JSON object")),
            };
            let payload = validate_work_payload(map)?;
            return enqueue_job(&state, &kind, payload);
        }
        let payload = match object.get("payload") {
            None => json!({}),
            Some(Value::Object(map)) => Value::Object(map.clone()),
            Some(_) => return Err(bad("`payload` must be a JSON object")),
        };
        enqueue_job(&state, &kind, payload)
    })();
    match result {
        Ok(value) => json_response(StatusCode::CREATED, value),
        Err((status, message)) => json_error(status, message),
    }
}

fn enqueue_job(state: &AppState, kind: &str, payload: Value) -> ApiResult<Value> {
    {
        let inner = state.fixture.jobs.lock();
        Adapter::enqueue_serialized(inner.adapter.as_ref(), QUEUE_NAME, kind, payload)
            .map_err(|error| internal(error.to_string()))?;
    }
    let file = read_stored_file(&state.fixture.jobs.queue_path())?;
    let queued = file
        .jobs
        .iter()
        .max_by_key(|job| job.id)
        .ok_or_else(|| internal("the enqueued job was not written to the queue file"))?;
    Ok(json!({ "job": stored_job_json(queued) }))
}

async fn queue_run(State(state): State<Arc<AppState>>, body: Bytes) -> Response {
    let limit = match (|| {
        let object = parse_json_object(&body)?;
        check_allowed_fields(&object, &["limit"])?;
        let limit = bounded_u64(&object, "limit", 1, 1000)?;
        Ok::<Option<u64>, ApiError>(limit)
    })() {
        Ok(limit) => limit,
        Err((status, message)) => return json_error(status, message),
    };

    let _run = state.fixture.jobs.run_guard.lock().await;
    let mut outcomes = Vec::new();
    loop {
        if let Some(limit) = limit {
            if outcomes.len() as u64 >= limit {
                break;
            }
        }
        let queue = {
            let inner = state.fixture.jobs.lock();
            inner.queue.clone()
        };
        let Some(outcome) = queue.perform_one(QUEUE_NAME).await else {
            break;
        };
        outcomes.push(outcome_json(&outcome));
    }
    let remaining = match read_stored_file(&state.fixture.jobs.queue_path()) {
        Ok(file) => file.jobs.len(),
        Err((status, message)) => return json_error(status, message),
    };
    json_response(
        StatusCode::OK,
        json!({ "outcomes": outcomes, "remaining": remaining }),
    )
}

async fn queue_reopen(State(state): State<Arc<AppState>>) -> Response {
    let result = (|| {
        let mut inner = state.fixture.jobs.lock();
        let dir = state.fixture.jobs.dir.clone();
        rebuild_queue(&mut inner, &dir)?;
        Ok(json!({ "reopened": true }))
    })();
    match result {
        Ok(value) => json_response(StatusCode::OK, value),
        Err((status, message)) => json_error(status, message),
    }
}

fn parse_timezone(value: Option<&Value>) -> ApiResult<TimeZone> {
    let invalid = || bad("the time zone is invalid");
    let Some(value) = value else {
        return Ok(TimeZone::utc());
    };
    let object = value.as_object().ok_or_else(invalid)?;
    if object.keys().any(|key| {
        ![
            "name",
            "standard_offset_seconds",
            "daylight_offset_seconds",
            "dst_start",
            "dst_end",
        ]
        .contains(&key.as_str())
    }) {
        return Err(invalid());
    }
    let name = match object.get("name") {
        None => "UTC".to_string(),
        Some(Value::String(text)) if !text.trim().is_empty() && text.len() <= 100 => text.clone(),
        Some(_) => return Err(invalid()),
    };
    let standard = match object.get("standard_offset_seconds") {
        None => 0_i64,
        Some(value) => value
            .as_i64()
            .filter(|offset| (-64_800..=64_800).contains(offset))
            .ok_or_else(invalid)?,
    };
    let standard_i32 = standard as i32;
    let daylight = match object.get("daylight_offset_seconds") {
        None => None,
        Some(value) => Some(
            value
                .as_i64()
                .filter(|offset| (-64_800..=64_800).contains(offset))
                .ok_or_else(invalid)? as i32,
        ),
    };
    let has_rules = object.contains_key("dst_start") || object.contains_key("dst_end");
    match (daylight, has_rules) {
        (None, false) => {
            if name == "UTC" && standard_i32 == 0 {
                Ok(TimeZone::utc())
            } else {
                TimeZone::fixed(name, standard_i32).map_err(|_| invalid())
            }
        }
        (Some(daylight_i32), true) => {
            let start = parse_transition_rule(object.get("dst_start")).map_err(|_| invalid())?;
            let end = parse_transition_rule(object.get("dst_end")).map_err(|_| invalid())?;
            TimeZone::with_dst(name, standard_i32, daylight_i32, start, end).map_err(|_| invalid())
        }
        _ => Err(invalid()),
    }
}

fn parse_transition_rule(value: Option<&Value>) -> ApiResult<TransitionRule> {
    let invalid = || bad("the time zone is invalid");
    let object = value.and_then(Value::as_object).ok_or_else(invalid)?;
    if object.len() != 5
        || object
            .keys()
            .any(|key| !["month", "week", "weekday", "hour", "minute"].contains(&key.as_str()))
    {
        return Err(invalid());
    }
    let month = transition_number(object, "month", 1, 12)?;
    let weekday = transition_number(object, "weekday", 0, 6)?;
    let hour = transition_number(object, "hour", 0, 23)?;
    let minute = transition_number(object, "minute", 0, 59)?;
    let week = match object.get("week").and_then(Value::as_str) {
        Some("first") => WeekOfMonth::First,
        Some("second") => WeekOfMonth::Second,
        Some("third") => WeekOfMonth::Third,
        Some("fourth") => WeekOfMonth::Fourth,
        Some("last") => WeekOfMonth::Last,
        _ => return Err(invalid()),
    };
    TransitionRule::new(month, week, weekday, hour, minute).map_err(|_| invalid())
}

fn transition_number(
    object: &Map<String, Value>,
    name: &str,
    min: u64,
    max: u64,
) -> ApiResult<u32> {
    let invalid = || bad("the time zone is invalid");
    match object.get(name).and_then(Value::as_u64) {
        Some(value) if (min..=max).contains(&value) => Ok(value as u32),
        _ => Err(invalid()),
    }
}

fn week_name(week: WeekOfMonth) -> &'static str {
    match week {
        WeekOfMonth::First => "first",
        WeekOfMonth::Second => "second",
        WeekOfMonth::Third => "third",
        WeekOfMonth::Fourth => "fourth",
        WeekOfMonth::Last => "last",
    }
}

fn transition_json(rule: &TransitionRule) -> Value {
    json!({
        "month": rule.month(),
        "week": week_name(rule.week()),
        "weekday": rule.weekday(),
        "hour": rule.hour(),
        "minute": rule.minute(),
    })
}

fn timezone_json(timezone: &TimeZone) -> Value {
    let mut object = Map::new();
    object.insert("name".to_string(), json!(timezone.name()));
    object.insert(
        "standard_offset_seconds".to_string(),
        json!(timezone.standard_offset()),
    );
    if let Some(daylight) = timezone.daylight_offset() {
        object.insert("daylight_offset_seconds".to_string(), json!(daylight));
        if let Some(start) = timezone.dst_start() {
            object.insert("dst_start".to_string(), transition_json(&start));
        }
        if let Some(end) = timezone.dst_end() {
            object.insert("dst_end".to_string(), transition_json(&end));
        }
    }
    Value::Object(object)
}

fn missed_run_from_str(text: &str) -> Option<MissedRun> {
    match text {
        "skip" => Some(MissedRun::Skip),
        "run_once" => Some(MissedRun::RunOnce),
        "run_all" => Some(MissedRun::RunAll),
        _ => None,
    }
}

fn missed_run_str(missed: MissedRun) -> &'static str {
    match missed {
        MissedRun::Skip => "skip",
        MissedRun::RunOnce => "run_once",
        MissedRun::RunAll => "run_all",
    }
}

fn parse_cron(raw: &str) -> ApiResult<Schedule> {
    Schedule::parse(raw).map_err(|_| bad("the cron expression is invalid"))
}

fn state_json(state: Option<&JobState>) -> Value {
    match state {
        None => Value::Null,
        Some(state) => json!({
            "next_run": state.next_run,
            "last_run": state.last_run,
            "runs": state.runs,
            "failures": state.failures,
            "skipped": state.skipped,
            "coalesced": state.coalesced,
        }),
    }
}

fn job_entry_json(def: &JobDef, state: Option<&JobState>) -> Value {
    json!({
        "name": def.name,
        "cron": def.cron,
        "missed_run": missed_run_str(def.missed),
        "timezone": timezone_json(&def.timezone),
        "hook": def.hook_json(),
        "state": state_json(state),
    })
}

fn report_json(report: &TickReport) -> Value {
    let leadership = match &report.leadership {
        None => Value::Null,
        Some(Leadership::Leader {
            owner,
            fencing_token,
            expires_at,
        }) => json!({
            "leader": {
                "owner": owner,
                "fencing_token": fencing_token,
                "expires_at": expires_at,
            }
        }),
        Some(Leadership::NotLeader { holder, expires_at }) => json!({
            "not_leader": {
                "holder": holder,
                "expires_at": expires_at,
            }
        }),
    };
    let jobs: Vec<Value> = report
        .jobs
        .iter()
        .map(|job| {
            let runs: Vec<Value> = job
                .runs
                .iter()
                .map(|run| {
                    let (outcome, error) = match &run.outcome {
                        RunOutcome::Succeeded => ("succeeded", Value::Null),
                        RunOutcome::Failed { message } => ("failed", json!(message)),
                    };
                    json!({
                        "scheduled_for": run.scheduled_for,
                        "ran_at": run.ran_at,
                        "outcome": outcome,
                        "error": error,
                    })
                })
                .collect();
            json!({
                "job": job.job,
                "policy": missed_run_str(job.policy),
                "due": job.due,
                "runs": runs,
                "skipped": job.skipped,
                "coalesced": job.coalesced,
                "next_run": job.next_run,
            })
        })
        .collect();
    json!({
        "now": report.now,
        "leadership": leadership,
        "jobs": jobs,
    })
}

async fn scheduler_next(State(_state): State<Arc<AppState>>, body: Bytes) -> Response {
    let result = (|| {
        let object = parse_json_object(&body)?;
        check_allowed_fields(&object, &["cron", "after", "count", "timezone"])?;
        let cron = required_string(&object, "cron")?;
        let after = required_non_negative_i64(&object, "after")?;
        let count = bounded_u64(&object, "count", 1, 20)?
            .ok_or_else(|| bad("`count` is required"))? as usize;
        let timezone = parse_timezone(object.get("timezone"))?;
        let schedule = parse_cron(&cron)?;
        let occurrences = schedule
            .next_n(after, count, &timezone)
            .map_err(|error| bad(error.to_string()))?;
        Ok(json!({ "occurrences": occurrences }))
    })();
    match result {
        Ok(value) => json_response(StatusCode::OK, value),
        Err((status, message)) => json_error(status, message),
    }
}

async fn scheduler_jobs_list(State(state): State<Arc<AppState>>) -> Response {
    let inner = state.fixture.jobs.lock();
    let jobs: Vec<Value> = inner
        .defs
        .values()
        .map(|def| job_entry_json(def, inner.scheduler.job_state(&def.name)))
        .collect();
    json_response(StatusCode::OK, json!({ "jobs": jobs }))
}

async fn scheduler_job_add(State(state): State<Arc<AppState>>, body: Bytes) -> Response {
    let result = (|| {
        let object = parse_json_object(&body)?;
        check_allowed_fields(&object, &["name", "cron", "missed_run", "timezone", "hook"])?;
        let name = parse_identifier(&object, "name")?;
        let cron_raw = required_string(&object, "cron")?;
        let missed = match object.get("missed_run") {
            None => MissedRun::RunOnce,
            Some(Value::String(text)) => missed_run_from_str(text)
                .ok_or_else(|| bad("`missed_run` must be skip, run_once or run_all"))?,
            Some(_) => return Err(bad("`missed_run` must be skip, run_once or run_all")),
        };
        let timezone = parse_timezone(object.get("timezone"))?;
        let hook = match object.get("hook") {
            None => HookKind::Queue,
            Some(Value::String(text)) if text == "queue" => HookKind::Queue,
            Some(Value::String(text)) if text == "fail_once" => HookKind::FailOnce,
            Some(_) => return Err(bad("`hook` must be queue or fail_once")),
        };
        let schedule = parse_cron(&cron_raw)?;
        let cron = schedule.expression().to_string();

        let mut inner = state.fixture.jobs.lock();
        if inner.defs.contains_key(&name) {
            return Err(conflict(format!("job `{name}` is already registered")));
        }
        let def = JobDef {
            name: name.clone(),
            cron,
            missed,
            timezone,
            hook,
            remaining_failures: Arc::new(AtomicU64::new(if matches!(hook, HookKind::FailOnce) {
                1
            } else {
                0
            })),
        };
        let queue = inner.queue.clone();
        let job_hook = build_hook(&queue, &def);
        inner
            .scheduler
            .add_job_hook(
                name.clone(),
                def.cron.clone(),
                def.timezone.clone(),
                def.missed,
                job_hook,
            )
            .map_err(|error| bad(error.to_string()))?;
        let entry = job_entry_json(&def, inner.scheduler.job_state(&name));
        inner.defs.insert(name, def);
        Ok(json!({ "job": entry }))
    })();
    match result {
        Ok(value) => json_response(StatusCode::CREATED, value),
        Err((status, message)) => json_error(status, message),
    }
}

async fn scheduler_tick(State(state): State<Arc<AppState>>, body: Bytes) -> Response {
    let result = (|| {
        let object = parse_json_object(&body)?;
        check_allowed_fields(&object, &["now"])?;
        let now = required_non_negative_i64(&object, "now")?;
        let mut inner = state.fixture.jobs.lock();
        let report = inner
            .scheduler
            .tick(now)
            .map_err(|error| bad(error.to_string()))?;
        Ok(report_json(&report))
    })();
    match result {
        Ok(value) => json_response(StatusCode::OK, value),
        Err((status, message)) => json_error(status, message),
    }
}

fn parse_owner_and_ttl(object: &Map<String, Value>) -> ApiResult<(String, i64)> {
    let owner = required_string(object, "owner")?;
    if owner.trim().is_empty() || owner.len() > 64 {
        return Err(bad(
            "`owner` must be a non-empty string of at most 64 bytes",
        ));
    }
    let ttl = match object.get("ttl_seconds") {
        Some(value) => value
            .as_i64()
            .filter(|ttl| (1..=86_400).contains(ttl))
            .ok_or_else(|| bad("`ttl_seconds` must be an integer from 1 to 86400"))?,
        None => return Err(bad("`ttl_seconds` is required")),
    };
    Ok((owner, ttl))
}

async fn scheduler_leader_put(State(state): State<Arc<AppState>>, body: Bytes) -> Response {
    let result = (|| {
        let object = parse_json_object(&body)?;
        check_allowed_fields(&object, &["owner", "ttl_seconds"])?;
        let (owner, ttl_seconds) = parse_owner_and_ttl(&object)?;
        let mut inner = state.fixture.jobs.lock();
        inner.leader = Some(LeaderConfig {
            owner: owner.clone(),
            ttl_seconds,
        });
        let dir = state.fixture.jobs.dir.clone();
        if let Err((status, message)) = rebuild_scheduler(&mut inner, &dir) {
            inner.leader = None;
            let _ = rebuild_scheduler(&mut inner, &dir);
            return Err((status, message));
        }
        Ok(json!({
            "leader": { "owner": owner, "ttl_seconds": ttl_seconds }
        }))
    })();
    match result {
        Ok(value) => json_response(StatusCode::OK, value),
        Err((status, message)) => json_error(status, message),
    }
}

async fn scheduler_leader_delete(State(state): State<Arc<AppState>>) -> Response {
    let result = (|| {
        let mut inner = state.fixture.jobs.lock();
        inner.leader = None;
        let dir = state.fixture.jobs.dir.clone();
        rebuild_scheduler(&mut inner, &dir)?;
        Ok(json!({ "leader": null }))
    })();
    match result {
        Ok(value) => json_response(StatusCode::OK, value),
        Err((status, message)) => json_error(status, message),
    }
}

async fn scheduler_lease_acquire(State(state): State<Arc<AppState>>, body: Bytes) -> Response {
    let result = (|| {
        let object = parse_json_object(&body)?;
        check_allowed_fields(&object, &["owner", "ttl_seconds"])?;
        let (owner, ttl_seconds) = parse_owner_and_ttl(&object)?;
        let now = {
            let clock = lock_fixture(&state.fixture).clock;
            if clock < 0 {
                return Err(internal("test clock is out of job timestamp range"));
            }
            clock
        };
        let mut inner = state.fixture.jobs.lock();
        if inner.held_lease.is_some() {
            return Err(conflict("the lease is already held"));
        }
        let lease = LeaderLease::open(state.fixture.jobs.dir.join("leader.json"), "scheduler")
            .map_err(|error| internal(error.to_string()))?;
        let Some(guard) = lease
            .try_acquire(&owner, ttl_seconds, now)
            .map_err(|error| internal(error.to_string()))?
        else {
            return Err(conflict("the lease is already held"));
        };
        let response = json!({
            "acquired": true,
            "owner": guard.owner(),
            "fencing_token": guard.fencing_token(),
            "expires_at": guard.expires_at(),
        });
        inner.held_lease = Some(guard);
        Ok(response)
    })();
    match result {
        Ok(value) => json_response(StatusCode::OK, value),
        Err((status, message)) => json_error(status, message),
    }
}

async fn scheduler_lease_release(State(state): State<Arc<AppState>>) -> Response {
    let result = (|| {
        let mut inner = state.fixture.jobs.lock();
        let Some(guard) = inner.held_lease.take() else {
            return Err(conflict("no fixture lease is held"));
        };
        guard
            .release()
            .map_err(|error| conflict(error.to_string()))?;
        Ok(json!({ "released": true }))
    })();
    match result {
        Ok(value) => json_response(StatusCode::OK, value),
        Err((status, message)) => json_error(status, message),
    }
}
