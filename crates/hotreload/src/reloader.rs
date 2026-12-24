//! Atomic generation replacement with optional hotspike safeguards.
//!
//! [`Reloader`] keeps one current [`Generation`] behind an `Arc`. A request
//! clones the generation before calling it, so a swap can happen at any point
//! without shortening the life of an in-flight request. The old library is
//! dropped only after the last clone is released.
//!
//! The safeguards are opt-in through [`ReloadPolicy`]: a read-only health
//! gate, canary generations with explicit promote/rollback, route
//! fingerprinting, a versioned reload journal, a drain bound and a loaded
//! generation cap. The default policy keeps the old load-and-swap behavior.
//! A failed load, health check or promotion keeps the previous generation
//! serving.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::journal::{ReloadEvent, ReloadJournal, JOURNAL_HISTORY_LIMIT, JOURNAL_SCHEMA_VERSION};
use crate::loader::{Generation, HandleError, LoadError};
use crate::manifest::{ManifestCapabilities, WorkerManifest};
use crate::platform::{OsImageProbe, UnloadTracker};
use crate::protocol::{Request, Response, StreamEvent};
use crate::spec;
use crate::staging::{
    ArtifactIdentity, StageError, StageMode, ARTIFACT_HASH_ALGORITHM, DEFAULT_SWEEP_AGE,
};

/// Default timeout for one health probe attempt.
pub const DEFAULT_HEALTH_TIMEOUT: Duration = Duration::from_secs(2);
/// Default post-swap test window duration.
pub const DEFAULT_TEST_WINDOW_DURATION: Duration = Duration::from_secs(5);
/// Default post-swap test window request limit.
pub const DEFAULT_TEST_WINDOW_REQUESTS: u64 = 3;
/// Default failure count that rolls a test window back.
pub const DEFAULT_TEST_WINDOW_FAILURE_THRESHOLD: u32 = 1;
/// Default warning threshold for pinned old generations.
pub const DEFAULT_DRAIN_WARN: Duration = Duration::from_secs(10);
/// Default kill threshold for pinned old generations.
pub const DEFAULT_DRAIN_KILL: Duration = Duration::from_secs(120);

/// Default loaded-generation cap; the per-OS value lives in `platform`.
pub const DEFAULT_MAX_GENERATIONS: u64 = crate::platform::DEFAULT_MAX_GENERATIONS;

/// HTTP method for the read-only health gate. Writes are not accepted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HealthMethod {
    /// `GET`.
    Get,
    /// `HEAD`.
    Head,
}

impl HealthMethod {
    /// The method text sent through the worker protocol.
    pub fn as_str(self) -> &'static str {
        match self {
            HealthMethod::Get => "GET",
            HealthMethod::Head => "HEAD",
        }
    }

    /// Parse `GET` or `HEAD` case-insensitively.
    pub fn parse(value: &str) -> Result<HealthMethod, String> {
        match value.trim().to_ascii_uppercase().as_str() {
            "GET" => Ok(HealthMethod::Get),
            "HEAD" => Ok(HealthMethod::Head),
            other => Err(format!(
                "health method must be GET or HEAD (read-only), got {other:?}"
            )),
        }
    }
}

/// A read-only health gate checked against the candidate generation before it
/// is published.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HealthGate {
    /// `GET` or `HEAD`.
    pub method: HealthMethod,
    /// Absolute request path, optionally including a query string.
    pub path: String,
    /// Timeout for one probe attempt.
    pub timeout: Duration,
    /// Number of retries after the first attempt.
    pub retries: u32,
}

impl HealthGate {
    /// Build a validated health gate.
    pub fn new(
        method: HealthMethod,
        path: impl Into<String>,
        timeout: Duration,
        retries: u32,
    ) -> Result<HealthGate, String> {
        let path = path.into();
        if !path.starts_with('/')
            || path
                .chars()
                .any(|character| character.is_whitespace() || character.is_control())
        {
            return Err(format!(
                "health path must be one absolute path without whitespace, got {path:?}"
            ));
        }
        if timeout.is_zero() {
            return Err("health timeout must be greater than zero".into());
        }
        Ok(HealthGate {
            method,
            path,
            timeout,
            retries,
        })
    }

    /// A `GET` gate with the default 2 s timeout and no retries.
    pub fn get(path: impl Into<String>) -> Result<HealthGate, String> {
        HealthGate::new(HealthMethod::Get, path, DEFAULT_HEALTH_TIMEOUT, 0)
    }

    /// Total attempts, including the first probe.
    pub fn attempts(&self) -> u32 {
        self.retries.saturating_add(1)
    }
}

/// Post-swap test window: keep the previous generation ready while the new
/// generation handles normal traffic, then roll back on panic or 5xx.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestWindowPolicy {
    /// Maximum time the new generation is on trial; zero means no time limit.
    pub duration: Duration,
    /// Maximum requests routed to the new generation before it passes; zero
    /// means no request limit.
    pub max_requests: u64,
    /// Number of failures (caught panic, worker error or HTTP 5xx) that trigger
    /// automatic rollback.
    pub failure_threshold: u32,
}

impl Default for TestWindowPolicy {
    fn default() -> TestWindowPolicy {
        TestWindowPolicy {
            duration: DEFAULT_TEST_WINDOW_DURATION,
            max_requests: DEFAULT_TEST_WINDOW_REQUESTS,
            failure_threshold: DEFAULT_TEST_WINDOW_FAILURE_THRESHOLD,
        }
    }
}

impl TestWindowPolicy {
    /// Build a validated test window policy. At least one of duration or
    /// requests must be non-zero, and the failure threshold must be at least
    /// one.
    pub fn new(
        duration: Duration,
        max_requests: u64,
        failure_threshold: u32,
    ) -> Result<TestWindowPolicy, String> {
        if duration.is_zero() && max_requests == 0 {
            return Err("test window needs a duration or a request limit".into());
        }
        if failure_threshold == 0 {
            return Err("test window failure threshold must be at least 1".into());
        }
        Ok(TestWindowPolicy {
            duration,
            max_requests,
            failure_threshold,
        })
    }

    /// Set the time limit; zero removes the time limit.
    pub fn with_duration(mut self, duration: Duration) -> TestWindowPolicy {
        self.duration = duration;
        self
    }

    /// Set the request limit; zero removes the request limit.
    pub fn with_max_requests(mut self, max_requests: u64) -> TestWindowPolicy {
        self.max_requests = max_requests;
        self
    }

    /// Set the failure threshold.
    pub fn with_failure_threshold(mut self, failure_threshold: u32) -> TestWindowPolicy {
        self.failure_threshold = failure_threshold;
        self
    }
}

/// Safeguard settings for one [`Reloader`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReloadPolicy {
    /// Optional read-only health gate for candidates and canary promotion.
    pub health: Option<HealthGate>,
    /// Load candidates as canaries instead of swapping immediately.
    pub canary: bool,
    /// Optional post-swap test window with automatic rollback.
    pub test_window: Option<TestWindowPolicy>,
    /// Loaded-generation cap; zero means unlimited.
    pub max_generations: u64,
    /// Warn once after old generations stay pinned this long; zero disables.
    pub drain_warn: Duration,
    /// Report a kill decision after generations stay pinned this long; zero
    /// disables the bound.
    pub drain_kill: Duration,
    /// How each generation is staged before it loads. Cargo mode links;
    /// external `--library` mode copies.
    pub staging: StageMode,
}

impl Default for ReloadPolicy {
    fn default() -> ReloadPolicy {
        ReloadPolicy {
            health: None,
            canary: false,
            test_window: None,
            max_generations: DEFAULT_MAX_GENERATIONS,
            drain_warn: DEFAULT_DRAIN_WARN,
            drain_kill: DEFAULT_DRAIN_KILL,
            staging: StageMode::Link,
        }
    }
}

impl ReloadPolicy {
    /// Set the health gate.
    pub fn with_health(mut self, gate: HealthGate) -> ReloadPolicy {
        self.health = Some(gate);
        self
    }

    /// Enable or disable canary mode.
    pub fn with_canary(mut self, canary: bool) -> ReloadPolicy {
        self.canary = canary;
        self
    }

    /// Enable the post-swap test window with automatic rollback.
    pub fn with_test_window(mut self, window: TestWindowPolicy) -> ReloadPolicy {
        self.test_window = Some(window);
        self
    }

    /// Set the loaded-generation cap; zero means unlimited.
    pub fn with_max_generations(mut self, max_generations: u64) -> ReloadPolicy {
        self.max_generations = max_generations;
        self
    }

    /// Set the drain warning and kill bounds; zero disables a bound.
    pub fn with_drain_bounds(mut self, warn: Duration, kill: Duration) -> ReloadPolicy {
        self.drain_warn = warn;
        self.drain_kill = kill;
        self
    }

    /// Set how each generation is staged before it loads.
    pub fn with_staging(mut self, staging: StageMode) -> ReloadPolicy {
        self.staging = staging;
        self
    }
}

/// Result of the drain-bound check for pinned old generations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrainDecision {
    /// No old generation is pinned; there is nothing to drain.
    Clear,
    /// Old generations are pinned and still inside both bounds.
    Continue {
        /// Number of pinned generations beyond the primary and any canary.
        pinned: u64,
        /// Unix milliseconds when the current pinned interval began.
        since_unix_ms: u64,
        /// Time spent pinned in milliseconds.
        elapsed_ms: u64,
    },
    /// The warning bound was crossed for the first time in this interval.
    Warn {
        /// Number of pinned generations.
        pinned: u64,
        /// Unix milliseconds when the current pinned interval began.
        since_unix_ms: u64,
        /// Time spent pinned in milliseconds.
        elapsed_ms: u64,
    },
    /// The kill bound was crossed; the host should exit with a clear restart
    /// code instead of waiting forever.
    Kill {
        /// Number of pinned generations.
        pinned: u64,
        /// Unix milliseconds when the current pinned interval began.
        since_unix_ms: u64,
        /// Time spent pinned in milliseconds.
        elapsed_ms: u64,
    },
}

/// What a reload did.
#[derive(Debug)]
pub enum Reloaded {
    /// A new generation is current.
    Swapped(Arc<Generation>),
    /// A new generation is loaded as a canary and is not serving normal
    /// traffic yet.
    Canary(Arc<Generation>),
    /// The artifact bytes equal the loaded generation; the staged link was
    /// discarded, and nothing was loaded or swapped.
    Unchanged,
}

/// A source of generated responses.
///
/// [`Reloader`] implements this for a real dynamic library. A framework
/// adapter can depend on the trait while a test supplies a fake, without
/// opening a library.
///
/// # Implementor contract
///
/// `handle` returns one decoded response or the failure of its generation.
/// `dispatch_stream` emits a head before any body event and returns
/// [`HandleError`] when a frame or worker status fails. The default
/// `dispatch_stream` adapts a buffered source: it emits a head, then one body
/// event when the body is not empty, and stops early when the callback returns
/// `false`.
pub trait GenerationSource: Send + Sync {
    /// Handle one request through the current generation.
    ///
    /// # Requires
    ///
    /// None. Any request is accepted; the source reports a malformed request
    /// through [`HandleError`].
    ///
    /// # Ensures
    ///
    /// Returns the source's response for `request`, or its [`HandleError`].
    ///
    /// # Panics
    ///
    /// An implementation should not panic. A worker panic in a real generation
    /// is caught at the C-ABI boundary and becomes an error or guest status.
    ///
    /// # Effects
    ///
    /// Sends the request to the source. [`Reloader`] leaves its generation
    /// state unchanged.
    ///
    /// # Termination
    ///
    /// Returns when the source's dispatch returns.
    fn handle(&self, request: Request) -> Result<Response, HandleError>;

    /// Handle one request and deliver a head plus body chunks.
    ///
    /// # Requires
    ///
    /// None. Any request and callback are accepted.
    ///
    /// # Ensures
    ///
    /// The default adapts a buffered source, so a test or a v1-only host still
    /// works with the streaming service: it emits a head, then one body event
    /// when the body is not empty. A callback result of `false` stops the
    /// events and returns `Ok(())`. An error from `handle` is returned before
    /// any event is emitted. A real generation overrides this method and emits
    /// the worker's stream frames.
    ///
    /// # Panics
    ///
    /// The default propagates a panic from `emit`. A real generation catches a
    /// panic in `emit` and returns [`HandleError::StreamProtocol`].
    ///
    /// # Effects
    ///
    /// Calls `handle` and `emit`. [`Reloader`] leaves its generation state
    /// unchanged; the worker's own state may change.
    ///
    /// # Termination
    ///
    /// Returns when the source finishes or `emit` returns `false`.
    fn dispatch_stream(
        &self,
        request: Request,
        mut emit: Box<dyn FnMut(StreamEvent) -> bool + Send>,
    ) -> Result<(), HandleError> {
        let response = self.handle(request)?;
        if !emit(StreamEvent::Head(response.head_only())) {
            return Ok(());
        }
        if !response.body.is_empty() && !emit(StreamEvent::Body(response.body)) {
            return Ok(());
        }
        Ok(())
    }
}

/// The current generation, optional canary and artifact path most recently
/// loaded.
pub struct Reloader {
    state: Mutex<State>,
    journal: Mutex<JournalState>,
    policy: ReloadPolicy,
    live_generations: Arc<AtomicU64>,
    loaded_generations: AtomicU64,
    unloads: Arc<UnloadTracker>,
    in_flight: AtomicU64,
    pending: AtomicU64,
    drain: Mutex<DrainState>,
    next_test_window_id: AtomicU64,
}

struct State {
    path: PathBuf,
    current: Arc<Generation>,
    /// Fixed content identity of the artifact the current generation came
    /// from. `None` when it could not be read, which forces a load rather than
    /// a skipped one.
    signature: Option<ArtifactIdentity>,
    canary: Option<CanaryEntry>,
    /// Previous good generation kept ready while a post-swap test window is
    /// active.
    previous: Option<PreviousEntry>,
    test_window: Option<TestWindowState>,
}

struct CanaryEntry {
    generation: Arc<Generation>,
    path: PathBuf,
    signature: Option<ArtifactIdentity>,
}

struct PreviousEntry {
    generation: Arc<Generation>,
    path: PathBuf,
    signature: Option<ArtifactIdentity>,
}

#[derive(Clone)]
struct TestWindowState {
    id: u64,
    deadline: Option<Instant>,
    deadline_unix_ms: Option<u64>,
    max_requests: u64,
    failure_threshold: u32,
    requests: u64,
    failures: u32,
    panics: u32,
    server_errors: u64,
}

impl TestWindowState {
    fn new(id: u64, policy: &TestWindowPolicy, now: Instant) -> TestWindowState {
        let deadline = if policy.duration.is_zero() {
            None
        } else {
            Some(now + policy.duration)
        };
        let deadline_unix_ms = if policy.duration.is_zero() {
            None
        } else {
            Some(unix_ms().saturating_add(duration_ms(policy.duration)))
        };
        TestWindowState {
            id,
            deadline,
            deadline_unix_ms,
            max_requests: policy.max_requests,
            failure_threshold: policy.failure_threshold.max(1),
            requests: 0,
            failures: 0,
            panics: 0,
            server_errors: 0,
        }
    }

    fn expired(&self, now: Instant) -> bool {
        self.deadline.is_some_and(|deadline| now >= deadline)
    }
}

enum TestOutcome {
    /// A generated response with this HTTP status.
    Ok(u16),
    /// A caught panic or worker error.
    Failure { panic: bool, detail: String },
    /// Not a candidate failure (for example a protocol error before the call).
    Neutral,
}

struct DrainState {
    since_unix_ms: Option<u64>,
    warned: bool,
}

struct JournalState {
    generation: u64,
    state: String,
    failure_reason: Option<String>,
    artifact_identity: Option<ArtifactIdentity>,
    canary_artifact_identity: Option<ArtifactIdentity>,
    reloads: u64,
    failures: u64,
    rollbacks: u64,
    health_checks: u64,
    health_failures: u64,
    last_health_ok: Option<bool>,
    last_health_ms: Option<u64>,
    route_count: u64,
    route_fingerprint: Option<u64>,
    route_changed: bool,
    routes: Option<Vec<String>>,
    route_paths: Vec<String>,
    manifest_present: bool,
    manifest_schema_version: Option<u32>,
    migrations: Vec<String>,
    capabilities: ManifestCapabilities,
    manifest_health_method: Option<String>,
    manifest_health_path: Option<String>,
    routes_added: Vec<String>,
    routes_removed: Vec<String>,
    canary_generation: Option<u64>,
    canary_route_count: Option<u64>,
    canary_route_fingerprint: Option<u64>,
    test_window_id: u64,
    test_window_active: bool,
    test_window_state: String,
    test_window_requests: u64,
    test_window_failures: u32,
    test_window_panics: u32,
    test_window_5xx: u64,
    test_window_deadline_unix_ms: Option<u64>,
    test_window_rollbacks: u64,
    last_reload_ms: Option<u64>,
    last_success_unix_ms: Option<u64>,
    drain_warnings: u64,
    drain_state: String,
    pinned_since_unix_ms: Option<u64>,
    sequence: u64,
    events: VecDeque<ReloadEvent>,
}

#[derive(Clone, Debug, Default)]
struct RouteDiff {
    changed: bool,
    added: Vec<String>,
    removed: Vec<String>,
}

#[derive(Clone, Default)]
struct GenerationSummary {
    routes: Option<Vec<String>>,
    route_paths: Vec<String>,
    route_fingerprint: Option<u64>,
    manifest_present: bool,
    manifest_schema_version: Option<u32>,
    migrations: Vec<String>,
    capabilities: ManifestCapabilities,
    manifest_health_method: Option<String>,
    manifest_health_path: Option<String>,
}

impl GenerationSummary {
    fn from_generation(generation: &Generation) -> GenerationSummary {
        let manifest = generation.manifest();
        GenerationSummary {
            routes: generation.routes().map(|routes| routes.to_vec()),
            route_paths: generation.route_paths().to_vec(),
            route_fingerprint: generation.route_fingerprint(),
            manifest_present: manifest.is_some(),
            manifest_schema_version: manifest.map(|manifest| manifest.schema_version),
            migrations: manifest
                .map(|manifest| manifest.migrations.clone())
                .unwrap_or_default(),
            capabilities: manifest
                .map(|manifest| manifest.capabilities.clone())
                .unwrap_or_default(),
            manifest_health_method: manifest
                .and_then(|manifest| manifest.health.as_ref().map(|health| health.method.clone())),
            manifest_health_path: manifest
                .and_then(|manifest| manifest.health.as_ref().map(|health| health.path.clone())),
        }
    }
}

impl JournalState {
    fn new(summary: &GenerationSummary) -> JournalState {
        let route_count = summary
            .routes
            .as_ref()
            .map_or(0, |routes| routes.len() as u64);
        let mut journal = JournalState {
            generation: 1,
            state: "serving".into(),
            failure_reason: None,
            artifact_identity: None,
            canary_artifact_identity: None,
            reloads: 0,
            failures: 0,
            rollbacks: 0,
            health_checks: 0,
            health_failures: 0,
            last_health_ok: None,
            last_health_ms: None,
            route_count,
            route_fingerprint: summary.route_fingerprint,
            route_changed: false,
            routes: summary.routes.clone(),
            route_paths: summary.route_paths.clone(),
            manifest_present: summary.manifest_present,
            manifest_schema_version: summary.manifest_schema_version,
            migrations: summary.migrations.clone(),
            capabilities: summary.capabilities.clone(),
            manifest_health_method: summary.manifest_health_method.clone(),
            manifest_health_path: summary.manifest_health_path.clone(),
            routes_added: Vec::new(),
            routes_removed: Vec::new(),
            canary_generation: None,
            canary_route_count: None,
            canary_route_fingerprint: None,
            test_window_id: 0,
            test_window_active: false,
            test_window_state: "idle".into(),
            test_window_requests: 0,
            test_window_failures: 0,
            test_window_panics: 0,
            test_window_5xx: 0,
            test_window_deadline_unix_ms: None,
            test_window_rollbacks: 0,
            last_reload_ms: None,
            last_success_unix_ms: Some(unix_ms()),
            drain_warnings: 0,
            drain_state: "clear".into(),
            pinned_since_unix_ms: None,
            sequence: 0,
            events: VecDeque::new(),
        };
        journal.push_event("startup");
        journal
    }

    fn push_event(&mut self, kind: &str) {
        self.sequence = self.sequence.saturating_add(1);
        self.events.push_back(ReloadEvent {
            sequence: self.sequence,
            unix_ms: unix_ms(),
            kind: kind.to_string(),
            generation: self.generation,
            state: self.state.clone(),
            failure_reason: self.failure_reason.clone(),
            health_ok: self.last_health_ok,
            route_fingerprint: self.route_fingerprint.map(hex_fingerprint),
            artifact_identity: self.artifact_identity.map(|identity| identity.text()),
            route_changed: self.route_changed,
            routes_added: self.routes_added.clone(),
            routes_removed: self.routes_removed.clone(),
        });
        while self.events.len() > JOURNAL_HISTORY_LIMIT {
            self.events.pop_front();
        }
    }

    fn start_test_window(&mut self, window: &TestWindowState) {
        self.test_window_id = window.id;
        self.test_window_active = true;
        self.test_window_state = "testing".into();
        self.test_window_requests = 0;
        self.test_window_failures = 0;
        self.test_window_panics = 0;
        self.test_window_5xx = 0;
        self.test_window_deadline_unix_ms = window.deadline_unix_ms;
    }

    fn clear_test_window(&mut self) {
        self.test_window_id = 0;
        self.test_window_active = false;
        self.test_window_state = "idle".into();
        self.test_window_requests = 0;
        self.test_window_failures = 0;
        self.test_window_panics = 0;
        self.test_window_5xx = 0;
        self.test_window_deadline_unix_ms = None;
    }

    fn apply_routes(&mut self, summary: &GenerationSummary) -> RouteDiff {
        let old_routes = self.routes.clone().unwrap_or_default();
        let next_routes = summary.routes.clone().unwrap_or_default();
        let added: Vec<String> = next_routes
            .iter()
            .filter(|route| !old_routes.contains(route))
            .cloned()
            .collect();
        let removed: Vec<String> = old_routes
            .iter()
            .filter(|route| !next_routes.contains(route))
            .cloned()
            .collect();
        let changed =
            self.route_fingerprint != summary.route_fingerprint || self.routes != summary.routes;
        self.route_count = next_routes.len() as u64;
        self.route_fingerprint = summary.route_fingerprint;
        self.routes = summary.routes.clone();
        self.route_paths = summary.route_paths.clone();
        self.manifest_present = summary.manifest_present;
        self.manifest_schema_version = summary.manifest_schema_version;
        self.migrations = summary.migrations.clone();
        self.capabilities = summary.capabilities.clone();
        self.manifest_health_method = summary.manifest_health_method.clone();
        self.manifest_health_path = summary.manifest_health_path.clone();
        self.route_changed = changed;
        self.routes_added = added.clone();
        self.routes_removed = removed.clone();
        RouteDiff {
            changed,
            added,
            removed,
        }
    }
}

impl std::fmt::Debug for Reloader {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        formatter
            .debug_struct("Reloader")
            .field("path", &state.path)
            .field("generation", &state.current)
            .field("canary", &state.canary.is_some())
            .field("test_window", &state.test_window.is_some())
            .field("policy", &self.policy)
            .finish()
    }
}

impl Reloader {
    /// Load the first generation from `path` with the default policy.
    ///
    /// The artifact is staged (hard-linked in Cargo mode, copied for external
    /// `--library` builds) before loading, so the original stays replaceable
    /// even on Windows. The first open in a process
    /// also sweeps abandoned staged links from an earlier host that was
    /// killed; a failed sweep is ignored because it must never stop a host
    /// from serving.
    ///
    /// # Requires
    ///
    /// `path` names a trusted dynamic library built against the hotreload C
    /// ABI.
    ///
    /// # Ensures
    ///
    /// On `Ok`, the reloader serves the generation staged from `path`, and
    /// `path()` returns `path`. The recorded signature is
    /// [`staging::artifact_signature`](crate::staging::artifact_signature) of
    /// the staged link, or `None` when that read fails (which forces the next
    /// reload to load). On `Err`, no reloader is returned.
    ///
    /// # Panics
    ///
    /// Never panics for any `path`; staging and validation failures return
    /// [`LoadError`].
    ///
    /// # Effects
    ///
    /// Stages a link to `path`, maps it into the process, and may delete stale
    /// staged links. The process-wide sweep runs at most once per process.
    ///
    /// # Termination
    ///
    /// Returns after staging, validation and the sweep attempts.
    ///
    /// # Errors
    ///
    /// Returns [`LoadError::Stage`] when staging fails, and the load errors of
    /// [`Generation::load`] when validation fails. A sweep failure is printed
    /// and does not fail the open.
    pub fn open(path: impl Into<PathBuf>) -> Result<Reloader, LoadError> {
        Reloader::open_with_policy(path, ReloadPolicy::default())
    }

    /// Load the first generation from `path` with explicit safeguards.
    ///
    /// The startup generation is deliberately not health-gated: the host
    /// needs a generation to answer requests before it can probe anything.
    pub fn open_with_policy(
        path: impl Into<PathBuf>,
        policy: ReloadPolicy,
    ) -> Result<Reloader, LoadError> {
        Reloader::open_inner(path.into(), policy)
    }

    fn open_inner(path: PathBuf, policy: ReloadPolicy) -> Result<Reloader, LoadError> {
        if let Some(Err(error)) = crate::staging::sweep_once() {
            eprintln!("hotreload: could not sweep stale staged links: {error}");
        }
        // Hash the bytes that are actually mapped, not the source path: a
        // replacement between the hash and the load must not become a false
        // `Unchanged`. The staged snapshot is checked again on load.
        let staged = crate::staging::stage_snapshot_with_mode(&path, policy.staging)
            .map_err(LoadError::Stage)?;
        let signature = crate::staging::artifact_identity(staged.path()).ok();
        let unloads = Arc::new(UnloadTracker::new());
        let mut generation =
            Generation::adopt_staged(&staged, Some(Arc::clone(&unloads)), signature)?;
        let live_generations = Arc::new(AtomicU64::new(0));
        generation.track_live(Arc::clone(&live_generations));
        let summary = GenerationSummary::from_generation(&generation);
        if let Err(error) = crate::staging::sweep_next_to(&path, DEFAULT_SWEEP_AGE) {
            eprintln!("hotreload: could not sweep local staged links: {error}");
        }
        let mut journal = JournalState::new(&summary);
        journal.artifact_identity = signature;
        Ok(Reloader {
            state: Mutex::new(State {
                path,
                current: Arc::new(generation),
                signature,
                canary: None,
                previous: None,
                test_window: None,
            }),
            journal: Mutex::new(journal),
            policy,
            live_generations,
            loaded_generations: AtomicU64::new(1),
            unloads,
            in_flight: AtomicU64::new(0),
            pending: AtomicU64::new(0),
            drain: Mutex::new(DrainState {
                since_unix_ms: None,
                warned: false,
            }),
            next_test_window_id: AtomicU64::new(1),
        })
    }

    /// The policy this reloader was opened with.
    pub fn policy(&self) -> &ReloadPolicy {
        &self.policy
    }

    /// The artifact path most recently published (or the startup artifact).
    ///
    /// # Requires
    ///
    /// None.
    ///
    /// # Ensures
    ///
    /// Returns the path recorded by the last successful open, swap, or canary
    /// promotion. An unchanged or failed reload does not change it.
    ///
    /// # Panics
    ///
    /// Never panics. A poisoned lock is recovered.
    ///
    /// # Effects
    ///
    /// None. Clones the recorded path.
    ///
    /// # Termination
    ///
    /// Returns after one lock acquisition.
    pub fn path(&self) -> PathBuf {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .path
            .clone()
    }

    /// A snapshot of the current generation.
    ///
    /// # Requires
    ///
    /// None.
    ///
    /// # Ensures
    ///
    /// Returns a new `Arc` clone of the current generation. The generation
    /// stays loaded while the clone exists, even if a later reload swaps it
    /// out.
    ///
    /// # Panics
    ///
    /// Never panics. A poisoned lock is recovered.
    ///
    /// # Effects
    ///
    /// None beyond incrementing the generation reference count.
    ///
    /// # Termination
    ///
    /// Returns after one lock acquisition.
    pub fn current(&self) -> Arc<Generation> {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Arc::clone(&state.current)
    }

    /// The validated manifest of the current primary generation, when one was
    /// exported.
    pub fn manifest(&self) -> Option<WorkerManifest> {
        self.current().manifest().cloned()
    }

    /// Unique route paths of the current primary generation for browser route
    /// scoping.
    pub fn route_paths(&self) -> Vec<String> {
        self.current().route_paths().to_vec()
    }

    /// A snapshot of the ready canary generation, if any.
    pub fn canary(&self) -> Option<Arc<Generation>> {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state
            .canary
            .as_ref()
            .map(|entry| Arc::clone(&entry.generation))
    }

    /// Whether a canary generation is loaded and waiting for promote or
    /// rollback.
    pub fn is_canary_ready(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .canary
            .is_some()
    }

    /// Complete a duration-bounded test window when its deadline has passed.
    /// The candidate stays current and the previous generation is retired.
    fn maybe_finish_test_window(&self) {
        if self.policy.test_window.is_none() {
            return;
        }
        let now = Instant::now();
        let previous = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let expired = state
                .test_window
                .as_ref()
                .is_some_and(|window| window.expired(now));
            if !expired {
                return;
            }
            let window = state.test_window.take().expect("checked above");
            let previous = state.previous.take();
            self.record_test_window_passed(&window);
            previous
        };
        drop(previous);
    }

    /// The versioned reload journal and status snapshot.
    pub fn journal(&self) -> ReloadJournal {
        self.maybe_finish_test_window();
        let live_generations = self.live_generations.load(Ordering::Relaxed);
        let loaded_generations = self.loaded_generations.load(Ordering::Relaxed);
        let in_flight = self.in_flight.load(Ordering::Relaxed);
        let pinned_generations = self.pinned_generations();
        let journal = self
            .journal
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let health = self.policy.health.as_ref();
        let drain_warn_ms = duration_ms(self.policy.drain_warn);
        let drain_kill_ms = duration_ms(self.policy.drain_kill);
        let drain_state = journal.drain_state.clone();
        let health_path = journal
            .manifest_health_path
            .clone()
            .or_else(|| health.map(|gate| gate.path.clone()));
        let health_method = journal
            .manifest_health_method
            .clone()
            .or_else(|| health.map(|gate| gate.method.as_str().to_string()));
        let configured_window = self.policy.test_window.as_ref();
        let test_window_ms = configured_window
            .map(|window| duration_ms(window.duration))
            .unwrap_or(0);
        let test_window_max_requests = configured_window
            .map(|window| window.max_requests)
            .unwrap_or(0);
        let test_window_failure_threshold = configured_window
            .map(|window| window.failure_threshold)
            .unwrap_or(0);
        let test_window_healthy =
            matches!(journal.test_window_state.as_str(), "testing" | "passed")
                && journal.test_window_failures == 0;
        ReloadJournal {
            schema_version: JOURNAL_SCHEMA_VERSION,
            pid: std::process::id(),
            generation: journal.generation,
            state: journal.state.clone(),
            failure_reason: journal.failure_reason.clone(),
            last_error: journal.failure_reason.clone(),
            artifact_hash_algorithm: ARTIFACT_HASH_ALGORITHM.to_string(),
            artifact_identity: journal.artifact_identity.map(|identity| identity.text()),
            canary_artifact_identity: journal
                .canary_artifact_identity
                .map(|identity| identity.text()),
            reloads: journal.reloads,
            failures: journal.failures,
            rollbacks: journal.rollbacks,
            test_window_rollbacks: journal.test_window_rollbacks,
            health_checks: journal.health_checks,
            health_failures: journal.health_failures,
            health_path,
            health_method,
            last_health_ok: journal.last_health_ok,
            last_health_ms: journal.last_health_ms,
            routes: journal.routes.clone().unwrap_or_default(),
            route_paths: journal.route_paths.clone(),
            manifest_present: journal.manifest_present,
            manifest_schema_version: journal.manifest_schema_version,
            capabilities: journal.capabilities.flags(),
            route_count: journal.route_count,
            route_fingerprint: journal.route_fingerprint.map(hex_fingerprint),
            route_changed: journal.route_changed,
            routes_added: journal.routes_added.clone(),
            routes_removed: journal.routes_removed.clone(),
            canary_mode: self.policy.canary,
            canary_ready: journal.canary_generation.is_some(),
            canary_generation: journal.canary_generation,
            canary_route_count: journal.canary_route_count,
            canary_route_fingerprint: journal.canary_route_fingerprint.map(hex_fingerprint),
            loaded_generations,
            live_generations,
            pinned_generations,
            in_flight,
            max_generations: self.policy.max_generations,
            drain_warn_ms,
            drain_kill_ms,
            drain_warnings: journal.drain_warnings,
            drain_state,
            pinned_since_unix_ms: journal.pinned_since_unix_ms,
            test_window_active: journal.test_window_active,
            test_window_state: journal.test_window_state.clone(),
            test_window_healthy,
            test_window_ms,
            test_window_max_requests,
            test_window_failure_threshold,
            test_window_requests: journal.test_window_requests,
            test_window_failures: journal.test_window_failures,
            test_window_panics: journal.test_window_panics,
            test_window_5xx: journal.test_window_5xx,
            test_window_deadline_unix_ms: journal.test_window_deadline_unix_ms,
            last_reload_ms: journal.last_reload_ms,
            last_success_unix_ms: journal.last_success_unix_ms,
            migrations_applied: journal.migrations.len() as u64,
            migrations: journal.migrations.clone(),
            events: journal.events.iter().cloned().collect(),
        }
    }

    /// The journal as compact JSON.
    pub fn journal_json(&self) -> String {
        serde_json::to_string(&self.journal())
            .unwrap_or_else(|error| format!("{{\"journal_error\":\"{error}\"}}"))
    }

    /// Mark the start of a build or reload attempt in the journal.
    pub fn begin_reload(&self) {
        let mut journal = self
            .journal
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        journal.state = "building".into();
        journal.failure_reason = None;
        journal.last_reload_ms = None;
    }

    /// Record a build or host-side failure that did not reach a load.
    pub fn record_failure(&self, message: impl Into<String>) {
        let mut journal = self
            .journal
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        journal.state = "failed".into();
        journal.failure_reason = Some(message.into());
        journal.failures = journal.failures.saturating_add(1);
        journal.push_event("failure");
    }

    /// Number of loaded generation images beyond the current one and a ready
    /// canary. This includes old generations pinned by in-flight requests and
    /// a rolled-back canary whose requests are still finishing.
    fn pinned_generations_internal(&self, reserved: u64) -> u64 {
        let live = self.live_generations.load(Ordering::Relaxed);
        let pending = self.pending.load(Ordering::Relaxed);
        live.saturating_sub(1 + reserved + pending)
    }

    fn pinned_generations(&self) -> u64 {
        let (canary_present, previous_present) = {
            let state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            (state.canary.is_some(), state.previous.is_some())
        };
        self.pinned_generations_internal(u64::from(canary_present) + u64::from(previous_present))
    }

    /// Check the drain bound at `now_unix_ms`.
    ///
    /// When the pinned count is zero the interval clears. The first call past
    /// the warn bound returns [`DrainDecision::Warn`] once; calls past the kill
    /// bound return [`DrainDecision::Kill`] so the host can exit with a clear
    /// restart code.
    pub fn check_drain(&self, now_unix_ms: u64) -> DrainDecision {
        self.maybe_finish_test_window();
        let pinned = self.pinned_generations();
        if pinned == 0 {
            let had_interval = {
                let mut drain = self
                    .drain
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                let had = drain.since_unix_ms.take().is_some();
                drain.warned = false;
                had
            };
            let mut journal = self
                .journal
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            journal.pinned_since_unix_ms = None;
            journal.drain_state = "clear".into();
            if had_interval {
                journal.push_event("drain_clear");
            }
            return DrainDecision::Clear;
        }
        let mut drain = self
            .drain
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let since = *drain.since_unix_ms.get_or_insert(now_unix_ms);
        let elapsed_ms = now_unix_ms.saturating_sub(since);
        let mut journal = self
            .journal
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        journal.pinned_since_unix_ms = Some(since);
        let warn_ms = duration_ms(self.policy.drain_warn);
        let kill_ms = duration_ms(self.policy.drain_kill);
        if kill_ms > 0 && elapsed_ms >= kill_ms {
            let first = journal.state != "restart_required";
            journal.state = "restart_required".into();
            journal.drain_state = "restart_required".into();
            let message = format!(
                "worker generations still pinned after {elapsed_ms} ms ({pinned} pinned); drain kill bound is {kill_ms} ms; restart the host"
            );
            journal.failure_reason = Some(message.clone());
            if first {
                journal.failures = journal.failures.saturating_add(1);
                journal.push_event("drain_timeout");
                eprintln!("hotreload: {message}");
            }
            return DrainDecision::Kill {
                pinned,
                since_unix_ms: since,
                elapsed_ms,
            };
        }
        if warn_ms > 0 && elapsed_ms >= warn_ms && !drain.warned {
            drain.warned = true;
            journal.drain_state = "warning".into();
            journal.drain_warnings = journal.drain_warnings.saturating_add(1);
            journal.push_event("drain_warning");
            eprintln!(
                "hotreload: {pinned} old generation(s) still pinned after {elapsed_ms} ms; drain kill bound is {kill_ms} ms"
            );
            return DrainDecision::Warn {
                pinned,
                since_unix_ms: since,
                elapsed_ms,
            };
        }
        journal.drain_state = if warn_ms > 0 && elapsed_ms >= warn_ms {
            "warning".into()
        } else {
            "draining".into()
        };
        DrainDecision::Continue {
            pinned,
            since_unix_ms: since,
            elapsed_ms,
        }
    }

    /// Resolve the read-only health gate for a candidate. A manifest health
    /// path wins when present; the host's configured path is the fallback.
    /// Timeout and retries come from the host policy, or the defaults.
    fn effective_health_gate(&self, generation: &Generation) -> Option<HealthGate> {
        let configured = self.policy.health.as_ref();
        if let Some(health) = generation
            .manifest()
            .and_then(|manifest| manifest.health.as_ref())
        {
            let method = HealthMethod::parse(&health.method).unwrap_or(HealthMethod::Get);
            let (timeout, retries) = configured
                .map(|gate| (gate.timeout, gate.retries))
                .unwrap_or((DEFAULT_HEALTH_TIMEOUT, 0));
            return Some(HealthGate {
                method,
                path: health.path.clone(),
                timeout,
                retries,
            });
        }
        configured.cloned()
    }

    /// Rebuild-less reload from the same artifact path.
    ///
    /// The new library is opened before the lock is taken; if it is invalid,
    /// nothing is swapped.
    ///
    /// # Requires
    ///
    /// The artifact at `path()` is trusted and readable.
    ///
    /// # Ensures
    ///
    /// Equivalent to `reload_from(self.path())`: returns the new generation
    /// when a swap happened, or the current generation when the path and
    /// signature matched. A failed reload leaves the current generation,
    /// path and signature unchanged.
    ///
    /// # Panics
    ///
    /// Never panics; staging and validation failures return [`LoadError`].
    ///
    /// # Effects
    ///
    /// Stages and hashes the artifact and loads a generation only when
    /// [`spec::reload_decision`] returns `Swap`.
    /// An unchanged artifact removes its staged link.
    ///
    /// # Termination
    ///
    /// Returns after staging, hashing and at most one library load.
    ///
    /// # Errors
    ///
    /// Returns the staging, signature-read or validation errors of
    /// [`Reloader::reload_from_outcome`].
    pub fn reload(&self) -> Result<Arc<Generation>, LoadError> {
        self.reload_from(self.path())
    }

    /// Rebuild-less reload that reports whether the artifact changed.
    ///
    /// # Requires
    ///
    /// The artifact at `path()` is trusted and readable.
    ///
    /// # Ensures
    ///
    /// Equivalent to `reload_from_outcome(self.path())`. Returns
    /// [`Reloaded::Swapped`] only when a new generation was loaded and made
    /// current; returns [`Reloaded::Unchanged`] when the path and signature
    /// matched the current generation. A failed reload changes nothing.
    ///
    /// # Panics
    ///
    /// Never panics; staging and validation failures return [`LoadError`].
    ///
    /// # Effects
    ///
    /// Stages and hashes the artifact, removes the staged link on an unchanged
    /// artifact, and swaps the current generation on a change.
    ///
    /// # Termination
    ///
    /// Returns after staging, hashing and at most one library load.
    ///
    /// # Errors
    ///
    /// Returns the staging, signature-read or validation errors of
    /// [`Reloader::reload_from_outcome`].
    pub fn reload_outcome(&self) -> Result<Reloaded, LoadError> {
        self.reload_from_outcome(self.path())
    }

    /// Load `path` and make it current if it passes validation.
    ///
    /// In canary mode a successful load returns the unchanged current
    /// generation; use [`Reloader::reload_from_outcome`] or [`Reloader::canary`]
    /// to observe the candidate. The old generation is dropped after the lock
    /// is released, so its unload cannot block a concurrent request behind the
    /// mutex.
    ///
    /// # Requires
    ///
    /// `path` names a trusted dynamic library built against the hotreload C
    /// ABI.
    ///
    /// # Ensures
    ///
    /// On `Ok(generation)`, that generation is the current one returned by
    /// `current()` at the time of return. It is new when the path differs or
    /// the signature differs or is unknown, and the existing generation when
    /// the path and signature match. In canary mode a candidate stays in the
    /// canary slot and `current()` is returned. On `Err`, the current
    /// generation, path and signature are unchanged.
    ///
    /// # Panics
    ///
    /// Never panics; staging and validation failures return [`LoadError`].
    ///
    /// # Effects
    ///
    /// Stages and hashes `path`, loads a new library on a swap, replaces the
    /// current generation or records a canary, and removes the staged link on
    /// an unchanged artifact. The old generation is dropped after the lock is
    /// released.
    ///
    /// # Termination
    ///
    /// Returns after staging, hashing and at most one library load.
    ///
    /// # Errors
    ///
    /// Returns the staging, signature-read or validation errors of
    /// [`Reloader::reload_from_outcome`].
    pub fn reload_from(&self, path: impl AsRef<Path>) -> Result<Arc<Generation>, LoadError> {
        match self.reload_from_outcome(path)? {
            Reloaded::Swapped(generation) => Ok(generation),
            Reloaded::Canary(_) | Reloaded::Unchanged => Ok(self.current()),
        }
    }

    /// Like [`Reloader::reload_from`], but tells the caller whether a swap,
    /// canary load or unchanged result happened.
    ///
    /// The signature comes from the staged bytes, so the bytes that were
    /// hashed are the bytes that would be mapped. An unchanged artifact costs
    /// one staged link and one file read, not a new generation.
    ///
    /// # Requires
    ///
    /// `path` names a trusted dynamic library built against the hotreload C
    /// ABI.
    ///
    /// # Ensures
    ///
    /// Let `same_path` be whether `path` equals the recorded path and
    /// `candidate` the signature of the staged bytes. The decision equals
    /// [`spec::reload_decision`]:
    ///
    /// - `Unchanged`: the path and known signature match. The staged link is
    ///   removed, state and current generation are unchanged, and
    ///   [`Reloaded::Unchanged`] is returned.
    /// - `Swap`: the path differs or the signature differs or is unknown. The
    ///   staged generation is loaded and validated, state records `path` and
    ///   `Some(candidate)`, the old generation is dropped after the lock is
    ///   released, and [`Reloaded::Swapped`] returns the new generation.
    ///
    /// On `Err`, the recorded path, signature and current generation are
    /// unchanged, and no staged link remains.
    ///
    /// The decision uses the state read before loading. A concurrent reload
    /// can race with this call; the last swap to take the lock makes its
    /// generation current.
    ///
    /// # Panics
    ///
    /// Never panics; staging, signature-read and validation failures return
    /// [`LoadError`].
    ///
    /// # Effects
    ///
    /// Stages and hashes `path`, loads a new library on a swap, updates the
    /// generation state, drops the old generation outside the lock, and
    /// deletes staged links that will not be loaded.
    ///
    /// # Termination
    ///
    /// Returns after staging, hashing and at most one library load.
    ///
    /// # Errors
    ///
    /// Returns [`LoadError::Stage`] when staging or hashing fails, and the
    /// validation errors of `Generation::adopt_staged` when the new generation
    /// fails to load.
    pub fn reload_from_outcome(&self, path: impl AsRef<Path>) -> Result<Reloaded, LoadError> {
        self.maybe_finish_test_window();
        let path = path.as_ref().to_path_buf();
        let started = Instant::now();
        // Stage first, then hash the exact bytes that would be mapped. Hashing
        // the source path can describe bytes that a concurrent write replaced.
        // The snapshot is checked again before the load opens the file.
        let staged = match crate::staging::stage_snapshot_with_mode(&path, self.policy.staging) {
            Ok(staged) => staged,
            Err(error) => {
                let error = LoadError::Stage(error);
                self.record_failure(error.to_string());
                return Err(error);
            }
        };
        let signature = match crate::staging::artifact_identity(staged.path()) {
            Ok(signature) => signature,
            Err(error) => {
                staged.discard();
                let error = LoadError::Stage(StageError::Io(error));
                self.record_failure(error.to_string());
                return Err(error);
            }
        };
        {
            let state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let current = state
                .signature
                .map(|identity| (identity.hash(), identity.len()));
            let candidate = (signature.hash(), signature.len());
            let decision = spec::reload_decision(state.path == path, current, candidate);
            if decision == spec::ReloadAction::Unchanged {
                staged.discard();
                let mut journal = self
                    .journal
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if journal.state == "building" || journal.state == "loading" {
                    journal.state = "serving".into();
                    journal.failure_reason = None;
                }
                return Ok(Reloaded::Unchanged);
            }
        }
        if let Err(still) = self.unloads.check(&OsImageProbe) {
            staged.discard();
            let error = LoadError::StillMapped { path: still.path };
            self.record_failure(error.to_string());
            return Err(error);
        }
        let limit = self.policy.max_generations;
        let loaded = self.loaded_generations.load(Ordering::Relaxed);
        if limit > 0 && loaded >= limit {
            staged.discard();
            let error = LoadError::GenerationLimit { loaded, limit };
            let message = error.to_string();
            {
                let mut journal = self
                    .journal
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                journal.state = "restart_required".into();
                journal.failure_reason = Some(message.clone());
                journal.failures = journal.failures.saturating_add(1);
                journal.push_event("restart_required");
            }
            eprintln!("hotreload: {message}");
            return Err(error);
        }
        {
            let mut journal = self
                .journal
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            journal.state = "loading".into();
        }
        self.loaded_generations.fetch_add(1, Ordering::Relaxed);
        let mut generation = match Generation::adopt_staged(
            &staged,
            Some(Arc::clone(&self.unloads)),
            Some(signature),
        ) {
            Ok(generation) => generation,
            Err(error) => {
                self.record_failure(error.to_string());
                return Err(error);
            }
        };
        generation.track_live(Arc::clone(&self.live_generations));
        let generation = Arc::new(generation);
        self.pending.fetch_add(1, Ordering::Relaxed);
        let pending_guard = PendingGuard(&self.pending);

        let effective_gate = self.effective_health_gate(&generation);
        if let Some(gate) = &effective_gate {
            let report = self.probe_health(&generation, gate);
            if let Err(detail) = report.result {
                let error = LoadError::Health {
                    method: gate.method.as_str().to_string(),
                    path: gate.path.clone(),
                    attempts: report.attempts,
                    detail,
                };
                let message = format!("{error}; kept the previous generation");
                {
                    let mut journal = self
                        .journal
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    journal.state = "quarantined".into();
                    journal.failure_reason = Some(message);
                    journal.failures = journal.failures.saturating_add(1);
                    journal.last_reload_ms = Some(duration_ms(started.elapsed()));
                    journal.push_event("quarantined");
                }
                eprintln!("hotreload: pre-promotion {error}; candidate unloaded, keeping the old generation");
                // Dropping the candidate runs its shutdown hook and unloads it.
                return Err(error);
            }
        }

        self.maybe_finish_test_window();
        let reload_elapsed = started.elapsed();
        if self.policy.canary {
            let previous_canary = {
                let mut state = self
                    .state
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                state.canary.replace(CanaryEntry {
                    generation: Arc::clone(&generation),
                    path,
                    signature: Some(signature),
                })
            };
            drop(previous_canary);
            drop(pending_guard);
            self.record_canary_success(&generation, reload_elapsed, Some(signature));
            return Ok(Reloaded::Canary(generation));
        }

        let window_policy = self.active_test_window_policy();
        let window_id =
            window_policy.map(|_| self.next_test_window_id.fetch_add(1, Ordering::Relaxed));
        let (drop_after, window_for_record) = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let old_generation = std::mem::replace(&mut state.current, Arc::clone(&generation));
            let old_entry = PreviousEntry {
                generation: old_generation,
                path: state.path.clone(),
                signature: state.signature,
            };
            state.path = path;
            state.signature = Some(signature);
            let mut drop_after = None;
            let mut window_for_record = None;
            if let (Some(policy), Some(id)) = (window_policy, window_id) {
                let window = TestWindowState::new(id, policy, Instant::now());
                if state.test_window.is_some() && state.previous.is_some() {
                    // Keep the older good generation as the rollback target; the
                    // previous trial candidate is not a known-good generation.
                    drop_after = Some(old_entry.generation);
                } else {
                    state.previous = Some(old_entry);
                }
                state.test_window = Some(window.clone());
                window_for_record = Some(window);
            } else {
                drop_after = Some(old_entry.generation);
                state.previous = None;
                state.test_window = None;
            }
            (drop_after, window_for_record)
        };
        drop(drop_after);
        drop(pending_guard);
        self.record_swap_success(
            &generation,
            reload_elapsed,
            window_for_record.as_ref(),
            Some(signature),
        );
        Ok(Reloaded::Swapped(generation))
    }

    fn active_test_window_policy(&self) -> Option<&TestWindowPolicy> {
        self.policy
            .test_window
            .as_ref()
            .filter(|window| !window.duration.is_zero() || window.max_requests > 0)
    }

    /// Promote the ready canary to primary.
    ///
    /// When a health gate is configured it is checked again against the
    /// canary before the swap. A failed check keeps the canary in place and
    /// leaves the primary serving. A promotion needs a ready canary; without
    /// one it returns [`LoadError::NoCanary`].
    pub fn promote_canary(&self) -> Result<Arc<Generation>, LoadError> {
        self.maybe_finish_test_window();
        let candidate = {
            let state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state
                .canary
                .as_ref()
                .map(|entry| Arc::clone(&entry.generation))
                .ok_or(LoadError::NoCanary)?
        };
        let effective_gate = self.effective_health_gate(&candidate);
        if let Some(gate) = &effective_gate {
            let report = self.probe_health(&candidate, gate);
            if let Err(detail) = report.result {
                let error = LoadError::Health {
                    method: gate.method.as_str().to_string(),
                    path: gate.path.clone(),
                    attempts: report.attempts,
                    detail,
                };
                let still_ready = {
                    let state = self
                        .state
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    state.canary.is_some()
                };
                let message = format!(
                    "canary promotion health check failed: {error}; candidate kept, not promoted"
                );
                {
                    let mut journal = self
                        .journal
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    journal.state = if still_ready {
                        "canary_ready".into()
                    } else {
                        "failed".into()
                    };
                    journal.failure_reason = Some(message.clone());
                    journal.failures = journal.failures.saturating_add(1);
                    journal.push_event("promotion_failed");
                }
                eprintln!("hotreload: {message}");
                return Err(error);
            }
        }
        self.maybe_finish_test_window();
        let window_policy = self.active_test_window_policy();
        let window_id =
            window_policy.map(|_| self.next_test_window_id.fetch_add(1, Ordering::Relaxed));
        let (candidate, drop_after, window_for_record, candidate_identity) = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let matches = state
                .canary
                .as_ref()
                .is_some_and(|entry| Arc::ptr_eq(&entry.generation, &candidate));
            if !matches {
                return Err(LoadError::CanaryChanged);
            }
            let entry = state.canary.take().expect("checked above");
            let candidate_identity = entry.signature;
            let old_generation =
                std::mem::replace(&mut state.current, Arc::clone(&entry.generation));
            let old_entry = PreviousEntry {
                generation: old_generation,
                path: state.path.clone(),
                signature: state.signature,
            };
            state.path = entry.path;
            state.signature = entry.signature;
            let mut drop_after = None;
            let mut window_for_record = None;
            if let (Some(policy), Some(id)) = (window_policy, window_id) {
                let window = TestWindowState::new(id, policy, Instant::now());
                if state.test_window.is_some() && state.previous.is_some() {
                    drop_after = Some(old_entry.generation);
                } else {
                    state.previous = Some(old_entry);
                }
                state.test_window = Some(window.clone());
                window_for_record = Some(window);
            } else {
                drop_after = Some(old_entry.generation);
            }
            (
                Arc::clone(&entry.generation),
                drop_after,
                window_for_record,
                candidate_identity,
            )
        };
        drop(drop_after);
        self.record_promote(&candidate, window_for_record.as_ref(), candidate_identity);
        Ok(candidate)
    }

    /// Roll back the ready canary. The primary keeps serving and the canary
    /// unloads after its in-flight requests finish.
    pub fn rollback_canary(&self) -> Result<(), LoadError> {
        self.maybe_finish_test_window();
        let entry = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state.canary.take().ok_or(LoadError::NoCanary)?
        };
        drop(entry);
        self.record_rollback();
        Ok(())
    }

    fn record_health_metrics(
        &self,
        checks: u64,
        failures: u64,
        last_ms: Option<u64>,
        last_ok: Option<bool>,
    ) {
        let mut journal = self
            .journal
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        journal.health_checks = journal.health_checks.saturating_add(checks);
        journal.health_failures = journal.health_failures.saturating_add(failures);
        journal.last_health_ms = last_ms;
        journal.last_health_ok = last_ok;
    }

    fn probe_health(&self, generation: &Arc<Generation>, gate: &HealthGate) -> HealthProbeReport {
        let total = gate.attempts();
        let mut failures = 0u32;
        let mut last_ms = None;
        let mut last_detail = String::new();
        for _ in 0..total {
            let (outcome, elapsed) = probe_once(generation, gate);
            last_ms = Some(duration_ms(elapsed));
            match outcome {
                Ok(status) if (200..300).contains(&status) => {
                    let checks = u64::from(failures.saturating_add(1));
                    let failures_so_far = u64::from(failures);
                    self.record_health_metrics(checks, failures_so_far, last_ms, Some(true));
                    return HealthProbeReport {
                        attempts: failures.saturating_add(1),
                        result: Ok(()),
                    };
                }
                Ok(status) => {
                    failures = failures.saturating_add(1);
                    last_detail = format!("returned HTTP {status}");
                }
                Err(detail) => {
                    failures = failures.saturating_add(1);
                    last_detail = detail;
                }
            }
        }
        self.record_health_metrics(u64::from(total), u64::from(failures), last_ms, Some(false));
        HealthProbeReport {
            attempts: total,
            result: Err(last_detail),
        }
    }

    fn record_swap_success(
        &self,
        generation: &Arc<Generation>,
        elapsed: Duration,
        test_window: Option<&TestWindowState>,
        artifact_identity: Option<ArtifactIdentity>,
    ) {
        let summary = GenerationSummary::from_generation(generation);
        let (diff, generation_number, fingerprint_text) = {
            let mut journal = self
                .journal
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            journal.generation = journal.generation.saturating_add(1);
            journal.state = if test_window.is_some() {
                "testing"
            } else {
                "serving"
            }
            .into();
            journal.failure_reason = None;
            journal.artifact_identity = artifact_identity;
            journal.canary_artifact_identity = None;
            journal.reloads = journal.reloads.saturating_add(1);
            let diff = journal.apply_routes(&summary);
            journal.canary_generation = None;
            journal.canary_route_count = None;
            journal.canary_route_fingerprint = None;
            if let Some(window) = test_window {
                journal.start_test_window(window);
            } else {
                journal.clear_test_window();
            }
            journal.last_reload_ms = Some(duration_ms(elapsed));
            journal.last_success_unix_ms = Some(unix_ms());
            journal.push_event("reload");
            let number = journal.generation;
            let text = journal.route_fingerprint.map(hex_fingerprint);
            (diff, number, text)
        };
        self.warn_route_change(&diff, generation_number, fingerprint_text.as_deref());
    }

    fn record_canary_success(
        &self,
        generation: &Arc<Generation>,
        elapsed: Duration,
        artifact_identity: Option<ArtifactIdentity>,
    ) {
        let route_count = generation.route_count() as u64;
        let fingerprint = generation.route_fingerprint();
        let mut journal = self
            .journal
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !journal.test_window_active {
            journal.state = "canary_ready".into();
        }
        journal.failure_reason = None;
        journal.canary_artifact_identity = artifact_identity;
        journal.reloads = journal.reloads.saturating_add(1);
        journal.last_reload_ms = Some(duration_ms(elapsed));
        journal.last_success_unix_ms = Some(unix_ms());
        journal.canary_generation = Some(journal.generation.saturating_add(1));
        journal.canary_route_count = Some(route_count);
        journal.canary_route_fingerprint = fingerprint;
        journal.push_event("canary");
    }

    fn record_promote(
        &self,
        generation: &Arc<Generation>,
        test_window: Option<&TestWindowState>,
        artifact_identity: Option<ArtifactIdentity>,
    ) {
        let summary = GenerationSummary::from_generation(generation);
        let (diff, generation_number, fingerprint_text) = {
            let mut journal = self
                .journal
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            journal.generation = journal.generation.saturating_add(1);
            journal.state = if test_window.is_some() {
                "testing"
            } else {
                "serving"
            }
            .into();
            journal.failure_reason = None;
            journal.artifact_identity = artifact_identity;
            journal.canary_artifact_identity = None;
            let diff = journal.apply_routes(&summary);
            journal.canary_generation = None;
            journal.canary_route_count = None;
            journal.canary_route_fingerprint = None;
            if let Some(window) = test_window {
                journal.start_test_window(window);
            } else {
                journal.clear_test_window();
            }
            journal.last_success_unix_ms = Some(unix_ms());
            journal.push_event("promote");
            let number = journal.generation;
            let text = journal.route_fingerprint.map(hex_fingerprint);
            (diff, number, text)
        };
        self.warn_route_change(&diff, generation_number, fingerprint_text.as_deref());
    }

    fn record_rollback(&self) {
        let mut journal = self
            .journal
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        journal.state = if journal.test_window_active {
            "testing"
        } else {
            "serving"
        }
        .into();
        if !journal.test_window_active {
            journal.failure_reason = None;
        }
        journal.rollbacks = journal.rollbacks.saturating_add(1);
        journal.canary_generation = None;
        journal.canary_route_count = None;
        journal.canary_route_fingerprint = None;
        journal.canary_artifact_identity = None;
        journal.last_success_unix_ms = Some(unix_ms());
        journal.push_event("rollback");
    }

    fn record_test_window_counts(&self, window: &TestWindowState) {
        let mut journal = self
            .journal
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if journal.test_window_active && journal.test_window_id == window.id {
            journal.test_window_requests = window.requests;
            journal.test_window_failures = window.failures;
            journal.test_window_panics = window.panics;
            journal.test_window_5xx = window.server_errors;
        }
    }

    fn record_test_window_passed(&self, window: &TestWindowState) {
        let mut journal = self
            .journal
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        journal.state = "serving".into();
        journal.failure_reason = None;
        journal.test_window_id = 0;
        journal.test_window_active = false;
        journal.test_window_state = "passed".into();
        journal.test_window_requests = window.requests;
        journal.test_window_failures = window.failures;
        journal.test_window_panics = window.panics;
        journal.test_window_5xx = window.server_errors;
        journal.test_window_deadline_unix_ms = None;
        journal.last_success_unix_ms = Some(unix_ms());
        journal.push_event("test_window_passed");
    }

    fn record_test_rollback(
        &self,
        window: &TestWindowState,
        old_summary: &GenerationSummary,
        old_identity: Option<ArtifactIdentity>,
        reason: &str,
    ) {
        let message = format!("test window rollback: {reason}; restored the previous generation");
        {
            let mut journal = self
                .journal
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            journal.generation = journal.generation.saturating_add(1);
            journal.state = "quarantined".into();
            journal.failure_reason = Some(message.clone());
            journal.failures = journal.failures.saturating_add(1);
            journal.rollbacks = journal.rollbacks.saturating_add(1);
            journal.test_window_rollbacks = journal.test_window_rollbacks.saturating_add(1);
            journal.artifact_identity = old_identity;
            journal.canary_artifact_identity = None;
            journal.test_window_id = 0;
            journal.test_window_active = false;
            journal.test_window_state = "rolled_back".into();
            journal.test_window_requests = window.requests;
            journal.test_window_failures = window.failures;
            journal.test_window_panics = window.panics;
            journal.test_window_5xx = window.server_errors;
            journal.test_window_deadline_unix_ms = None;
            journal.apply_routes(old_summary);
            journal.last_success_unix_ms = Some(unix_ms());
            journal.push_event("rollback");
        }
        eprintln!("hotreload: {message}");
    }

    fn observe_test_window(&self, trial_id: u64, outcome: TestOutcome) {
        if matches!(outcome, TestOutcome::Neutral) {
            return;
        }
        let mut drop_after: Option<Arc<Generation>> = None;
        {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(window) = state.test_window.as_mut() else {
                return;
            };
            if window.id != trial_id {
                return;
            }
            window.requests = window.requests.saturating_add(1);
            let mut failure_detail = None;
            match outcome {
                TestOutcome::Ok(status) => {
                    if status >= 500 {
                        window.failures = window.failures.saturating_add(1);
                        window.server_errors = window.server_errors.saturating_add(1);
                        failure_detail = Some(format!("HTTP {status}"));
                    }
                }
                TestOutcome::Failure { panic, detail } => {
                    window.failures = window.failures.saturating_add(1);
                    if panic {
                        window.panics = window.panics.saturating_add(1);
                    }
                    failure_detail = Some(detail);
                }
                TestOutcome::Neutral => unreachable!("neutral outcomes return early"),
            }
            let rollback = window.failures >= window.failure_threshold.max(1);
            let passed =
                !rollback && window.max_requests > 0 && window.requests >= window.max_requests;
            if rollback {
                let window = state.test_window.take().expect("checked above");
                let previous = state.previous.take();
                let reason = failure_detail.unwrap_or_else(|| "test window failed".into());
                if let Some(previous) = previous {
                    let old_summary = GenerationSummary::from_generation(&previous.generation);
                    let old_identity = previous.signature;
                    let failed_candidate =
                        std::mem::replace(&mut state.current, previous.generation);
                    state.path = previous.path;
                    state.signature = old_identity;
                    self.record_test_rollback(&window, &old_summary, old_identity, &reason);
                    drop_after = Some(failed_candidate);
                } else {
                    self.record_test_window_passed(&window);
                }
            } else if passed {
                let window = state.test_window.take().expect("checked above");
                let previous = state.previous.take();
                self.record_test_window_passed(&window);
                drop_after = previous.map(|entry| entry.generation);
            } else {
                let snapshot = window.clone();
                self.record_test_window_counts(&snapshot);
            }
        }
        drop(drop_after);
    }

    fn warn_route_change(&self, diff: &RouteDiff, generation: u64, fingerprint: Option<&str>) {
        if !diff.changed {
            return;
        }
        eprintln!(
            "hotreload: route table changed at generation {generation}: fingerprint {}",
            fingerprint.unwrap_or("none")
        );
        if !diff.added.is_empty() {
            eprintln!("hotreload: routes added: {}", diff.added.join(", "));
        }
        if !diff.removed.is_empty() {
            eprintln!("hotreload: routes removed: {}", diff.removed.join(", "));
        }
    }

    fn generation_for_request(&self, request: &Request) -> (Arc<Generation>, Option<u64>) {
        let wants_canary = request
            .header("x-hotreload-canary")
            .or_else(|| request.header("x-hotspike-canary"))
            .is_some_and(|value| value == "1" || value.eq_ignore_ascii_case("true"));
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if wants_canary {
            if let Some(canary) = &state.canary {
                return (Arc::clone(&canary.generation), None);
            }
        }
        let trial_id = state.test_window.as_ref().map(|window| window.id);
        (Arc::clone(&state.current), trial_id)
    }

    /// Handle a request through a snapshot of the current generation. A
    /// request with `X-HotReload-Canary: 1` or `X-Hotspike-Canary: 1` reaches
    /// the canary while one is ready; normal traffic never does.
    ///
    /// # Requires
    ///
    /// None. Any request is accepted.
    ///
    /// # Ensures
    ///
    /// Calls [`Generation::handle`] on the generation selected by the request
    /// and the ready canary. A concurrent swap cannot change the generation
    /// that answers, and that generation stays loaded until the call returns.
    /// The result is that generation's result.
    ///
    /// # Panics
    ///
    /// Never panics in Rust; a worker panic is caught at the C-ABI boundary.
    ///
    /// # Effects
    ///
    /// Calls into the selected generation and records test-window outcomes
    /// when a window is active. The worker's own state may change.
    ///
    /// # Termination
    ///
    /// Returns when the generation's dispatch returns.
    pub fn handle(&self, request: Request) -> Result<Response, HandleError> {
        self.maybe_finish_test_window();
        let (generation, trial_id) = self.generation_for_request(&request);
        self.in_flight.fetch_add(1, Ordering::Relaxed);
        let _guard = InFlightGuard(&self.in_flight);
        let result = generation.handle(request);
        if let Some(trial_id) = trial_id {
            let outcome = match &result {
                Ok(response) => TestOutcome::Ok(response.status),
                Err(error) => test_outcome_from_error(error),
            };
            self.observe_test_window(trial_id, outcome);
        }
        result
    }
}

struct PendingGuard<'a>(&'a AtomicU64);

impl Drop for PendingGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

struct InFlightGuard<'a>(&'a AtomicU64);

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

fn test_outcome_from_error(error: &HandleError) -> TestOutcome {
    match error {
        HandleError::Codec(_) => TestOutcome::Neutral,
        HandleError::Guest(status) if *status == crate::guest::STATUS_PANIC => {
            TestOutcome::Failure {
                panic: true,
                detail: format!("worker panicked (guest status {status})"),
            }
        }
        HandleError::Guest(status) => TestOutcome::Failure {
            panic: false,
            detail: format!("worker call failed with status {status}"),
        },
        HandleError::InvalidBuffer | HandleError::StreamProtocol(_) => TestOutcome::Failure {
            panic: false,
            detail: format!("worker call failed: {error}"),
        },
    }
}

struct HealthProbeReport {
    attempts: u32,
    result: Result<(), String>,
}

fn probe_once(generation: &Arc<Generation>, gate: &HealthGate) -> (Result<u16, String>, Duration) {
    let started = Instant::now();
    let request = Request::new(gate.method.as_str(), gate.path.clone());
    let (sender, receiver) = mpsc::channel();
    let candidate = Arc::clone(generation);
    let spawned = std::thread::Builder::new()
        .name("hotreload-health".into())
        .spawn(move || {
            let result = candidate.handle(request).map(|response| response.status);
            let _ = sender.send(result);
        });
    if let Err(error) = spawned {
        return (
            Err(format!("could not start health probe thread: {error}")),
            started.elapsed(),
        );
    }
    let result = match receiver.recv_timeout(gate.timeout) {
        Ok(Ok(status)) => Ok(status),
        Ok(Err(error)) => Err(format!("worker call failed: {error}")),
        Err(RecvTimeoutError::Timeout) => Err(format!(
            "no response within {} ms",
            duration_ms(gate.timeout)
        )),
        Err(RecvTimeoutError::Disconnected) => {
            Err("health probe thread stopped without a result".into())
        }
    };
    (result, started.elapsed())
}

fn duration_ms(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

fn unix_ms() -> u64 {
    u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis(),
    )
    .unwrap_or(u64::MAX)
}

fn hex_fingerprint(fingerprint: u64) -> String {
    format!("{fingerprint:016x}")
}

impl GenerationSource for Reloader {
    fn handle(&self, request: Request) -> Result<Response, HandleError> {
        Reloader::handle(self, request)
    }

    fn dispatch_stream(
        &self,
        request: Request,
        mut emit: Box<dyn FnMut(StreamEvent) -> bool + Send>,
    ) -> Result<(), HandleError> {
        self.maybe_finish_test_window();
        let (generation, trial_id) = self.generation_for_request(&request);
        self.in_flight.fetch_add(1, Ordering::Relaxed);
        let _guard = InFlightGuard(&self.in_flight);
        let mut head_status: Option<u16> = None;
        let mut head_failure_recorded = false;
        let result = generation.dispatch_stream(
            request,
            Box::new(|event| {
                if let StreamEvent::Head(head) = &event {
                    head_status = Some(head.status);
                    if let Some(trial_id) = trial_id {
                        if head.status >= 500 && !head_failure_recorded {
                            head_failure_recorded = true;
                            self.observe_test_window(trial_id, TestOutcome::Ok(head.status));
                        }
                    }
                }
                emit(event)
            }),
        );
        if let Some(trial_id) = trial_id {
            if !head_failure_recorded {
                let outcome = match &result {
                    Ok(()) => match head_status {
                        Some(status) => TestOutcome::Ok(status),
                        None => TestOutcome::Neutral,
                    },
                    Err(error) => test_outcome_from_error(error),
                };
                self.observe_test_window(trial_id, outcome);
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_gate_validation_accepts_get_and_head_only() {
        assert_eq!(HealthMethod::parse("get").unwrap(), HealthMethod::Get);
        assert_eq!(HealthMethod::parse("HEAD").unwrap(), HealthMethod::Head);
        assert!(HealthMethod::parse("POST")
            .unwrap_err()
            .contains("GET or HEAD"));
        assert!(HealthGate::get("health").is_err());
        assert!(HealthGate::new(HealthMethod::Get, "/health", Duration::ZERO, 0).is_err());
        let gate = HealthGate::new(
            HealthMethod::Head,
            "/health?deep=1",
            Duration::from_millis(25),
            2,
        )
        .unwrap();
        assert_eq!(gate.attempts(), 3);
    }

    #[test]
    fn default_policy_is_the_old_swap_behavior() {
        let policy = ReloadPolicy::default();
        assert!(policy.health.is_none());
        assert!(!policy.canary);
        assert_eq!(policy.max_generations, DEFAULT_MAX_GENERATIONS);
        assert_eq!(policy.drain_warn, DEFAULT_DRAIN_WARN);
        assert_eq!(policy.drain_kill, DEFAULT_DRAIN_KILL);
    }
}
