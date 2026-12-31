//! Framework-neutral hot-reload safeguards (roadmap card R04).
//!
//! These types are the generic-host contract for the six safeguards that
//! started in the hotspike experiment: a versioned status/journal schema,
//! health-gated swap, canary promote/rollback, route fingerprinting, migration
//! telemetry with a destructive-migration fence, and drain/load bounds.
//! They do not depend on iron's database or web layer.

use std::collections::VecDeque;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::manifest::{Route, WorkerManifest};

/// Schema version of the status/journal document.
pub const JOURNAL_SCHEMA_VERSION: u32 = 1;
/// Maximum recent events kept by the journal.
pub const JOURNAL_HISTORY_LIMIT: usize = 32;

/// A named safeguard failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SafeguardError {
    /// The health method is not the read-only `GET` or `HEAD`.
    InvalidHealthMethod(String),
    /// The health path is empty or does not begin with `/`.
    InvalidHealthPath(String),
    /// A timeout or retry value is invalid.
    InvalidHealthSetting(&'static str),
    /// A destructive migration was blocked by the fence.
    DestructiveMigration(String),
    /// The generation cap refused a new load.
    GenerationCapReached { limit: u64 },
    /// No canary is ready for promotion or rollback.
    NoCanary,
    /// A canary health check failed, so the primary keeps serving.
    CanaryHealthFailed { reason: String },
    /// A test-window policy is invalid.
    InvalidTestWindow(String),
}

impl fmt::Display for SafeguardError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SafeguardError::InvalidHealthMethod(method) => {
                write!(
                    formatter,
                    "health method {method:?} is not read-only; use GET or HEAD"
                )
            }
            SafeguardError::InvalidHealthPath(path) => {
                write!(
                    formatter,
                    "health path {path:?} must begin with / and contain no spaces"
                )
            }
            SafeguardError::InvalidHealthSetting(name) => {
                write!(formatter, "invalid health setting {name}")
            }
            SafeguardError::DestructiveMigration(name) => {
                write!(
                    formatter,
                    "destructive migration {name:?} blocked by the fence"
                )
            }
            SafeguardError::GenerationCapReached { limit } => {
                write!(
                    formatter,
                    "generation cap {limit} reached; restart the host"
                )
            }
            SafeguardError::NoCanary => write!(formatter, "no canary generation is ready"),
            SafeguardError::CanaryHealthFailed { reason } => {
                write!(formatter, "canary health check failed: {reason}")
            }
            SafeguardError::InvalidTestWindow(reason) => {
                write!(formatter, "invalid test window: {reason}")
            }
        }
    }
}

impl std::error::Error for SafeguardError {}

/// Configurable read-only health gate for candidates and canary promotion.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthGate {
    /// `GET` or `HEAD`.
    pub method: String,
    /// Path beginning with `/`.
    pub path: String,
    /// Per-attempt timeout in milliseconds; must be greater than zero.
    pub timeout_ms: u64,
    /// Extra attempts after the first failure.
    pub retries: u32,
}

impl HealthGate {
    /// Build a validated health gate.
    pub fn new(method: impl Into<String>, path: impl Into<String>) -> Result<Self, SafeguardError> {
        let gate = HealthGate {
            method: method.into(),
            path: path.into(),
            timeout_ms: 2_000,
            retries: 0,
        };
        gate.validate()?;
        Ok(gate)
    }

    /// Validate every field.
    pub fn validate(&self) -> Result<(), SafeguardError> {
        if self.method != "GET" && self.method != "HEAD" {
            return Err(SafeguardError::InvalidHealthMethod(self.method.clone()));
        }
        if !self.path.starts_with('/') || self.path.chars().any(char::is_whitespace) {
            return Err(SafeguardError::InvalidHealthPath(self.path.clone()));
        }
        if self.timeout_ms == 0 {
            return Err(SafeguardError::InvalidHealthSetting("timeout_ms"));
        }
        Ok(())
    }

    /// Set the per-attempt timeout.
    pub fn with_timeout(mut self, timeout_ms: u64) -> Result<Self, SafeguardError> {
        if timeout_ms == 0 {
            return Err(SafeguardError::InvalidHealthSetting("timeout_ms"));
        }
        self.timeout_ms = timeout_ms;
        Ok(self)
    }

    /// Set the retry count.
    pub fn with_retries(mut self, retries: u32) -> Self {
        self.retries = retries;
        self
    }

    /// Run the health probe. Only a 2xx response passes. A timeout error or a
    /// non-2xx status is retried up to `retries` times; the gate fails closed
    /// when every attempt fails.
    pub fn check(&self, mut probe: impl FnMut(&str, &str) -> Result<u16, String>) -> HealthReport {
        let attempts = self.retries.saturating_add(1);
        let mut failures = 0;
        let mut last_status = None;
        let mut last_error = None;
        for _ in 0..attempts {
            match probe(&self.method, &self.path) {
                Ok(status) if (200..300).contains(&status) => {
                    return HealthReport {
                        ok: true,
                        method: self.method.clone(),
                        path: self.path.clone(),
                        attempts: failures + 1,
                        failures,
                        last_status: Some(status),
                        last_error: None,
                    };
                }
                Ok(status) => {
                    failures += 1;
                    last_status = Some(status);
                    last_error = Some(format!("status {status}"));
                }
                Err(error) => {
                    failures += 1;
                    last_status = None;
                    last_error = Some(error);
                }
            }
        }
        HealthReport {
            ok: false,
            method: self.method.clone(),
            path: self.path.clone(),
            attempts,
            failures,
            last_status,
            last_error,
        }
    }
}

/// Result of one health-gate run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthReport {
    /// True only for a 2xx response.
    pub ok: bool,
    /// Method probed.
    pub method: String,
    /// Path probed.
    pub path: String,
    /// Total attempts made.
    pub attempts: u32,
    /// Failed attempts made.
    pub failures: u32,
    /// Status of the last response, when one arrived.
    pub last_status: Option<u16>,
    /// Error or status text of the last failure.
    pub last_error: Option<String>,
}

/// Route listing, stable fingerprint and change summary for the primary.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteState {
    /// Sorted `METHOD /path` lines.
    pub routes: Vec<String>,
    /// Unique sorted paths.
    pub route_paths: Vec<String>,
    /// Route count.
    pub route_count: usize,
    /// Stable fingerprint of `routes`, when a manifest exists.
    pub route_fingerprint: Option<String>,
    /// Whether the route listing changed since the previous update.
    pub route_changed: bool,
    /// Routes added since the previous update.
    pub routes_added: Vec<String>,
    /// Routes removed since the previous update.
    pub routes_removed: Vec<String>,
    /// Non-fatal warnings for removed or changed routes.
    pub warnings: Vec<String>,
}

/// FNV-1a 64-bit fingerprint of the sorted route listing.
pub fn route_fingerprint(routes: &[String]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for line in routes {
        for byte in line.bytes().chain(std::iter::once(b'\n')) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash
}

impl RouteState {
    /// Build the initial route state from an optional manifest.
    pub fn from_manifest(manifest: Option<&WorkerManifest>) -> Self {
        let mut state = RouteState::default();
        state.record(manifest);
        state.route_changed = false;
        state.routes_added.clear();
        state.routes_removed.clear();
        state.warnings.clear();
        state
    }

    /// Replace the route listing and return the change since the last update.
    pub fn record(&mut self, manifest: Option<&WorkerManifest>) -> RouteState {
        let previous = self.routes.clone();
        let (routes, route_paths, route_fingerprint) = match manifest {
            Some(manifest) => {
                let mut routes: Vec<String> = manifest
                    .routes
                    .iter()
                    .map(|route: &Route| format!("{} {}", route.method, route.path))
                    .collect();
                routes.sort();
                routes.dedup();
                let fingerprint = format!("{:016x}", route_fingerprint(&routes));
                (routes, manifest.status_paths(), Some(fingerprint))
            }
            None => (Vec::new(), Vec::new(), None),
        };
        self.routes_added = routes
            .iter()
            .filter(|line| !previous.contains(line))
            .cloned()
            .collect();
        self.routes_removed = previous
            .iter()
            .filter(|line| !routes.contains(line))
            .cloned()
            .collect();
        self.route_changed = !self.routes_added.is_empty() || !self.routes_removed.is_empty();
        self.warnings = self
            .routes_removed
            .iter()
            .map(|line| format!("hotreload: warning: route removed: {line}"))
            .collect();
        self.route_count = routes.len();
        self.routes = routes;
        self.route_paths = route_paths;
        self.route_fingerprint = route_fingerprint;
        self.clone()
    }

    /// Update from the next manifest.
    pub fn update(&mut self, manifest: Option<&WorkerManifest>) -> RouteState {
        self.record(manifest)
    }
}

/// Result of applying a migration list.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationUpdate {
    /// Full applied migration names in order.
    pub applied: Vec<String>,
    /// Names newly applied in this update.
    pub newly_applied: Vec<String>,
    /// Names already applied before this update.
    pub skipped: Vec<String>,
}

/// Framework-neutral migration ledger with a destructive-migration fence.
///
/// A migration name is treated as destructive when it starts with `!`, or
/// with `destructive:` or `drop:` (case-insensitive). The fence refuses the
/// update unless `allow_destructive` is set before anything is recorded.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationLedger {
    applied: Vec<String>,
    allow_destructive: bool,
}

impl MigrationLedger {
    /// Create a fence that blocks destructive migrations by default.
    pub fn new(allow_destructive: bool) -> Self {
        MigrationLedger {
            applied: Vec::new(),
            allow_destructive,
        }
    }

    /// Applied migration names.
    pub fn applied(&self) -> &[String] {
        &self.applied
    }

    /// Whether destructive migrations are allowed.
    pub fn allows_destructive(&self) -> bool {
        self.allow_destructive
    }

    /// Apply migration names, blocking destructive names unless allowed.
    pub fn apply(&mut self, names: &[String]) -> Result<MigrationUpdate, SafeguardError> {
        if !self.allow_destructive {
            if let Some(name) = names.iter().find(|name| is_destructive_migration(name)) {
                return Err(SafeguardError::DestructiveMigration(name.clone()));
            }
        }
        let mut newly_applied = Vec::new();
        let mut skipped = Vec::new();
        for name in names {
            if self.applied.contains(name) {
                skipped.push(name.clone());
            } else {
                self.applied.push(name.clone());
                newly_applied.push(name.clone());
            }
        }
        Ok(MigrationUpdate {
            applied: self.applied.clone(),
            newly_applied,
            skipped,
        })
    }
}

/// Whether a migration name asks for a destructive change.
pub fn is_destructive_migration(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    name.starts_with('!')
        || lower.starts_with("destructive:")
        || lower.starts_with("drop:")
        || lower.starts_with("delete:")
}

/// One ready canary generation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanaryGeneration {
    /// Candidate generation number.
    pub generation: u64,
    /// Candidate route fingerprint.
    pub route_fingerprint: Option<String>,
    /// Whether the candidate passed its last health check.
    pub healthy: bool,
}

/// Canary state: the primary serves normal traffic while one candidate waits.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanaryState {
    /// Generation that serves normal traffic.
    pub primary: u64,
    /// Ready canary, isolated from normal traffic until promotion.
    pub canary: Option<CanaryGeneration>,
    /// Number of rolled-back canaries.
    pub rollbacks: u64,
}

impl CanaryState {
    /// Create a state with an initial primary generation.
    pub fn new(primary: u64) -> Self {
        CanaryState {
            primary,
            canary: None,
            rollbacks: 0,
        }
    }

    /// Load a candidate as a canary without changing normal traffic.
    pub fn load(
        &mut self,
        generation: u64,
        route_fingerprint: Option<String>,
        healthy: bool,
    ) -> u64 {
        let assigned = self.primary.saturating_add(1).max(generation);
        self.canary = Some(CanaryGeneration {
            generation: assigned,
            route_fingerprint,
            healthy,
        });
        assigned
    }

    /// The generation that serves normal traffic. A canary is not included.
    pub fn serves(&self) -> u64 {
        self.primary
    }

    /// Whether a canary is ready.
    pub fn is_ready(&self) -> bool {
        self.canary.is_some()
    }

    /// Promote the canary after a passing health check. A failed check keeps
    /// the primary serving and leaves the canary ready for a retry or rollback.
    pub fn promote(&mut self, health: &HealthReport) -> Result<u64, SafeguardError> {
        let Some(canary) = self.canary.clone() else {
            return Err(SafeguardError::NoCanary);
        };
        if !health.ok {
            return Err(SafeguardError::CanaryHealthFailed {
                reason: health
                    .last_error
                    .clone()
                    .unwrap_or_else(|| "health check failed".to_string()),
            });
        }
        self.primary = canary.generation;
        self.canary = None;
        Ok(self.primary)
    }

    /// Roll back the ready canary. The candidate is returned so the host can
    /// drain and unload it; normal traffic keeps the primary.
    pub fn rollback(&mut self) -> Result<CanaryGeneration, SafeguardError> {
        let Some(canary) = self.canary.take() else {
            return Err(SafeguardError::NoCanary);
        };
        self.rollbacks = self.rollbacks.saturating_add(1);
        Ok(canary)
    }
}

/// Action for the drain watchdog.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DrainAction {
    /// No old generation is pinned.
    Clear,
    /// Old generation is draining, below the warning threshold.
    Continue,
    /// Old generation passed the warning threshold; warn once.
    Warn,
    /// Old generation passed the kill threshold; exit for restart.
    Kill,
}

/// Bounded drain watchdog for pinned old generations.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DrainTracker {
    /// Warn once after this many milliseconds pinned.
    pub warn_ms: u64,
    /// Request restart after this many milliseconds; zero disables.
    pub kill_ms: u64,
    pinned_since_ms: Option<u64>,
    warned: bool,
}

impl Default for DrainTracker {
    fn default() -> Self {
        DrainTracker::new(10_000, 120_000)
    }
}

impl DrainTracker {
    /// Create a tracker with millisecond bounds.
    pub fn new(warn_ms: u64, kill_ms: u64) -> Self {
        DrainTracker {
            warn_ms,
            kill_ms,
            pinned_since_ms: None,
            warned: false,
        }
    }

    /// Current drain state name for status.
    pub fn state_name(&self) -> &'static str {
        if self.pinned_since_ms.is_none() {
            "clear"
        } else if self.warned {
            "warning"
        } else {
            "draining"
        }
    }

    /// Check the drain state at `now_ms` with `in_flight` pinned requests.
    pub fn check(&mut self, now_ms: u64, in_flight: u64) -> DrainAction {
        if in_flight == 0 {
            self.pinned_since_ms = None;
            self.warned = false;
            return DrainAction::Clear;
        }
        let since = *self.pinned_since_ms.get_or_insert(now_ms);
        let elapsed = now_ms.saturating_sub(since);
        if self.kill_ms > 0 && elapsed >= self.kill_ms {
            return DrainAction::Kill;
        }
        if !self.warned && elapsed >= self.warn_ms {
            self.warned = true;
            return DrainAction::Warn;
        }
        DrainAction::Continue
    }
}

/// Loaded-generation counter with an optional cap. Zero means unlimited.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GenerationLimiter {
    /// Loaded generation images so far, including failed and canary loads.
    pub loaded: u64,
    /// Maximum loaded generations; zero means unlimited.
    pub max: u64,
}

impl GenerationLimiter {
    /// Create a limiter with a maximum (zero disables the cap).
    pub fn new(max: u64) -> Self {
        GenerationLimiter { loaded: 0, max }
    }

    /// Admit one new load or refuse when the cap is reached. A refusal does not
    /// unload the primary or increment the loaded count.
    pub fn admit(&mut self) -> Result<u64, SafeguardError> {
        if self.max > 0 && self.loaded >= self.max {
            return Err(SafeguardError::GenerationCapReached { limit: self.max });
        }
        self.loaded = self.loaded.saturating_add(1);
        Ok(self.loaded)
    }

    /// Live count for status: primary plus a ready canary plus pinned olds.
    pub fn live_generations(pins: u64, canary_ready: bool) -> u64 {
        1_u64
            .saturating_add(u64::from(canary_ready))
            .saturating_add(pins)
    }
}

/// Default test-window duration in milliseconds.
pub const DEFAULT_TEST_WINDOW_MS: u64 = 5_000;
/// Default maximum requests in a test window.
pub const DEFAULT_TEST_WINDOW_REQUESTS: u64 = 10;
/// Default failure threshold before rollback.
pub const DEFAULT_TEST_WINDOW_FAILURES: u32 = 1;

/// Policy for the opt-in post-swap test window and automatic rollback.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestWindowPolicy {
    /// Time limit in milliseconds; zero means no time limit.
    pub duration_ms: u64,
    /// Request limit; zero means no request limit.
    pub max_requests: u64,
    /// Number of failed responses or panics that triggers rollback.
    pub failure_threshold: u32,
}

impl Default for TestWindowPolicy {
    fn default() -> Self {
        TestWindowPolicy {
            duration_ms: DEFAULT_TEST_WINDOW_MS,
            max_requests: DEFAULT_TEST_WINDOW_REQUESTS,
            failure_threshold: DEFAULT_TEST_WINDOW_FAILURES,
        }
    }
}

impl TestWindowPolicy {
    /// Validate a policy. A window needs a time limit or a request limit.
    pub fn new(
        duration_ms: u64,
        max_requests: u64,
        failure_threshold: u32,
    ) -> Result<Self, SafeguardError> {
        if duration_ms == 0 && max_requests == 0 {
            return Err(SafeguardError::InvalidTestWindow(
                "a test window needs a duration or a request limit".to_string(),
            ));
        }
        if failure_threshold == 0 {
            return Err(SafeguardError::InvalidTestWindow(
                "failure threshold must be at least 1".to_string(),
            ));
        }
        Ok(TestWindowPolicy {
            duration_ms,
            max_requests,
            failure_threshold,
        })
    }

    /// Set the time limit in milliseconds.
    pub fn with_duration_ms(mut self, duration_ms: u64) -> Self {
        self.duration_ms = duration_ms;
        self
    }

    /// Set the request limit.
    pub fn with_max_requests(mut self, max_requests: u64) -> Self {
        self.max_requests = max_requests;
        self
    }

    /// Set the failure threshold.
    pub fn with_failure_threshold(mut self, failure_threshold: u32) -> Self {
        self.failure_threshold = failure_threshold;
        self
    }
}

/// Snapshot of the test window for status and the journal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestWindowStatus {
    /// Whether the window is active.
    pub active: bool,
    /// `idle`, `testing`, `passed` or `rolled_back`.
    pub state: String,
    /// Candidate generation under test.
    pub candidate_generation: u64,
    /// Previous good generation kept ready during the window.
    pub previous_generation: Option<u64>,
    /// Requests seen during the window.
    pub requests: u64,
    /// Failures seen during the window.
    pub failures: u32,
    /// Panics seen during the window.
    pub panics: u32,
    /// 5xx responses seen during the window.
    pub server_errors: u64,
    /// Policy limits.
    pub failure_threshold: u32,
    /// Policy request limit.
    pub max_requests: u64,
    /// Policy time limit in milliseconds.
    pub duration_ms: u64,
    /// Total automatic rollbacks.
    pub rollbacks: u64,
    /// Reason for the last rollback.
    pub last_reason: Option<String>,
    /// Recent test-window events.
    pub events: Vec<String>,
}

/// One journal event.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalEvent {
    /// Monotonic event sequence.
    pub sequence: u64,
    /// Event kind such as `startup`, `reload`, `canary`, `promote`, `rollback`.
    pub kind: String,
    /// Published generation at the event.
    pub generation: u64,
    /// Host state at the event.
    pub state: String,
    /// Failure reason, when present.
    pub failure_reason: Option<String>,
    /// Health result, when a probe ran.
    pub health_ok: Option<bool>,
    /// Route fingerprint at the event.
    pub route_fingerprint: Option<String>,
    /// Whether the route table changed.
    pub route_changed: bool,
}

/// Versioned status and journal schema for the generic host.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostJournal {
    /// Schema version; additive fields keep this at 1.
    pub schema_version: u32,
    /// Published primary generation.
    pub generation: u64,
    /// Host state: `serving`, `building`, `loading`, `canary_ready`,
    /// `quarantined`, `failed`, `restart_required`.
    pub state: String,
    /// Last failure or quarantine reason.
    pub failure_reason: Option<String>,
    /// Alias of `failure_reason`.
    pub last_error: Option<String>,
    /// Last health result.
    pub last_health_ok: Option<bool>,
    /// Health probes attempted.
    pub health_checks: u64,
    /// Health probes that failed.
    pub health_failures: u64,
    /// Fixed artifact identity of the serving generation, when readable.
    #[serde(default)]
    pub artifact_identity: Option<String>,
    /// Route fingerprint.
    pub route_fingerprint: Option<String>,
    /// Route count.
    pub route_count: usize,
    /// Route listing.
    pub routes: Vec<String>,
    /// Route paths for browser scoping.
    pub route_paths: Vec<String>,
    /// Whether the routes changed.
    pub route_changed: bool,
    /// Removed routes since the previous swap.
    pub routes_removed: Vec<String>,
    /// Applied migration names.
    pub migrations_applied: Vec<String>,
    /// Last applied migration names in this update.
    pub migrations: Vec<String>,
    /// Loaded generation images.
    pub loaded_generations: u64,
    /// Generation cap, zero means unlimited.
    pub max_generations: u64,
    /// In-flight request pins.
    pub in_flight: u64,
    /// In-flight calls cancelled by the host.
    pub cancelled_calls: u64,
    /// Drain state name.
    pub drain_state: String,
    /// Whether canary mode is enabled.
    pub canary_mode: bool,
    /// Whether a canary is ready.
    pub canary_ready: bool,
    /// Ready canary generation.
    pub canary_generation: Option<u64>,
    /// Successful reloads.
    pub reloads: u64,
    /// Failed reloads or health gates.
    pub failures: u64,
    /// Canary rollbacks.
    pub rollbacks: u64,
    /// Bounded recent events, oldest first.
    pub events: VecDeque<JournalEvent>,
}

impl HostJournal {
    /// Create a journal at generation zero.
    pub fn new(max_generations: u64) -> Self {
        HostJournal {
            schema_version: JOURNAL_SCHEMA_VERSION,
            generation: 0,
            state: "serving".to_string(),
            failure_reason: None,
            last_error: None,
            artifact_identity: None,
            last_health_ok: None,
            health_checks: 0,
            health_failures: 0,
            route_fingerprint: None,
            route_count: 0,
            routes: Vec::new(),
            route_paths: Vec::new(),
            route_changed: false,
            routes_removed: Vec::new(),
            migrations_applied: Vec::new(),
            migrations: Vec::new(),
            loaded_generations: 0,
            max_generations,
            in_flight: 0,
            cancelled_calls: 0,
            drain_state: "clear".to_string(),
            canary_mode: false,
            canary_ready: false,
            canary_generation: None,
            reloads: 0,
            failures: 0,
            rollbacks: 0,
            events: VecDeque::new(),
        }
    }

    /// Record one event, keeping only the newest bounded slice.
    pub fn record_event(&mut self, kind: &str, state: &str, failure: Option<String>) {
        if failure.is_some() {
            self.failures = self.failures.saturating_add(1);
        }
        self.state = state.to_string();
        self.failure_reason = failure.clone();
        self.last_error = failure;
        let sequence = self
            .events
            .back()
            .map(|event| event.sequence.saturating_add(1))
            .unwrap_or(1);
        self.events.push_back(JournalEvent {
            sequence,
            kind: kind.to_string(),
            generation: self.generation,
            state: state.to_string(),
            failure_reason: self.failure_reason.clone(),
            health_ok: self.last_health_ok,
            route_fingerprint: self.route_fingerprint.clone(),
            route_changed: self.route_changed,
        });
        while self.events.len() > JOURNAL_HISTORY_LIMIT {
            self.events.pop_front();
        }
    }

    /// Merge a health report into the journal.
    pub fn record_health(&mut self, report: &HealthReport) {
        self.health_checks = self
            .health_checks
            .saturating_add(u64::from(report.attempts));
        self.health_failures = self
            .health_failures
            .saturating_add(u64::from(report.failures));
        self.last_health_ok = Some(report.ok);
    }

    /// Record the fixed artifact identity of the serving generation.
    pub fn record_artifact(&mut self, identity: Option<String>) {
        self.artifact_identity = identity;
    }

    /// Merge route state into the journal.
    pub fn record_routes(&mut self, state: &RouteState) {
        self.route_fingerprint = state.route_fingerprint.clone();
        self.route_count = state.route_count;
        self.routes = state.routes.clone();
        self.route_paths = state.route_paths.clone();
        self.route_changed = state.route_changed;
        self.routes_removed = state.routes_removed.clone();
    }

    /// Merge a migration update into the journal.
    pub fn record_migrations(&mut self, update: &MigrationUpdate) {
        self.migrations_applied = update.applied.clone();
        self.migrations = update.newly_applied.clone();
    }

    /// Record cancelled in-flight worker calls.
    pub fn record_cancelled(&mut self, count: u64) {
        self.cancelled_calls = count;
    }

    /// Merge load, pin, drain and canary state into the journal.
    pub fn record_runtime(
        &mut self,
        limiter: &GenerationLimiter,
        in_flight: u64,
        drain: &DrainTracker,
        canary: &CanaryState,
        canary_mode: bool,
    ) {
        self.loaded_generations = limiter.loaded;
        self.max_generations = limiter.max;
        self.in_flight = in_flight;
        self.drain_state = drain.state_name().to_string();
        self.canary_mode = canary_mode;
        self.canary_ready = canary.is_ready();
        self.canary_generation = canary.canary.as_ref().map(|canary| canary.generation);
        self.rollbacks = canary.rollbacks;
    }

    /// Serialize the journal as JSON.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_string())
    }

    /// Convert the journal to a JSON value for status embedding.
    pub fn to_value(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or(serde_json::Value::Null)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{Health, Route, WorkerManifest};

    fn manifest(routes: &[(&str, &str)]) -> WorkerManifest {
        WorkerManifest {
            schema_version: 1,
            routes: routes
                .iter()
                .map(|(method, path)| Route {
                    method: (*method).to_string(),
                    path: (*path).to_string(),
                })
                .collect(),
            health: Some(Health {
                method: "GET".to_string(),
                path: "/health".to_string(),
            }),
            migrations: vec!["0001_init".to_string()],
            capabilities: vec!["stream".to_string()],
        }
    }

    #[test]
    fn health_gate_accepts_2xx_and_fails_closed_after_retries() {
        let gate = HealthGate::new("GET", "/health").unwrap().with_retries(2);
        let mut calls = 0;
        let report = gate.check(|method, path| {
            calls += 1;
            assert_eq!((method, path), ("GET", "/health"));
            Ok(204)
        });
        assert!(report.ok);
        assert_eq!(report.attempts, 1);
        assert_eq!(calls, 1);

        let mut calls = 0;
        let report = gate.check(|_, _| {
            calls += 1;
            if calls < 2 {
                Err("timeout".to_string())
            } else {
                Ok(200)
            }
        });
        assert!(report.ok);
        assert_eq!(report.attempts, 2);
        assert_eq!(report.failures, 1);

        let mut calls = 0;
        let report = gate.check(|_, _| {
            calls += 1;
            Ok(503)
        });
        assert!(!report.ok);
        assert_eq!(report.attempts, 3);
        assert_eq!(report.failures, 3);
        assert_eq!(report.last_status, Some(503));
        assert!(report.last_error.unwrap().contains("503"));

        assert_eq!(
            HealthGate::new("POST", "/health").unwrap_err(),
            SafeguardError::InvalidHealthMethod("POST".into())
        );
        assert!(matches!(
            HealthGate::new("GET", "health"),
            Err(SafeguardError::InvalidHealthPath(_))
        ));
        assert!(matches!(
            HealthGate::new("GET", "/health").unwrap().with_timeout(0),
            Err(SafeguardError::InvalidHealthSetting("timeout_ms"))
        ));
    }

    #[test]
    fn canary_is_isolated_then_promotes_or_rolls_back() {
        let mut state = CanaryState::new(1);
        let assigned = state.load(2, Some("abc".into()), true);
        assert_eq!(assigned, 2);
        assert_eq!(state.serves(), 1);
        assert!(state.is_ready());

        let failed = HealthReport {
            ok: false,
            method: "GET".into(),
            path: "/health".into(),
            attempts: 1,
            failures: 1,
            last_status: Some(503),
            last_error: Some("status 503".into()),
        };
        assert_eq!(
            state.promote(&failed),
            Err(SafeguardError::CanaryHealthFailed {
                reason: "status 503".into()
            })
        );
        assert_eq!(state.serves(), 1);
        assert!(state.is_ready(), "failed promotion keeps the canary ready");

        let rolled_back = state.rollback().unwrap();
        assert_eq!(rolled_back.generation, 2);
        assert_eq!(state.serves(), 1);
        assert_eq!(state.rollbacks, 1);
        assert!(!state.is_ready());
        assert_eq!(state.rollback(), Err(SafeguardError::NoCanary));
        assert_eq!(state.promote(&failed), Err(SafeguardError::NoCanary));

        let passed = HealthReport {
            ok: true,
            method: "GET".into(),
            path: "/health".into(),
            attempts: 1,
            failures: 0,
            last_status: Some(200),
            last_error: None,
        };
        let assigned = state.load(2, None, true);
        assert_eq!(state.promote(&passed), Ok(assigned));
        assert_eq!(state.serves(), assigned);
        assert!(!state.is_ready());
    }

    #[test]
    fn route_fingerprint_reports_added_removed_and_unchanged_routes() {
        let first = manifest(&[("GET", "/"), ("POST", "/submit")]);
        let mut state = RouteState::from_manifest(Some(&first));
        assert_eq!(state.route_count, 2);
        assert_eq!(state.route_paths, vec!["/", "/health", "/submit"]);
        assert!(state.route_fingerprint.is_some());
        assert!(!state.route_changed);

        let same = state.update(Some(&first));
        assert!(!same.route_changed);
        assert!(same.routes_added.is_empty());
        assert!(same.routes_removed.is_empty());

        let second = manifest(&[("GET", "/"), ("GET", "/new")]);
        let changed = state.update(Some(&second));
        assert!(changed.route_changed);
        assert_eq!(changed.routes_added, vec!["GET /new"]);
        assert_eq!(changed.routes_removed, vec!["POST /submit"]);
        assert_eq!(
            changed.warnings,
            vec!["hotreload: warning: route removed: POST /submit"]
        );
        assert_ne!(
            route_fingerprint(&changed.routes),
            route_fingerprint(&same.routes)
        );
        let none = state.update(None);
        assert!(none.route_fingerprint.is_none());
        assert_eq!(none.route_count, 0);
    }

    #[test]
    fn migration_ledger_records_telemetry_and_blocks_destructive_names() {
        let mut ledger = MigrationLedger::new(false);
        let update = ledger
            .apply(&["0001_init".into(), "0002_mail".into()])
            .unwrap();
        assert_eq!(update.newly_applied, vec!["0001_init", "0002_mail"]);
        let repeated = ledger.apply(&["0001_init".into()]).unwrap();
        assert_eq!(repeated.newly_applied, Vec::<String>::new());
        assert_eq!(repeated.skipped, vec!["0001_init"]);

        let before = ledger.applied().to_vec();
        let blocked = ledger.apply(&["0003_ok".into(), "drop:users".into()]);
        assert_eq!(
            blocked,
            Err(SafeguardError::DestructiveMigration("drop:users".into()))
        );
        assert_eq!(ledger.applied(), before.as_slice());
        assert!(is_destructive_migration("destructive:reset"));
        assert!(is_destructive_migration("!reset"));
        assert!(!is_destructive_migration("0003_ok"));

        let mut allowed = MigrationLedger::new(true);
        assert!(allowed.apply(&["drop:users".into()]).is_ok());
    }

    #[test]
    fn drain_watchdog_warns_once_kills_on_timeout_and_clears() {
        let mut drain = DrainTracker::new(100, 500);
        assert_eq!(drain.check(0, 0), DrainAction::Clear);
        assert_eq!(drain.check(0, 1), DrainAction::Continue);
        assert_eq!(drain.check(50, 1), DrainAction::Continue);
        assert_eq!(drain.check(100, 1), DrainAction::Warn);
        assert_eq!(drain.state_name(), "warning");
        assert_eq!(
            drain.check(120, 1),
            DrainAction::Continue,
            "warn fires once"
        );
        assert_eq!(drain.check(500, 1), DrainAction::Kill);
        assert_eq!(drain.check(600, 0), DrainAction::Clear);
        assert_eq!(drain.state_name(), "clear");

        let mut disabled = DrainTracker::new(100, 0);
        assert_eq!(disabled.check(0, 1), DrainAction::Continue);
        assert_eq!(disabled.check(100, 1), DrainAction::Warn);
        assert_eq!(disabled.check(10_000, 1), DrainAction::Continue);
    }

    #[test]
    fn generation_cap_admits_until_limit_then_refuses_without_unloading() {
        let mut limiter = GenerationLimiter::new(2);
        assert_eq!(limiter.admit(), Ok(1));
        assert_eq!(limiter.admit(), Ok(2));
        assert_eq!(
            limiter.admit(),
            Err(SafeguardError::GenerationCapReached { limit: 2 })
        );
        assert_eq!(limiter.loaded, 2);
        assert_eq!(GenerationLimiter::live_generations(1, true), 3);

        let mut unlimited = GenerationLimiter::new(0);
        for expected in 1..=5 {
            assert_eq!(unlimited.admit(), Ok(expected));
        }
    }

    #[test]
    fn journal_schema_covers_status_fields_and_bounds_events() {
        let mut journal = HostJournal::new(8);
        assert_eq!(journal.schema_version, JOURNAL_SCHEMA_VERSION);
        assert!(journal.last_error.is_none());
        journal.generation = 2;
        journal.record_health(&HealthReport {
            ok: true,
            method: "GET".into(),
            path: "/health".into(),
            attempts: 1,
            failures: 0,
            last_status: Some(200),
            last_error: None,
        });
        let first = manifest(&[("GET", "/")]);
        let mut routes = RouteState::from_manifest(Some(&first));
        let changed = routes.update(Some(&manifest(&[("GET", "/next")])));
        journal.record_routes(&changed);
        let mut ledger = MigrationLedger::new(false);
        let update = ledger.apply(&["0001_init".into()]).unwrap();
        journal.record_migrations(&update);
        let mut limiter = GenerationLimiter::new(8);
        limiter.admit().unwrap();
        let mut drain = DrainTracker::new(10, 100);
        drain.check(0, 1);
        let mut canary = CanaryState::new(1);
        canary.load(2, None, true);
        journal.record_runtime(&limiter, 1, &drain, &canary, true);
        for index in 0..40 {
            journal.record_event(
                if index % 2 == 0 { "reload" } else { "failure" },
                "serving",
                if index % 2 == 1 {
                    Some("boom".into())
                } else {
                    None
                },
            );
        }
        assert_eq!(journal.events.len(), JOURNAL_HISTORY_LIMIT);
        assert_eq!(journal.events.back().unwrap().sequence, 40);
        assert_eq!(journal.failures, 20);
        assert_eq!(journal.loaded_generations, 1);
        assert_eq!(journal.in_flight, 1);
        assert_eq!(journal.drain_state, "draining");
        assert_eq!(journal.canary_generation, Some(2));
        assert_eq!(journal.routes_removed, vec!["GET /"]);
        assert_eq!(journal.migrations_applied, vec!["0001_init"]);
        let value: serde_json::Value = serde_json::from_str(&journal.to_json()).unwrap();
        assert_eq!(value["schema_version"], 1);
        assert_eq!(value["route_changed"], true);
        assert_eq!(value["health_checks"], 1);
        assert_eq!(value["max_generations"], 8);
    }
}
