//! Atomic generation replacement.
//!
//! [`Reloader`] keeps one current [`Generation`] behind an `Arc`. A request
//! clones the current generation before calling it, so a swap can happen at
//! any point without shortening the life of an in-flight request. The old
//! library is dropped only after the last clone is released.
//!
//! A failed load leaves the previous generation serving. That is the property
//! a development loop needs: a typo must not take the app down.
//!
//! A rebuild that produces the same artifact bytes is not swapped at all: the
//! generation would be equivalent, and a fresh runtime would construct fresh
//! state for nothing.

use std::collections::VecDeque;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::loader::{Generation, HandleError, LoadError, WebSocketBus};
use crate::manifest::WorkerManifest;
use crate::protocol::{CancellationToken, Request, Response, StreamEvent, WebSocketFrame};
use crate::safeguards::{HealthGate, TestWindowPolicy, TestWindowStatus};
use crate::spec;
use crate::staging::DEFAULT_SWEEP_AGE;

/// Request and response header that carries the serving generation.
pub const GENERATION_HEADER: &str = "x-iron-generation";
/// Alias used by the trace metadata contract.
pub const TRACE_GENERATION_HEADER: &str = GENERATION_HEADER;
/// Response header that carries the fixed artifact identity of the response.
pub const ARTIFACT_IDENTITY_HEADER: &str = "x-iron-artifact-identity";
/// How many per-generation last-request entries the host keeps.
pub const MAX_LAST_REQUESTS: usize = 16;

/// One bounded last-request record, kept per serving generation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LastRequest {
    pub generation: u64,
    pub method: String,
    /// Path only: the query string, headers and body are never recorded.
    pub path: String,
    pub status: u16,
    pub elapsed_ms: f64,
    pub route: Option<String>,
    pub replayable: bool,
}

/// One side of a replay comparison.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReplaySide {
    pub generation: u64,
    pub status: u16,
    pub elapsed_ms: f64,
    pub route: Option<String>,
}

/// The result of replaying the last safe request on the current generation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReplayReport {
    pub method: String,
    pub path: String,
    pub previous: ReplaySide,
    pub replay: ReplaySide,
    pub status_changed: bool,
    pub route_changed: bool,
    pub elapsed_delta_ms: f64,
}

impl ReplayReport {
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_string())
    }
}

/// Why a replay was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplayError {
    NoLastRequest,
    UnsafeRequest { method: String },
    StaleGeneration { expected: u64, found: u64 },
    Dispatch(String),
}

impl fmt::Display for ReplayError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReplayError::NoLastRequest => write!(formatter, "no request has been recorded yet"),
            ReplayError::UnsafeRequest { method } => write!(
                formatter,
                "the last request method {method} is not safe to replay; only GET and HEAD are replayed"
            ),
            ReplayError::StaleGeneration { expected, found } => write!(
                formatter,
                "the serving generation changed during replay: expected {expected}, found {found}"
            ),
            ReplayError::Dispatch(message) => write!(formatter, "replay dispatch failed: {message}"),
        }
    }
}

impl std::error::Error for ReplayError {}

/// What a reload did.
#[derive(Debug)]
pub enum Reloaded {
    /// A new generation is current.
    Swapped(Arc<Generation>),
    /// The path and staged signature equal the loaded generation; the staged
    /// link was removed and nothing was loaded or swapped.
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

    /// Handle one request with a cancellation token. The default wraps
    /// [`dispatch_stream`](GenerationSource::dispatch_stream) and stops emitting
    /// when the token is cancelled.
    fn dispatch_stream_cancelled(
        &self,
        request: Request,
        token: CancellationToken,
        mut emit: Box<dyn FnMut(StreamEvent) -> bool + Send>,
    ) -> Result<(), HandleError> {
        let check = token.clone();
        let guarded = move |event: StreamEvent| {
            if check.is_cancelled() {
                false
            } else {
                emit(event)
            }
        };
        let result = self.dispatch_stream(request, Box::new(guarded));
        if token.is_cancelled() {
            return Err(HandleError::Cancelled);
        }
        result
    }
}

/// The current generation plus the artifact path most recently loaded.
pub struct Reloader {
    state: Mutex<State>,
    in_flight: AtomicU64,
    cancelled_calls: AtomicU64,
}

struct State {
    path: PathBuf,
    current: Arc<Generation>,
    /// Optional read-only health gate for candidates and canary promotion.
    health: Option<HealthGate>,
    /// Ready canary generation, isolated from normal traffic until promotion.
    canary: Option<Arc<Generation>>,
    /// Previous good generation kept ready while a test window is active.
    previous: Option<Arc<Generation>>,
    /// Active or last post-swap test window.
    test_window: Option<TestWindowRuntime>,
    /// Opt-in test-window policy; `None` keeps the old simple swap behavior.
    test_window_policy: Option<TestWindowPolicy>,
    /// Candidate generation counter.
    test_generation: u64,
    /// Automatic test-window rollback count.
    rollbacks: u64,
    /// Reason for the last automatic rollback.
    last_rollback_reason: Option<String>,
    /// Recent test-window journal events.
    events: Vec<String>,
    /// Content hash and byte length of the artifact the current generation
    /// came from. `None` when the signature could not be read, which forces a
    /// load rather than a skipped one.
    signature: Option<spec::ArtifactSignature>,
    /// Maximum loaded generations; zero means unlimited.
    max_generations: u64,
    /// Generations admitted since this host opened, including failed loads.
    loaded_generations: u64,
    /// Serving generation identity, bumped whenever `current` is replaced.
    serving_generation: u64,
    /// Bounded newest last request per generation.
    last_requests: VecDeque<LastRequest>,
    /// Most recent replay comparison.
    last_replay: Option<ReplayReport>,
    /// Fixed artifact identity of the current generation, when readable.
    artifact_identity: Option<String>,
    /// Fixed artifact identity of the ready canary, if any.
    canary_identity: Option<String>,
}

struct TestWindowRuntime {
    candidate_generation: u64,
    previous_generation: u64,
    started: Instant,
    duration_ms: u64,
    max_requests: u64,
    failure_threshold: u32,
    requests: u64,
    failures: u32,
    panics: u32,
    server_errors: u64,
    active: bool,
    state: String,
}

impl TestWindowRuntime {
    fn new(candidate_generation: u64, policy: &TestWindowPolicy) -> Self {
        TestWindowRuntime {
            candidate_generation,
            previous_generation: candidate_generation.saturating_sub(1),
            started: Instant::now(),
            duration_ms: policy.duration_ms,
            max_requests: policy.max_requests,
            failure_threshold: policy.failure_threshold.max(1),
            requests: 0,
            failures: 0,
            panics: 0,
            server_errors: 0,
            active: true,
            state: "testing".to_string(),
        }
    }

    fn expired(&self) -> bool {
        self.duration_ms > 0 && self.started.elapsed().as_millis() as u64 >= self.duration_ms
    }

    fn passed_by_requests(&self) -> bool {
        self.max_requests > 0 && self.requests >= self.max_requests
    }

    /// Count one result and return the rollback reason when the threshold is hit.
    fn observe(&mut self, result: &Result<Response, HandleError>) -> Option<String> {
        self.requests = self.requests.saturating_add(1);
        match result {
            Ok(response) if response.status >= 500 => {
                self.failures = self.failures.saturating_add(1);
                self.server_errors = self.server_errors.saturating_add(1);
            }
            Err(_) => {
                self.failures = self.failures.saturating_add(1);
                self.panics = self.panics.saturating_add(1);
            }
            _ => {}
        }
        if self.failures >= self.failure_threshold {
            if self.panics > 0 {
                Some("candidate panicked during the test window".to_string())
            } else {
                Some(format!(
                    "candidate returned {} 5xx response(s) during the test window",
                    self.server_errors
                ))
            }
        } else {
            None
        }
    }
}

fn push_event(events: &mut Vec<String>, event: String) {
    events.push(event);
    if events.len() > 32 {
        events.remove(0);
    }
}

/// Pick the health gate for a candidate. A manifest health probe wins over a
/// host-configured path, while the host's timeout and retry settings still
/// apply. Without a manifest probe the configured gate is used as before.
fn effective_health_gate(
    configured: Option<&HealthGate>,
    manifest: Option<&WorkerManifest>,
) -> Option<HealthGate> {
    let timeout_ms = configured.map(|gate| gate.timeout_ms).unwrap_or(2_000);
    let retries = configured.map(|gate| gate.retries).unwrap_or(0);
    if let Some((method, path)) = manifest.and_then(|manifest| manifest.health_probe()) {
        return Some(HealthGate {
            method: method.to_string(),
            path: path.to_string(),
            timeout_ms,
            retries,
        });
    }
    configured.cloned()
}

fn check_health(generation: &Generation, gate: &HealthGate) -> Result<(), LoadError> {
    let report = gate.check(|method, path| {
        generation
            .handle(Request::new(method, path))
            .map(|response| response.status)
            .map_err(|error| error.to_string())
    });
    if report.ok {
        Ok(())
    } else {
        Err(LoadError::Unhealthy(
            report
                .last_error
                .unwrap_or_else(|| "health check failed".to_string()),
        ))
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
            .finish()
    }
}

impl Reloader {
    /// Load the first generation from `path`.
    ///
    /// The artifact is hard-linked to a unique staging path before loading, so
    /// the original stays replaceable even on Windows. The first open in a
    /// process also sweeps abandoned staged links from an earlier host that
    /// was killed; a failed sweep is ignored because it must never stop a host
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
        Reloader::open_inner(path.into())
    }

    fn open_inner(path: PathBuf) -> Result<Reloader, LoadError> {
        if let Some(Err(error)) = crate::staging::sweep_once() {
            eprintln!("hotreload: could not sweep stale staged links: {error}");
        }
        // Hash the bytes that are actually mapped, not the source path: a
        // replacement between the hash and the load must not become a false
        // `Unchanged`.
        let staged = crate::staging::stage_checked(&path).map_err(LoadError::Stage)?;
        let signature = crate::staging::artifact_signature(&staged.path).ok();
        let artifact_identity = Some(staged.identity.clone());
        let generation = Arc::new(Generation::adopt_staged(&staged.path)?);
        if let Err(error) = crate::staging::verify_staged(&staged) {
            drop(generation);
            return Err(LoadError::Stage(error));
        }
        if let Err(error) = crate::staging::sweep_next_to(&path, DEFAULT_SWEEP_AGE) {
            eprintln!("hotreload: could not sweep local staged links: {error}");
        }
        Ok(Reloader {
            state: Mutex::new(State {
                path,
                current: generation,
                health: None,
                canary: None,
                previous: None,
                test_window: None,
                test_window_policy: None,
                test_generation: 1,
                rollbacks: 0,
                last_rollback_reason: None,
                events: Vec::new(),
                signature,
                max_generations: 0,
                loaded_generations: 1,
                serving_generation: 1,
                last_requests: VecDeque::new(),
                last_replay: None,
                artifact_identity,
                canary_identity: None,
            }),
            in_flight: AtomicU64::new(0),
            cancelled_calls: AtomicU64::new(0),
        })
    }

    /// The artifact path most recently loaded.
    ///
    /// # Requires
    ///
    /// None.
    ///
    /// # Ensures
    ///
    /// Returns the path recorded by the last successful open or swap. An
    /// unchanged or failed reload does not change it.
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

    /// Set the loaded-generation cap. Zero disables the cap. The cap is
    /// checked before a new generation is loaded; a refusal leaves the current
    /// generation serving.
    pub fn set_max_generations(&self, max: u64) {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .max_generations = max;
    }

    /// Configured generation cap (zero means unlimited).
    pub fn max_generations(&self) -> u64 {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .max_generations
    }

    /// Generations admitted since open, including failed loads.
    pub fn loaded_generations(&self) -> u64 {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .loaded_generations
    }

    fn admit_generation(&self) -> Result<(), LoadError> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.max_generations > 0 && state.loaded_generations >= state.max_generations {
            return Err(LoadError::GenerationCapReached {
                limit: state.max_generations,
            });
        }
        state.loaded_generations = state.loaded_generations.saturating_add(1);
        Ok(())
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
    /// The old generation is dropped after the lock is released, so its
    /// unload cannot block a concurrent request behind the mutex.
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
    /// the path and signature match. On `Err`, the current generation, path
    /// and signature are unchanged.
    ///
    /// # Panics
    ///
    /// Never panics; staging and validation failures return [`LoadError`].
    ///
    /// # Effects
    ///
    /// Stages and hashes `path`, loads a new library on a swap, replaces the
    /// current generation, and removes the staged link on an unchanged
    /// artifact. The old generation is dropped after the lock is released.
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
            Reloaded::Unchanged => Ok(self.current()),
        }
    }

    /// Like [`Reloader::reload_from`], but tells the caller whether a swap
    /// happened.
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
        let path = path.as_ref().to_path_buf();
        // Stage first, then hash the exact bytes that would be mapped. Hashing
        // the source path can describe bytes that a concurrent write replaced.
        let staged = crate::staging::stage_checked(&path).map_err(LoadError::Stage)?;
        let staged_path = staged.path.clone();
        let signature = match crate::staging::artifact_signature(&staged_path) {
            Ok(signature) => signature,
            Err(error) => {
                let _ = std::fs::remove_file(&staged_path);
                return Err(LoadError::Stage(error));
            }
        };
        {
            let state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let decision = spec::reload_decision(state.path == path, state.signature, signature);
            if decision == spec::ReloadAction::Unchanged {
                let _ = std::fs::remove_file(&staged_path);
                return Ok(Reloaded::Unchanged);
            }
        }
        self.admit_generation()?;
        let generation = Arc::new(Generation::adopt_staged(&staged_path)?);
        if let Err(error) = crate::staging::verify_staged(&staged) {
            drop(generation);
            return Err(LoadError::Stage(error));
        }
        let configured = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .health
            .clone();
        if let Some(gate) = effective_health_gate(configured.as_ref(), generation.manifest()) {
            check_health(&generation, &gate)?;
        }
        {
            let serving = self.current();
            if let (Some(old), Some(new)) = (serving.manifest(), generation.manifest()) {
                for warning in old.removal_warnings(new) {
                    eprintln!("{warning}");
                }
            }
        }
        let old = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let old = std::mem::replace(&mut state.current, Arc::clone(&generation));
            state.path = path;
            state.signature = Some(signature);
            state.artifact_identity = Some(staged.identity.clone());
            state.canary = None;
            state.canary_identity = None;
            state.serving_generation = state.serving_generation.saturating_add(1);
            state.test_generation = state.test_generation.saturating_add(1);
            if let Some(policy) = state.test_window_policy.clone() {
                state.previous = Some(Arc::clone(&old));
                state.test_window = Some(TestWindowRuntime::new(state.test_generation, &policy));
                push_event(&mut state.events, "test_window_started".to_string());
            } else {
                state.previous = None;
                state.test_window = None;
            }
            old
        };
        drop(old);
        Ok(Reloaded::Swapped(generation))
    }

    /// Handle a request through a snapshot of the current generation.
    ///
    /// # Requires
    ///
    /// None. Any request is accepted.
    ///
    /// # Ensures
    ///
    /// Calls [`Generation::handle`] on `.current()`. A concurrent swap cannot
    /// change the generation that answers, and that generation stays loaded
    /// until the call returns. The result is that generation's result.
    ///
    /// # Panics
    ///
    /// Never panics in Rust; a worker panic is caught at the C-ABI boundary.
    ///
    /// # Effects
    ///
    /// Calls into the current generation. The reloader state is unchanged;
    /// the worker's own state may change.
    ///
    /// # Termination
    ///
    /// Returns when the generation's dispatch returns.
    pub fn handle(&self, request: Request) -> Result<Response, HandleError> {
        self.expire_test_window();
        self.in_flight.fetch_add(1, Ordering::SeqCst);
        let (generation, serving_generation, artifact_identity) = self.current_with_generation();
        let method = request.method.clone();
        let path = request_path(&request.uri);
        let request = stamped_request(request, serving_generation);
        let started = Instant::now();
        let mut result = generation.handle(request);
        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        if let (Ok(response), Some(identity)) = (result.as_mut(), artifact_identity.as_ref()) {
            response
                .headers
                .retain(|(name, _)| !name.eq_ignore_ascii_case(ARTIFACT_IDENTITY_HEADER));
            response
                .headers
                .push((ARTIFACT_IDENTITY_HEADER.to_string(), identity.clone()));
        }
        self.observe_test_window(&result);
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
        let status = result.as_ref().map(|response| response.status).unwrap_or(0);
        let route = route_identity(generation.manifest(), &method, &path);
        self.record_last_request(LastRequest {
            generation: serving_generation,
            replayable: is_replayable(&method),
            method,
            path,
            status,
            elapsed_ms,
            route,
        });
        result
    }

    fn current_with_generation(&self) -> (Arc<Generation>, u64, Option<String>) {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (
            Arc::clone(&state.current),
            state.serving_generation,
            state.artifact_identity.clone(),
        )
    }

    /// The fixed artifact identity of the current generation, when readable.
    pub fn artifact_identity(&self) -> Option<String> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .artifact_identity
            .clone()
    }

    /// The current serving generation identity.
    pub fn serving_generation(&self) -> u64 {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .serving_generation
    }

    /// The bounded per-generation last-request records, oldest first.
    pub fn last_requests(&self) -> Vec<LastRequest> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .last_requests
            .iter()
            .cloned()
            .collect()
    }

    /// The newest recorded request, if any.
    pub fn last_request(&self) -> Option<LastRequest> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .last_requests
            .back()
            .cloned()
    }

    /// The most recent replay comparison, if any.
    pub fn last_replay(&self) -> Option<ReplayReport> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .last_replay
            .clone()
    }

    /// Status JSON with the serving generation, last request and last replay.
    ///
    /// The recorded entry is bounded and never stores query strings, headers,
    /// bodies or cookies.
    pub fn status_json(&self) -> String {
        serde_json::to_string(&self.status_value()).unwrap_or_else(|_| "{}".to_string())
    }

    /// The same status snapshot as a JSON value.
    pub fn status_value(&self) -> serde_json::Value {
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        serde_json::json!({
            "schema_version": 1,
            "generation": state.serving_generation,
            "artifact_identity": state.artifact_identity,
            "artifact_hash": crate::watch::ARTIFACT_HASH_ALGORITHM,
            "last_request": state.last_requests.back(),
            "last_replay": state.last_replay,
        })
    }

    fn record_last_request(&self, entry: LastRequest) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state
            .last_requests
            .retain(|existing| existing.generation != entry.generation);
        state.last_requests.push_back(entry);
        while state.last_requests.len() > MAX_LAST_REQUESTS {
            state.last_requests.pop_front();
        }
    }

    /// Replay the last safe (GET or HEAD) request on the current generation.
    ///
    /// The replay sends only the recorded method and path: query strings,
    /// headers and bodies are not recorded or replayed. If the serving
    /// generation changes while the replay is in flight, the result is refused
    /// as [`ReplayError::StaleGeneration`].
    pub fn replay_last_request(&self) -> Result<ReplayReport, ReplayError> {
        self.expire_test_window();
        let last = self.last_request().ok_or(ReplayError::NoLastRequest)?;
        if !last.replayable {
            return Err(ReplayError::UnsafeRequest {
                method: last.method,
            });
        }
        let (generation, before_generation, _) = self.current_with_generation();
        let request = stamped_request(
            Request::new(last.method.clone(), last.path.clone()),
            before_generation,
        );
        let started = Instant::now();
        let response = generation
            .handle(request)
            .map_err(|error| ReplayError::Dispatch(error.to_string()))?;
        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        let route = route_identity(generation.manifest(), &last.method, &last.path);
        let after_generation = self.serving_generation();
        if after_generation != before_generation {
            return Err(ReplayError::StaleGeneration {
                expected: before_generation,
                found: after_generation,
            });
        }
        let previous = ReplaySide {
            generation: last.generation,
            status: last.status,
            elapsed_ms: last.elapsed_ms,
            route: last.route,
        };
        let replay = ReplaySide {
            generation: before_generation,
            status: response.status,
            elapsed_ms,
            route,
        };
        let report = ReplayReport {
            method: last.method,
            path: last.path,
            status_changed: previous.status != replay.status,
            route_changed: previous.route != replay.route,
            elapsed_delta_ms: replay.elapsed_ms - previous.elapsed_ms,
            previous,
            replay,
        };
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .last_replay = Some(report.clone());
        self.record_last_request(LastRequest {
            generation: report.replay.generation,
            method: report.method.clone(),
            path: report.path.clone(),
            status: report.replay.status,
            elapsed_ms: report.replay.elapsed_ms,
            route: report.replay.route.clone(),
            replayable: true,
        });
        Ok(report)
    }

    /// Enable or disable the opt-in post-swap test window.
    pub fn set_test_window(&self, policy: Option<TestWindowPolicy>) {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .test_window_policy = policy;
    }

    /// Snapshot of the test window for status and the journal.
    pub fn test_window_status(&self) -> TestWindowStatus {
        self.expire_test_window();
        let state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (
            active,
            window_state,
            candidate_generation,
            previous_generation,
            requests,
            failures,
            panics,
            server_errors,
            failure_threshold,
            max_requests,
            duration_ms,
        ) = match &state.test_window {
            Some(window) => (
                window.active,
                window.state.clone(),
                window.candidate_generation,
                Some(window.previous_generation),
                window.requests,
                window.failures,
                window.panics,
                window.server_errors,
                window.failure_threshold,
                window.max_requests,
                window.duration_ms,
            ),
            None => (
                false,
                "idle".to_string(),
                state.test_generation,
                None,
                0,
                0,
                0,
                0,
                state
                    .test_window_policy
                    .as_ref()
                    .map(|policy| policy.failure_threshold)
                    .unwrap_or(1),
                state
                    .test_window_policy
                    .as_ref()
                    .map(|policy| policy.max_requests)
                    .unwrap_or(0),
                state
                    .test_window_policy
                    .as_ref()
                    .map(|policy| policy.duration_ms)
                    .unwrap_or(0),
            ),
        };
        TestWindowStatus {
            active,
            state: window_state,
            candidate_generation,
            previous_generation,
            requests,
            failures,
            panics,
            server_errors,
            failure_threshold,
            max_requests,
            duration_ms,
            rollbacks: state.rollbacks,
            last_reason: state.last_rollback_reason.clone(),
            events: state.events.clone(),
        }
    }

    fn expire_test_window(&self) {
        let old = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let due = state
                .test_window
                .as_ref()
                .is_some_and(|window| window.active && window.expired());
            if !due {
                return;
            }
            if let Some(window) = state.test_window.as_mut() {
                window.active = false;
                window.state = "passed".to_string();
            }
            push_event(&mut state.events, "test_window_passed".to_string());
            state.previous.take()
        };
        drop(old);
    }

    fn observe_test_window(&self, result: &Result<Response, HandleError>) {
        let mut drops = Vec::new();
        {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(window) = state.test_window.as_mut() else {
                return;
            };
            if !window.active {
                return;
            }
            let rollback = window.observe(result);
            if let Some(reason) = rollback {
                window.active = false;
                window.state = "rolled_back".to_string();
                state.rollbacks = state.rollbacks.saturating_add(1);
                state.last_rollback_reason = Some(reason.clone());
                push_event(&mut state.events, format!("rollback: {reason}"));
                if let Some(old) = state.previous.take() {
                    let bad = std::mem::replace(&mut state.current, old);
                    state.serving_generation = state.serving_generation.saturating_add(1);
                    drops.push(bad);
                }
            } else if window.passed_by_requests() {
                window.active = false;
                window.state = "passed".to_string();
                push_event(&mut state.events, "test_window_passed".to_string());
                if let Some(old) = state.previous.take() {
                    drops.push(old);
                }
            }
        }
        drop(drops);
    }

    /// Configure the read-only health gate used before publishing a candidate.
    pub fn set_health_gate(&self, gate: Option<HealthGate>) {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .health = gate;
    }

    /// Requests currently pinned to a generation.
    pub fn in_flight(&self) -> u64 {
        self.in_flight.load(Ordering::SeqCst)
    }

    /// Worker calls cancelled by the host so far.
    pub fn cancelled_calls(&self) -> u64 {
        self.cancelled_calls.load(Ordering::SeqCst)
    }

    /// Run a streaming call with a cancellation token while pinning the current
    /// generation. The pin is released only after the worker call returns.
    pub fn dispatch_stream_cancel<F>(
        &self,
        request: Request,
        token: CancellationToken,
        emit: F,
    ) -> Result<(), HandleError>
    where
        F: FnMut(StreamEvent) -> bool,
    {
        self.expire_test_window();
        self.in_flight.fetch_add(1, Ordering::SeqCst);
        let (generation, serving_generation, _) = self.current_with_generation();
        let request = stamped_request(request, serving_generation);
        let result = generation.dispatch_stream_cancel(request, token, emit);
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
        if matches!(result, Err(HandleError::Cancelled)) {
            self.cancelled_calls.fetch_add(1, Ordering::SeqCst);
        }
        result
    }

    /// Stream a request body to the current generation while pinning it.
    pub fn dispatch_stream_body<F>(
        &self,
        request: Request,
        body: &[u8],
        token: CancellationToken,
        emit: F,
    ) -> Result<(), HandleError>
    where
        F: FnMut(StreamEvent) -> bool,
    {
        self.expire_test_window();
        self.in_flight.fetch_add(1, Ordering::SeqCst);
        let (generation, serving_generation, _) = self.current_with_generation();
        let request = stamped_request(request, serving_generation);
        let result = generation.dispatch_stream_body(request, body, token, emit);
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
        result
    }

    /// Run a full-duplex WebSocket session while pinning the generation for the
    /// whole socket lifetime.
    pub fn run_websocket<F>(
        &self,
        request: Request,
        token: CancellationToken,
        bus: &WebSocketBus,
        on_frame: F,
    ) -> Result<(), HandleError>
    where
        F: FnMut(WebSocketFrame) -> bool,
    {
        self.expire_test_window();
        self.in_flight.fetch_add(1, Ordering::SeqCst);
        let (generation, serving_generation, _) = self.current_with_generation();
        let request = stamped_request(request, serving_generation);
        let result = generation.websocket(request, token, bus, on_frame);
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
        if matches!(result, Err(HandleError::Cancelled)) {
            self.cancelled_calls.fetch_add(1, Ordering::SeqCst);
        }
        result
    }

    /// Snapshot the ready canary generation, if any.
    pub fn canary(&self) -> Option<Arc<Generation>> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .canary
            .clone()
    }

    /// Load a candidate as a canary without changing normal traffic. The
    /// configured health gate runs before the canary becomes ready.
    pub fn load_canary_from(&self, path: impl AsRef<Path>) -> Result<Arc<Generation>, LoadError> {
        self.admit_generation()?;
        let staged = crate::staging::stage_checked(path.as_ref()).map_err(LoadError::Stage)?;
        let staged_path = staged.path.clone();
        let generation = Arc::new(Generation::adopt_staged(&staged_path)?);
        if let Err(error) = crate::staging::verify_staged(&staged) {
            drop(generation);
            return Err(LoadError::Stage(error));
        }
        let configured = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .health
            .clone();
        if let Some(gate) = effective_health_gate(configured.as_ref(), generation.manifest()) {
            check_health(&generation, &gate)?;
        }
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.canary = Some(Arc::clone(&generation));
        state.canary_identity = Some(staged.identity.clone());
        drop(state);
        Ok(generation)
    }

    /// Promote the ready canary to primary after a fresh health check.
    pub fn promote_canary(&self) -> Result<Arc<Generation>, LoadError> {
        let canary = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .canary
            .clone()
            .ok_or_else(|| LoadError::Unhealthy("no canary is ready".to_string()))?;
        let configured = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .health
            .clone();
        if let Some(gate) = effective_health_gate(configured.as_ref(), canary.manifest()) {
            check_health(&canary, &gate)?;
        }
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let old = std::mem::replace(&mut state.current, Arc::clone(&canary));
        state.canary = None;
        state.artifact_identity = state.canary_identity.take();
        state.serving_generation = state.serving_generation.saturating_add(1);
        state.test_generation = state.test_generation.saturating_add(1);
        if let Some(policy) = state.test_window_policy.clone() {
            state.previous = Some(Arc::clone(&old));
            state.test_window = Some(TestWindowRuntime::new(state.test_generation, &policy));
            push_event(&mut state.events, "test_window_started".to_string());
        } else {
            state.previous = None;
            state.test_window = None;
        }
        drop(state);
        drop(old);
        Ok(canary)
    }

    /// Roll back the ready canary. Normal traffic keeps the primary.
    pub fn rollback_canary(&self) -> bool {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.canary_identity = None;
        state.canary.take().is_some()
    }
}

fn is_replayable(method: &str) -> bool {
    method.eq_ignore_ascii_case("GET") || method.eq_ignore_ascii_case("HEAD")
}

fn request_path(uri: &str) -> String {
    let path = uri.split(['?', '#']).next().unwrap_or("/");
    let mut bounded: String = path.chars().take(512).collect();
    if !bounded.starts_with('/') {
        bounded.insert(0, '/');
    }
    bounded
}

fn stamped_request(mut request: Request, generation: u64) -> Request {
    request
        .headers
        .retain(|(name, _)| !name.eq_ignore_ascii_case(GENERATION_HEADER));
    request
        .headers
        .push((GENERATION_HEADER.to_string(), generation.to_string()));
    request
}

fn route_identity(manifest: Option<&WorkerManifest>, method: &str, path: &str) -> Option<String> {
    if let Some(manifest) = manifest {
        if let Some(route) = manifest.routes.iter().find(|route| {
            route.method.eq_ignore_ascii_case(method) && route_matches(&route.path, path)
        }) {
            return Some(route.path.clone());
        }
    }
    Some(path.to_string())
}

fn route_matches(pattern: &str, path: &str) -> bool {
    if pattern == path {
        return true;
    }
    let mut pattern_segments = pattern.split('/');
    let mut path_segments = path.split('/');
    loop {
        match (pattern_segments.next(), path_segments.next()) {
            (Some(pattern), Some(segment)) => {
                if let Some(rest) = pattern.strip_prefix('*') {
                    return rest.is_empty() || segment.starts_with(rest) || !segment.is_empty();
                }
                if let Some(name) = pattern.strip_prefix(':') {
                    if !name.is_empty() && !segment.is_empty() {
                        continue;
                    }
                    return false;
                }
                if pattern != segment {
                    return false;
                }
            }
            (None, None) => return true,
            _ => return false,
        }
    }
}

impl GenerationSource for Reloader {
    fn handle(&self, request: Request) -> Result<Response, HandleError> {
        Reloader::handle(self, request)
    }

    fn dispatch_stream(
        &self,
        request: Request,
        emit: Box<dyn FnMut(StreamEvent) -> bool + Send>,
    ) -> Result<(), HandleError> {
        let (generation, serving_generation, _) = self.current_with_generation();
        generation.dispatch_stream(stamped_request(request, serving_generation), emit)
    }

    fn dispatch_stream_cancelled(
        &self,
        request: Request,
        token: CancellationToken,
        emit: Box<dyn FnMut(StreamEvent) -> bool + Send>,
    ) -> Result<(), HandleError> {
        Reloader::dispatch_stream_cancel(self, request, token, emit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tiny worker that always answers 200 with body `hi`.
    const OK_WORKER: &str = r#"
#include <stdlib.h>
#include <string.h>
#include "hotreload.h"
#ifdef _WIN32
#define EXPORT __declspec(dllexport)
#else
#define EXPORT __attribute__((visibility("default")))
#endif
uint64_t hot_reload_abi(void) { return HOT_RELOAD_ABI; }
uint32_t hot_reload_protocol(void) { return HOT_RELOAD_PROTOCOL; }
hot_reload_buffer_t hot_reload_dispatch(const uint8_t *request, size_t len) {
    (void)request; (void)len;
    const char *json = "{\"status\":200,\"headers\":[],\"body\":\"aGk=\"}";
    size_t size = strlen(json);
    uint8_t *bytes = (uint8_t *)malloc(size);
    memcpy(bytes, json, size);
    hot_reload_buffer_t buffer = {bytes, size, size, 0};
    return buffer;
}
void hot_reload_free(hot_reload_buffer_t buffer) { free(buffer.ptr); }
EXPORT int32_t hot_reload_warm(void) { return 0; }
"#;

    fn ok_worker() -> Option<PathBuf> {
        let compiler = std::env::var_os("CC").or_else(|| {
            ["cc", "gcc", "clang"].into_iter().find_map(|candidate| {
                std::process::Command::new(candidate)
                    .arg("--version")
                    .output()
                    .is_ok_and(|output| output.status.success())
                    .then(|| candidate.into())
            })
        })?;
        let root = std::env::temp_dir().join(format!(
            "hotreload-reloader-{}-{:x}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos() as u64)
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&root).ok()?;
        let source = root.join("ok_worker.c");
        std::fs::write(&source, OK_WORKER).ok()?;
        let library = root.join(format!("ok_worker{}", std::env::consts::DLL_SUFFIX));
        let mut command = std::process::Command::new(compiler);
        command.arg("-shared");
        if !cfg!(windows) {
            command.arg("-fPIC");
        }
        let built = command
            .arg("-O1")
            .arg("-I")
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("include"))
            .arg("-o")
            .arg(&library)
            .arg(&source)
            .output()
            .ok()?;
        if !built.status.success() {
            eprintln!(
                "skipping reloader test: fixture did not build: {}",
                String::from_utf8_lossy(&built.stderr)
            );
            return None;
        }
        Some(library)
    }

    fn worker_fixture(
        compiler: &std::ffi::OsStr,
        root: &Path,
        name: &str,
        status: u16,
        body_b64: &str,
        route: &str,
        slow_ms: u32,
    ) -> Option<PathBuf> {
        let manifest =
            format!(r#"{{"schema_version":1,"routes":[{{"method":"GET","path":"{route}"}}]}}"#);
        let response = format!(r#"{{"status":{status},"headers":[],"body":"{body_b64}"}}"#);
        let c_manifest = manifest.replace('\\', "\\\\").replace('"', "\\\"");
        let c_response = response.replace('\\', "\\\\").replace('"', "\\\"");
        let delay = if slow_ms == 0 {
            String::new()
        } else {
            format!(
                "#ifdef _WIN32\n    Sleep({slow_ms});\n#else\n    usleep({}000);\n#endif\n",
                slow_ms
            )
        };
        let source_text = format!(
            r#"
#include <stdlib.h>
#include <string.h>
#ifdef _WIN32
#include <windows.h>
#else
#include <unistd.h>
#endif
#include "hotreload.h"
#ifdef _WIN32
#define EXPORT __declspec(dllexport)
#else
#define EXPORT __attribute__((visibility("default")))
#endif
static hot_reload_buffer_t make(const char *json) {{
    size_t size = strlen(json);
    uint8_t *bytes = (uint8_t *)malloc(size);
    memcpy(bytes, json, size);
    hot_reload_buffer_t buffer = {{bytes, size, size, 0}};
    return buffer;
}}
EXPORT uint64_t hot_reload_abi(void) {{ return HOT_RELOAD_ABI; }}
EXPORT uint32_t hot_reload_protocol(void) {{ return HOT_RELOAD_PROTOCOL; }}
EXPORT hot_reload_buffer_t hot_reload_manifest(void) {{ return make("{c_manifest}"); }}
EXPORT hot_reload_buffer_t hot_reload_dispatch(const uint8_t *request, size_t len) {{
    char text[4096];
    size_t n = len < sizeof(text) - 1 ? len : sizeof(text) - 1;
    if (request && n > 0) {{ memcpy(text, request, n); }}
    text[n] = 0;
    if (strstr(text, "x-iron-generation") == NULL) {{
        return make("{{\"status\":400,\"headers\":[],\"body\":\"\"}}");
    }}
{delay}    return make("{c_response}");
}}
EXPORT void hot_reload_free(hot_reload_buffer_t buffer) {{ free(buffer.ptr); }}
EXPORT int32_t hot_reload_warm(void) {{ return 0; }}
"#
        );
        let source = root.join(format!("{name}.c"));
        std::fs::write(&source, source_text).ok()?;
        let library = root.join(format!("{name}{}", std::env::consts::DLL_SUFFIX));
        let mut command = std::process::Command::new(compiler);
        command.arg("-shared");
        if !cfg!(windows) {
            command.arg("-fPIC");
        }
        let built = command
            .arg("-O1")
            .arg("-I")
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("include"))
            .arg("-o")
            .arg(&library)
            .arg(&source)
            .output()
            .ok()?;
        if !built.status.success() {
            eprintln!(
                "skipping replay test: fixture did not build: {}",
                String::from_utf8_lossy(&built.stderr)
            );
            return None;
        }
        Some(library)
    }

    fn compiler() -> Option<std::ffi::OsString> {
        std::env::var_os("CC").or_else(|| {
            ["cc", "gcc", "clang"].into_iter().find_map(|candidate| {
                std::process::Command::new(candidate)
                    .arg("--version")
                    .output()
                    .is_ok_and(|output| output.status.success())
                    .then(|| candidate.into())
            })
        })
    }

    fn fixture_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "hotreload-replay-{tag}-{}-{:x}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos() as u64)
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&root).ok();
        root
    }

    #[test]
    fn generation_tag_replay_diff_and_status_json() {
        let Some(compiler) = compiler() else {
            eprintln!("skipping replay test: no C compiler");
            return;
        };
        let root = fixture_root("diff");
        let Some(old) = worker_fixture(&compiler, &root, "old", 200, "aGk=", "/items/:id", 0)
        else {
            return;
        };
        let Some(new) = worker_fixture(&compiler, &root, "new", 201, "b2s=", "/items/:item", 0)
        else {
            return;
        };
        let reloader = Reloader::open(&old).expect("open old worker");
        assert_eq!(reloader.serving_generation(), 1);
        let response = reloader
            .handle(Request::new("GET", "/items/42?token=secret"))
            .unwrap();
        assert_eq!(
            response.status, 200,
            "the worker must see the generation header"
        );
        let response_identity = response
            .headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(ARTIFACT_IDENTITY_HEADER))
            .map(|(_, value)| value.clone())
            .expect("artifact identity response header");
        assert!(response_identity.starts_with("fnv1a-64:"));
        assert_eq!(
            reloader.artifact_identity().as_deref(),
            Some(response_identity.as_str())
        );
        let old_identity = response_identity;
        let last = reloader.last_request().unwrap();
        assert_eq!(last.generation, 1);
        assert_eq!(last.path, "/items/42");
        assert!(!last.path.contains("secret"));
        assert_eq!(last.route.as_deref(), Some("/items/:id"));
        assert!(last.replayable);
        let status: serde_json::Value = serde_json::from_str(&reloader.status_json()).unwrap();
        assert_eq!(status["generation"], 1);
        assert_eq!(status["last_request"]["path"], "/items/42");
        assert!(status["last_request"].get("body").is_none());

        reloader.reload_from(&new).expect("swap to new worker");
        assert_eq!(reloader.serving_generation(), 2);
        let new_identity = reloader.artifact_identity().expect("new identity");
        assert_ne!(new_identity, old_identity);
        let report = reloader.replay_last_request().expect("replay");
        assert!(report.status_changed);
        assert_eq!(report.previous.status, 200);
        assert_eq!(report.replay.status, 201);
        assert!(report.route_changed);
        assert_eq!(report.previous.route.as_deref(), Some("/items/:id"));
        assert_eq!(report.replay.route.as_deref(), Some("/items/:item"));
        assert_eq!(report.previous.generation, 1);
        assert_eq!(report.replay.generation, 2);
        assert_eq!(reloader.last_request().unwrap().generation, 2);
        assert_eq!(reloader.last_requests().len(), 2);
        let status: serde_json::Value = serde_json::from_str(&reloader.status_json()).unwrap();
        assert_eq!(status["generation"], 2);
        assert_eq!(status["artifact_identity"], new_identity);
        assert_eq!(status["artifact_hash"], "fnv1a-64");
        assert_eq!(status["last_replay"]["status_changed"], true);
        assert_eq!(status["last_replay"]["route_changed"], true);
        assert_eq!(status["last_request"]["generation"], 2);
    }

    #[test]
    fn failed_replay_is_refused_and_stale_generation_is_rejected() {
        let Some(compiler) = compiler() else {
            eprintln!("skipping replay test: no C compiler");
            return;
        };
        let root = fixture_root("stale");
        let Some(slow) = worker_fixture(&compiler, &root, "slow", 200, "aGk=", "/items/:id", 150)
        else {
            return;
        };
        let Some(fast) = worker_fixture(&compiler, &root, "fast", 201, "b2s=", "/items/:id", 0)
        else {
            return;
        };
        let empty = Reloader::open(&fast).expect("open fast worker");
        assert_eq!(empty.replay_last_request(), Err(ReplayError::NoLastRequest));
        empty.handle(Request::new("POST", "/items")).unwrap();
        assert_eq!(
            empty.replay_last_request(),
            Err(ReplayError::UnsafeRequest {
                method: "POST".to_string()
            })
        );

        let reloader = Arc::new(Reloader::open(&slow).expect("open slow worker"));
        reloader.handle(Request::new("GET", "/items/9")).unwrap();
        let replaying = {
            let reloader = Arc::clone(&reloader);
            std::thread::spawn(move || reloader.replay_last_request())
        };
        std::thread::sleep(std::time::Duration::from_millis(30));
        reloader.reload_from(&fast).expect("swap during replay");
        let result = replaying.join().expect("join replay");
        assert_eq!(
            result,
            Err(ReplayError::StaleGeneration {
                expected: 1,
                found: 2
            })
        );
    }

    #[test]
    fn last_request_history_is_bounded_per_generation() {
        let Some(compiler) = compiler() else {
            eprintln!("skipping replay test: no C compiler");
            return;
        };
        let root = fixture_root("bounded");
        let Some(worker) =
            worker_fixture(&compiler, &root, "bounded", 200, "aGk=", "/items/:id", 0)
        else {
            return;
        };
        let reloader = Reloader::open(&worker).expect("open worker");
        for generation in 1..=20u64 {
            reloader.record_last_request(LastRequest {
                generation,
                method: "GET".to_string(),
                path: format!("/items/{generation}"),
                status: 200,
                elapsed_ms: 1.0,
                route: Some("/items/:id".to_string()),
                replayable: true,
            });
        }
        let entries = reloader.last_requests();
        assert_eq!(entries.len(), MAX_LAST_REQUESTS);
        assert_eq!(entries.first().unwrap().generation, 5);
        assert_eq!(entries.last().unwrap().generation, 20);
    }

    #[test]
    fn identical_artifact_bytes_do_not_swap() {
        let Some(dylib) = ok_worker() else {
            eprintln!("skipping reloader test: no C compiler");
            return;
        };
        let reloader = Reloader::open(&dylib).expect("open the fixture");
        let before = reloader.current();

        let outcome = reloader
            .reload_from_outcome(&dylib)
            .expect("reload the same bytes");

        assert!(
            matches!(outcome, Reloaded::Unchanged),
            "the same artifact must not build a new generation"
        );
        assert!(
            Arc::ptr_eq(&before, &reloader.current()),
            "the current generation must be the same value"
        );
        let response = reloader.handle(Request::new("GET", "/")).unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"hi");
    }
}
